//! Synthetic MKV and MP4 files built with minimal EBML and box writers,
//! probed through an in-memory reader and a local HTTP server.

use bytes::Bytes;
use futures_util::future::BoxFuture;
use mq_http::{ClientConfig, HttpClient};
use mq_media::*;
use proptest::prelude::*;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

// ---------------------------------------------------------------- readers

struct Mem {
    data: Bytes,
    delay: Duration,
    fail: bool,
    /// Offsets of every `read_at`.
    log: std::sync::Mutex<Vec<u64>>,
}

fn mem(data: &[u8]) -> Mem {
    Mem {
        data: Bytes::copy_from_slice(data),
        delay: Duration::ZERO,
        fail: false,
        log: Default::default(),
    }
}

impl RangeReader for Mem {
    fn len(&self) -> BoxFuture<'_, Result<u64, ProbeError>> {
        Box::pin(async move { Ok(self.data.len() as u64) })
    }

    fn read_at(&self, offset: u64, len: u64) -> BoxFuture<'_, Result<Bytes, ProbeError>> {
        Box::pin(async move {
            if !self.delay.is_zero() {
                tokio::time::sleep(self.delay).await;
            }
            if self.fail {
                return Err(ProbeError::Http("boom".into()));
            }
            self.log.lock().unwrap().push(offset);
            let start = (offset as usize).min(self.data.len());
            let end = start.saturating_add(len as usize).min(self.data.len());
            Ok(self.data.slice(start..end))
        })
    }
}

async fn run(reader: &dyn RangeReader) -> StreamProbe {
    probe(reader, ProbeBudget::default(), &CancellationToken::new()).await
}

fn val<T: Clone>(f: &Field<T>) -> T {
    f.value.clone().expect("field should be known")
}

// ---------------------------------------------------------------- EBML writer

const EBML: u32 = 0x1A45_DFA3;
const SEGMENT: u32 = 0x1853_8067;
const SEEK_HEAD: u32 = 0x114D_9B74;
const INFO: u32 = 0x1549_A966;
const TRACKS: u32 = 0x1654_AE6B;
const ATTACHMENTS: u32 = 0x1941_A469;
const CUES: u32 = 0x1C53_BB6B;
const CLUSTER: u32 = 0x1F43_B675;

fn id_bytes(id: u32) -> Vec<u8> {
    id.to_be_bytes()
        .into_iter()
        .skip_while(|b| *b == 0)
        .collect()
}

/// Element with an 8-byte size, valid for any EBMLMaxSizeLength of 8.
fn el(id: u32, body: &[u8]) -> Vec<u8> {
    let mut v = id_bytes(id);
    v.push(0x01);
    v.extend_from_slice(&(body.len() as u64).to_be_bytes()[1..]);
    v.extend_from_slice(body);
    v
}

fn eu(id: u32, x: u64) -> Vec<u8> {
    el(id, &x.to_be_bytes())
}

fn es(id: u32, x: &str) -> Vec<u8> {
    el(id, x.as_bytes())
}

fn em(id: u32, kids: &[Vec<u8>]) -> Vec<u8> {
    el(id, &kids.concat())
}

/// Segment layout: [SeekHead], Info, Tracks, [Attachments], Cluster, [Cues].
fn mkv(
    info: Vec<u8>,
    tracks: Vec<u8>,
    attachments: Option<Vec<u8>>,
    cluster_len: usize,
    seek_head: bool,
) -> Vec<u8> {
    mkv_cues(
        info,
        tracks,
        attachments,
        cluster_len,
        seek_head,
        Vec::new(),
    )
}

/// [`mkv`] with more CuePoints after the video one.
fn mkv_cues(
    info: Vec<u8>,
    tracks: Vec<u8>,
    attachments: Option<Vec<u8>>,
    cluster_len: usize,
    seek_head: bool,
    points: Vec<Vec<u8>>,
) -> Vec<u8> {
    let header = em(EBML, &[eu(0x4286, 1), es(0x4282, "matroska")]);
    let cluster = em(CLUSTER, &[eu(0xE7, 0), el(0xA3, &vec![0x55; cluster_len])]);
    let mut body = vec![info, tracks];
    if let Some(a) = attachments {
        body.push(a);
    }
    body.push(cluster);
    let seek = |entries: &[(u32, u64)]| {
        let kids: Vec<_> = entries
            .iter()
            .map(|(id, pos)| em(0x4DBB, &[el(0x53AB, &id_bytes(*id)), eu(0x53AC, *pos)]))
            .collect();
        em(SEEK_HEAD, &kids)
    };
    let mut ids: Vec<u32> = body[..body.len() - 1]
        .iter()
        .map(|e| u32::from_be_bytes(e[..4].try_into().unwrap()))
        .collect();
    if seek_head {
        ids.push(CUES);
    }
    let head_len = if seek_head {
        seek(&ids.iter().map(|id| (*id, 0)).collect::<Vec<_>>()).len()
    } else {
        0
    };
    let mut positions = Vec::new();
    let mut pos = head_len as u64;
    for e in &body {
        positions.push(pos);
        pos += e.len() as u64;
    }
    let cues_pos = pos;
    let video_point = em(
        0xBB,
        &[
            eu(0xB3, 0),
            em(0xB7, &[eu(0xF7, 1), eu(0xF1, positions[body.len() - 1])]),
        ],
    );
    let cues = em(CUES, &[vec![video_point], points].concat());
    let mut seg = Vec::new();
    if seek_head {
        let mut entries: Vec<(u32, u64)> = ids[..ids.len() - 1]
            .iter()
            .copied()
            .zip(positions.iter().copied())
            .collect();
        entries.push((CUES, cues_pos));
        seg.extend(seek(&entries));
    }
    seg.extend(body.concat());
    seg.extend(cues);
    [header, el(SEGMENT, &seg)].concat()
}

/// A CuePoint at `time` ticks for each of `tracks`.
fn cue_point(time: u64, tracks: &[u64]) -> Vec<u8> {
    let mut kids = vec![eu(0xB3, time)];
    kids.extend(
        tracks
            .iter()
            .map(|t| em(0xB7, &[eu(0xF7, *t), eu(0xF1, 0), eu(0xB2, 1500)])),
    );
    em(0xBB, &kids)
}

/// A subtitle TrackEntry numbered `number`.
fn subtitle_entry(number: u64, codec: &str, extra: Vec<Vec<u8>>) -> Vec<u8> {
    let mut kids = vec![eu(0xD7, number)];
    kids.extend(extra);
    mkv_track(0x11, codec, kids)
}

/// An MKV with a video track 1, the given subtitle entries and CuePoints,
/// and Info at a TimestampScale of `scale` ns.
fn mkv_subtitled(scale: u64, subtitles: Vec<Vec<u8>>, points: Vec<Vec<u8>>) -> Vec<u8> {
    let info = em(
        INFO,
        &[
            eu(0x2A_D7B1, scale),
            el(0x4489, &7_200_000.0f64.to_be_bytes()),
        ],
    );
    let mut entries = vec![mkv_track(1, "V_MPEG4/ISO/AVC", vec![eu(0xD7, 1)])];
    entries.extend(subtitles);
    mkv_cues(info, em(TRACKS, &entries), None, 1024, true, points)
}

/// Line starts every `every` ms from `from`, `n` of them.
fn lines(from: u64, every: u64, n: u64) -> Vec<u64> {
    (0..n).map(|i| from + i * every).collect()
}

async fn found(data: &[u8]) -> Result<InFile, ReferenceReason> {
    let reader = mem(data);
    let probed = run(&reader).await;
    subtitle_reference(&reader, &probed, &CancellationToken::new()).await
}

/// The text track's starts, when the reference is one.
async fn reference(data: &[u8]) -> Option<Vec<u32>> {
    match found(data).await {
        Ok(InFile::Text(starts)) => Some(starts),
        _ => None,
    }
}

#[tokio::test]
async fn the_reference_is_the_plain_text_track_with_the_most_lines_from_the_cues_alone() {
    // Track 2: 30 English lines; track 3: 40 French lines; track 4: PGS
    // with 60 points, which is never a reference; track 5: an ASS track
    // with 80 (typeset signs and songs), after any plain one.
    let mut points = Vec::new();
    for t in lines(10_000, 4_000, 30) {
        points.push(cue_point(t, &[2]));
    }
    for t in lines(11_000, 3_000, 40) {
        points.push(cue_point(t, &[3]));
    }
    for t in lines(500, 1_000, 60) {
        points.push(cue_point(t, &[4]));
    }
    for t in lines(700, 1_500, 80) {
        points.push(cue_point(t, &[5]));
    }
    let data = mkv_subtitled(
        1_000_000,
        vec![
            subtitle_entry(2, "S_TEXT/UTF8", vec![es(0x22_B59C, "eng")]),
            subtitle_entry(3, "S_TEXT/UTF8", vec![es(0x22_B59C, "fre")]),
            subtitle_entry(4, "S_HDMV/PGS", vec![]),
            subtitle_entry(5, "S_TEXT/ASS", vec![es(0x22_B59C, "eng")]),
        ],
        points,
    );
    let probed = run(&mem(&data)).await;
    let numbers: Vec<_> = probed.subtitles.iter().map(|t| t.number).collect();
    assert_eq!(numbers, [Some(2), Some(3), Some(4), Some(5)]);
    let starts = reference(&data).await.expect("a reference");
    let want: Vec<u32> = lines(11_000, 3_000, 40)
        .into_iter()
        .map(|t| t as u32)
        .collect();
    assert_eq!(starts, want);
}

/// WebM names its WebVTT tracks by kind: subtitles and captions are text
/// references, descriptions are not (they carry no dialogue).
#[tokio::test]
async fn webm_webvtt_tracks_are_text_references_by_kind() {
    for (codec, text) in [
        ("D_WEBVTT/SUBTITLES", true),
        ("D_WEBVTT/CAPTIONS", true),
        ("D_WEBVTT/DESCRIPTIONS", false),
    ] {
        let points = lines(2_000, 3_000, 30)
            .into_iter()
            .map(|t| cue_point(t, &[2]))
            .collect();
        let data = mkv_subtitled(1_000_000, vec![subtitle_entry(2, codec, vec![])], points);
        assert_eq!(reference(&data).await.is_some(), text, "{codec}");
    }
}

#[tokio::test]
async fn cue_times_follow_the_timestamp_scale() {
    // 100 µs ticks: 25 lines every 2.5 s from 7 s.
    let points = lines(70_000, 25_000, 25)
        .into_iter()
        .map(|t| cue_point(t, &[2]))
        .collect();
    let data = mkv_subtitled(
        100_000,
        vec![subtitle_entry(2, "S_TEXT/UTF8", vec![])],
        points,
    );
    let starts = reference(&data).await.expect("a reference");
    assert_eq!(starts.first(), Some(&7_000));
    assert_eq!(starts.last(), Some(&(7_000 + 24 * 2_500)));
}

#[tokio::test]
async fn forced_commentary_and_short_tracks_are_no_reference_and_hearing_impaired_comes_last() {
    let forced = subtitle_entry(2, "S_TEXT/UTF8", vec![eu(0x55AA, 1)]);
    let commentary = subtitle_entry(3, "S_TEXT/UTF8", vec![es(0x536E, "Director's Commentary")]);
    let short = subtitle_entry(4, "S_TEXT/UTF8", vec![]);
    let hearing = subtitle_entry(5, "S_TEXT/UTF8", vec![eu(0x55AB, 1)]);
    let plain = subtitle_entry(6, "S_TEXT/UTF8", vec![]);
    let mut points = Vec::new();
    for t in lines(1_000, 2_000, 50) {
        points.push(cue_point(t, &[2, 3, 5]));
    }
    for t in lines(1_000, 2_000, 19) {
        points.push(cue_point(t + 500, &[4]));
    }
    for t in lines(1_300, 3_000, 30) {
        points.push(cue_point(t, &[6]));
    }
    let only_bad = mkv_subtitled(
        1_000_000,
        vec![forced.clone(), commentary.clone(), short.clone()],
        points.clone(),
    );
    assert_eq!(reference(&only_bad).await, None);
    // The plain track wins over the hearing-impaired one with more lines.
    let data = mkv_subtitled(
        1_000_000,
        vec![forced, commentary, short, hearing, plain],
        points,
    );
    let starts = reference(&data).await.expect("a reference");
    assert_eq!(starts.len(), 30);
    assert_eq!(starts[0], 1_300);
}

#[tokio::test]
async fn starts_of_one_line_merge_and_files_without_cues_or_text_have_none() {
    // Each line twice, 40 ms apart (an ASS line in two layers).
    let mut points = Vec::new();
    for t in lines(5_000, 2_000, 25) {
        points.push(cue_point(t, &[2]));
        points.push(cue_point(t + 40, &[2]));
    }
    let data = mkv_subtitled(
        1_000_000,
        vec![subtitle_entry(2, "S_TEXT/ASS", vec![])],
        points,
    );
    assert_eq!(reference(&data).await.map(|s| s.len()), Some(25));
    // Video-only Cues, as Sintel's 2010 release (bench row 5).
    let video_only = mkv_subtitled(
        1_000_000,
        vec![subtitle_entry(2, "S_TEXT/UTF8", vec![])],
        vec![],
    );
    assert_eq!(reference(&video_only).await, None);
    // An MP4 whose text track has no line.
    assert_eq!(
        found(&mp4_dv_tail(4)).await,
        Err(ReferenceReason::TooFewLines)
    );
}

#[tokio::test]
async fn cues_past_the_budget_or_with_no_seek_head_give_none() {
    // Over 8 MiB of CuePoints: the read stops at its budget.
    let points: Vec<Vec<u8>> = (0..450_000u64)
        .map(|i| cue_point(1_000 + i * 10, &[2]))
        .collect();
    let huge = mkv_subtitled(
        1_000_000,
        vec![subtitle_entry(2, "S_TEXT/UTF8", vec![])],
        points,
    );
    assert!(huge.len() > 8 << 20, "{}", huge.len());
    assert_eq!(found(&huge).await, Err(ReferenceReason::IndexUnread));
    // No SeekHead: nothing says where the Cues are.
    let info = em(INFO, &[eu(0x2A_D7B1, 1_000_000)]);
    let entries = vec![
        mkv_track(1, "V_MPEG4/ISO/AVC", vec![eu(0xD7, 1)]),
        subtitle_entry(2, "S_TEXT/UTF8", vec![]),
    ];
    let points = lines(5_000, 2_000, 25)
        .into_iter()
        .map(|t| cue_point(t, &[2]))
        .collect();
    let headless = mkv_cues(info, em(TRACKS, &entries), None, 1024, false, points);
    assert_eq!(found(&headless).await, Err(ReferenceReason::NoIndex));
}

/// Plans/2026-12-11-subtitle-timing-v2.md decision 19: each reason reads as
/// the log line names it, and counts under its name without the numbers.
#[test]
fn every_reference_reason_reads_as_logged() {
    use ReferenceReason as R;
    let picture = |codec, lines| R::InFilePicture { codec, lines };
    for (reason, line, kind) in [
        (R::InFileText, "in-file text", "in-file text"),
        (
            picture(SubtitleCodec::Pgs, 412),
            "in-file picture (pgs 412)",
            "in-file picture pgs",
        ),
        (
            picture(SubtitleCodec::VobSub, 30),
            "in-file picture (vobsub 30)",
            "in-file picture vobsub",
        ),
        (
            picture(SubtitleCodec::DvbSub, 25),
            "in-file picture (dvb 25)",
            "in-file picture dvb",
        ),
        (
            R::TextNotIndexed(10),
            "text tracks not indexed (10)",
            "text tracks not indexed",
        ),
        (
            R::PictureNotIndexed(2),
            "picture tracks not indexed (2)",
            "picture tracks not indexed",
        ),
        (
            R::PicturesDisagree,
            "picture tracks disagree",
            "picture tracks disagree",
        ),
        (R::NoSubtitleTrack, "no subtitle track", "no subtitle track"),
        (R::Mp4Text, "mp4 text", "mp4 text"),
        (
            R::Mp4EditListUnsupported,
            "mp4 edit list unsupported",
            "mp4 edit list unsupported",
        ),
        (R::NotMatroska, "not matroska", "not matroska"),
        (R::NoIndex, "no index", "no index"),
        (R::IndexUnread, "index unread", "index unread"),
        (R::TooFewLines, "too few lines", "too few lines"),
        (R::NoReader, "no reader", "no reader"),
        (
            R::Hash {
                rows: 6,
                distinct: 3,
                agree: 2,
            },
            "hash rows 6, distinct 3, agree 2",
            "hash",
        ),
    ] {
        assert_eq!(reason.to_string(), line);
        assert_eq!(reason.kind(), kind);
    }
}

/// Each way the file's own index gives no reference names its reason.
#[tokio::test]
async fn each_refusal_of_the_file_names_its_reason() {
    use ReferenceReason as R;
    let text = |n| subtitle_entry(n, "S_TEXT/UTF8", vec![]);
    let bare = mkv_subtitled(1_000_000, vec![], vec![]);
    assert_eq!(found(&bare).await, Err(R::NoSubtitleTrack));
    // Text tracks the Cues do not name, as Sintel's durian/ release.
    let unindexed = mkv_subtitled(
        1_000_000,
        vec![text(2), subtitle_entry(3, "S_TEXT/ASS", vec![])],
        vec![],
    );
    assert_eq!(found(&unindexed).await, Err(R::TextNotIndexed(2)));
    let pictures = mkv_subtitled(
        1_000_000,
        vec![subtitle_entry(2, "S_HDMV/PGS", vec![])],
        vec![],
    );
    assert_eq!(found(&pictures).await, Err(R::PictureNotIndexed(1)));
    let points = lines(5_000, 2_000, 19)
        .into_iter()
        .map(|t| cue_point(t, &[2]))
        .collect();
    let short = mkv_subtitled(1_000_000, vec![text(2)], points);
    assert_eq!(found(&short).await, Err(R::TooFewLines));
    assert_eq!(found(&mov_avc_head()).await, Err(R::NotMatroska));
}

/// Decision 6: with no text track to take, the picture tracks are the
/// candidates, every cue point a start (clears included), the most lines
/// first; a forced or signs track is not one, however dense.
#[tokio::test]
async fn picture_tracks_are_the_candidates_when_no_text_track_has_lines() {
    let mut points = Vec::new();
    // PGS 2: 30 shows, each cleared 2.5 s later.
    for t in lines(10_000, 6_000, 30) {
        points.push(cue_point(t, &[2]));
        points.push(cue_point(t + 2_500, &[2]));
    }
    // VobSub 3: 25 shows, each block carrying its own stop.
    for t in lines(11_000, 4_000, 25) {
        points.push(cue_point(t, &[3]));
    }
    // Forced DVB 4 and a PGS 5 named signs, denser; a text track 6 too
    // short to be a reference.
    for t in lines(500, 1_000, 80) {
        points.push(cue_point(t, &[4]));
    }
    for t in lines(700, 1_000, 90) {
        points.push(cue_point(t, &[5]));
    }
    for t in lines(900, 5_000, 10) {
        points.push(cue_point(t, &[6]));
    }
    let data = mkv_subtitled(
        1_000_000,
        vec![
            subtitle_entry(2, "S_HDMV/PGS", vec![]),
            subtitle_entry(3, "S_VOBSUB", vec![]),
            subtitle_entry(4, "S_DVBSUB", vec![eu(0x55AA, 1)]),
            subtitle_entry(5, "S_HDMV/PGS", vec![es(0x536E, "Signs")]),
            subtitle_entry(6, "S_TEXT/UTF8", vec![]),
        ],
        points,
    );
    let Ok(InFile::Pictures(pictures)) = found(&data).await else {
        panic!("picture candidates");
    };
    let kinds: Vec<_> = pictures
        .iter()
        .map(|p| (p.codec.clone(), p.starts.len()))
        .collect();
    assert_eq!(
        kinds,
        [(SubtitleCodec::Pgs, 60), (SubtitleCodec::VobSub, 25)]
    );
    assert_eq!(pictures[0].starts[..3], [10_000, 12_500, 16_000]);
    // A text track with enough lines still comes first, as in v1.
    let mut points: Vec<Vec<u8>> = lines(500, 1_000, 60)
        .into_iter()
        .map(|t| cue_point(t, &[2]))
        .collect();
    points.extend(
        lines(900, 5_000, 20)
            .into_iter()
            .map(|t| cue_point(t, &[3])),
    );
    let data = mkv_subtitled(
        1_000_000,
        vec![
            subtitle_entry(2, "S_HDMV/PGS", vec![]),
            subtitle_entry(3, "S_TEXT/UTF8", vec![]),
        ],
        points,
    );
    assert_eq!(reference(&data).await.map(|s| s.len()), Some(20));
}

/// Phase 1 gate: a clear two frames before the next show is one moment,
/// timed as the show, since a line starts when it is seen.
#[tokio::test]
async fn a_clear_just_before_a_show_takes_the_shows_time() {
    let mut points = Vec::new();
    for t in lines(10_000, 3_000, 25) {
        points.push(cue_point(t - 83, &[2]));
        points.push(cue_point(t, &[2]));
    }
    let data = mkv_subtitled(
        1_000_000,
        vec![subtitle_entry(2, "S_HDMV/PGS", vec![])],
        points,
    );
    let Ok(InFile::Pictures(pictures)) = found(&data).await else {
        panic!("picture candidates");
    };
    let want: Vec<u32> = lines(10_000, 3_000, 25)
        .into_iter()
        .map(|t| t as u32)
        .collect();
    assert_eq!(pictures[0].starts, want);
}

/// An MP4 whose one `tx3g` track (handler `sbtl`, media scale 1000) holds
/// samples of `sizes` bytes, `delta` ms apart, under the edits `(duration
/// at movie scale 600, media time, rate)`, with a `ctts` box when `ctts`,
/// and an `stsz` counting `counted` samples. `moov` after `mdat`.
fn mp4_text(sizes: &[u32], delta: u32, edits: &[(u32, i32, u32)], ctts: bool) -> Vec<u8> {
    mp4_text_counted(sizes, delta, edits, ctts, sizes.len() as u32)
}

fn mp4_text_counted(
    sizes: &[u32],
    delta: u32,
    edits: &[(u32, i32, u32)],
    ctts: bool,
    counted: u32,
) -> Vec<u8> {
    let extra = if ctts {
        vec![full(b"ctts", &[0, 0, 0, 1, 0, 0, 0, 1, 0, 0, 0, 0])]
    } else {
        Vec::new()
    };
    mp4_text_with(sizes, delta, edits, &extra, counted)
}

/// `mp4_text` with `extra` boxes closing the sample tables, in order.
fn mp4_text_with(
    sizes: &[u32],
    delta: u32,
    edits: &[(u32, i32, u32)],
    extra: &[Vec<u8>],
    counted: u32,
) -> Vec<u8> {
    let mut mdhd = vec![0; 8];
    mdhd.extend(1000u32.to_be_bytes());
    mdhd.extend((sizes.len() as u32 * delta).to_be_bytes());
    mdhd.extend(packed_lang("eng"));
    mdhd.extend([0, 0]);
    let mut hdlr = vec![0; 4];
    hdlr.extend(b"sbtl");
    hdlr.extend([0; 13]);
    let mut stts = 1u32.to_be_bytes().to_vec();
    stts.extend((sizes.len() as u32).to_be_bytes());
    stts.extend(delta.to_be_bytes());
    let mut stsz = vec![0; 4];
    stsz.extend(counted.to_be_bytes());
    sizes.iter().for_each(|s| stsz.extend(s.to_be_bytes()));
    let mut stbl = vec![
        full(
            b"stsd",
            &[&1u32.to_be_bytes()[..], &bx(b"tx3g", &[0; 38])].concat(),
        ),
        full(b"stts", &stts),
        full(b"stsz", &stsz),
        full(b"stco", &[0, 0, 0, 1, 0, 0, 0, 8]),
    ];
    stbl.extend(extra.iter().cloned());
    let mdia = bx(
        b"mdia",
        &[
            full(b"mdhd", &mdhd),
            full(b"hdlr", &hdlr),
            bx(b"minf", &bx(b"stbl", &stbl.concat())),
        ]
        .concat(),
    );
    let edts = if edits.is_empty() {
        Vec::new()
    } else {
        let mut e = (edits.len() as u32).to_be_bytes().to_vec();
        for (duration, media, rate) in edits {
            e.extend(duration.to_be_bytes());
            e.extend(media.to_be_bytes());
            e.extend(rate.to_be_bytes());
        }
        bx(b"edts", &full(b"elst", &e))
    };
    let text = bx(b"trak", &[full(b"tkhd", &[0; 80]), mdia, edts].concat());
    let moov = bx(b"moov", &[mvhd(600, 600 * 3_600), text].concat());
    let ftyp = bx(b"ftyp", &[&b"isom"[..], &[0, 0, 2, 0], b"isom"].concat());
    [ftyp, bx(b"mdat", &[0; 64]), moov].concat()
}

/// A line every 2 s from 1 s: 30 text samples between 31 empty ones.
fn alternating() -> Vec<u32> {
    (0..61).map(|i| if i % 2 == 1 { 12 } else { 2 }).collect()
}

/// Decision 8: an MP4's `tx3g` lines on the movie timeline, through the
/// text track's own edit list, once: none, a leading empty edit, a trim.
#[tokio::test]
async fn mp4_text_lines_start_on_the_movie_timeline() {
    let plain: Vec<u32> = (0..30).map(|i| 1_000 + i * 2_000).collect();
    let shifted =
        |by: i64| -> Vec<u32> { plain.iter().map(|&t| (i64::from(t) + by) as u32).collect() };
    let rate = 0x1_0000;
    for (edits, want) in [
        (vec![], plain.clone()),
        (vec![(600 * 61, 0, rate)], plain.clone()),
        // 7 s of nothing, then the track: lines 7 s later.
        (
            vec![(600 * 7, -1, rate), (600 * 61, 0, rate)],
            shifted(7_000),
        ),
        // The track from its first line: lines 1 s earlier.
        (vec![(600 * 60, 1_000, rate)], shifted(-1_000)),
    ] {
        let data = mp4_text(&alternating(), 1_000, &edits, false);
        assert_eq!(found(&data).await, Ok(InFile::Mp4(want)), "{edits:?}");
    }
}

/// Decision 8: an edit list that is not one plain map, presentation
/// offsets, or tables that disagree are refused.
#[tokio::test]
async fn mp4_text_with_edits_it_cannot_map_is_refused() {
    let rate = 0x1_0000;
    let refused = Err(ReferenceReason::Mp4EditListUnsupported);
    for (edits, ctts) in [
        (vec![], true),
        (vec![(600 * 61, 0, 2 * rate)], false),
        (
            vec![(600, -1, rate), (600, -1, rate), (600 * 61, 0, rate)],
            false,
        ),
        (vec![(600 * 30, 0, rate), (600 * 30, 30_000, rate)], false),
        // Lines before the edit's start, or after its end.
        (vec![(600 * 50, 5_000, rate)], false),
        (vec![(600 * 30, 0, rate)], false),
    ] {
        let data = mp4_text(&alternating(), 1_000, &edits, ctts);
        assert_eq!(found(&data).await, refused, "{edits:?} ctts {ctts}");
    }
    let miscounted = mp4_text_counted(&alternating(), 1_000, &[], false, 60);
    assert_eq!(found(&miscounted).await, refused);
}

/// Reads at or past `from` fail: a read that timed out partway.
struct Cut {
    inner: Mem,
    from: u64,
}

impl RangeReader for Cut {
    fn len(&self) -> BoxFuture<'_, Result<u64, ProbeError>> {
        self.inner.len()
    }

    fn read_at(&self, offset: u64, len: u64) -> BoxFuture<'_, Result<Bytes, ProbeError>> {
        if offset >= self.from {
            return Box::pin(async { Err(ProbeError::Http("timed out".into())) });
        }
        self.inner.read_at(offset, len)
    }
}

/// An edit list that is present but cannot be read is refused, never
/// taken for no edit list: here a 7 s leading empty edit whose body
/// straddles a cache block that times out (the text track's `edts` is
/// the file's last box, so nothing else reads that block).
#[tokio::test]
async fn mp4_text_with_an_unread_edit_list_is_refused() {
    let rate = 0x1_0000;
    let edits = [(600 * 7, -1, rate), (600 * 61, 0, rate)];
    let data = mp4_text(&alternating(), 1_000, &edits, false);
    let ftyp = 20;
    let elst = data.windows(4).rposition(|w| w == b"elst").unwrap() - 4;
    // The elst header read ends 16 bytes in, its body runs to 40: a block
    // boundary 24 bytes in splits them.
    let block = 64 * 1024;
    let mut pad = (block - (elst + 24) % block) % block;
    if pad < 8 {
        pad += block;
    }
    let free = bx(b"free", &vec![0; pad - 8]);
    let data = [&data[..ftyp], &free, &data[ftyp..]].concat();
    let from = (elst + pad + 24) as u64;
    assert_eq!(from % block as u64, 0);
    assert_eq!(data.len(), elst + pad + 40, "edts is the last box");
    let reader = Cut {
        inner: mem(&data),
        from,
    };
    let probed = run(&reader).await;
    let found = subtitle_reference(&reader, &probed, &CancellationToken::new()).await;
    assert_eq!(found, Err(ReferenceReason::Mp4EditListUnsupported));
    // Read in full, the same file times its lines 7 s late.
    let whole = mem(&data);
    let probed = run(&whole).await;
    let want: Vec<u32> = (0..30).map(|i| 8_000 + i * 2_000).collect();
    assert_eq!(
        subtitle_reference(&whole, &probed, &CancellationToken::new()).await,
        Ok(InFile::Mp4(want))
    );
}

/// Code review r2: an `edts` whose header cannot be read may hold an
/// edit list, so the track is refused rather than read as having none:
/// here the text track's last box starts on a cache block that times out.
#[tokio::test]
async fn mp4_text_whose_boxes_were_not_all_read_is_refused() {
    let rate = 0x1_0000;
    let edits = [(600 * 2, -1, rate), (600 * 61, 0, rate)];
    let data = mp4_text(&alternating(), 1_000, &edits, false);
    let ftyp = 20;
    let edts = data.windows(4).rposition(|w| w == b"edts").unwrap() - 4;
    let block = 64 * 1024;
    let mut pad = (block - edts % block) % block;
    if pad < 8 {
        pad += block;
    }
    let free = bx(b"free", &vec![0; pad - 8]);
    let data = [&data[..ftyp], &free, &data[ftyp..]].concat();
    let from = (edts + pad) as u64;
    assert_eq!(from % block as u64, 0);
    assert_eq!(&data[from as usize + 4..from as usize + 8], b"edts");
    let reader = Cut {
        inner: mem(&data),
        from,
    };
    let probed = run(&reader).await;
    let found = subtitle_reference(&reader, &probed, &CancellationToken::new()).await;
    assert_eq!(found, Err(ReferenceReason::Mp4EditListUnsupported));
    // Read in full, the same file times its lines 2 s late.
    let whole = mem(&data);
    let probed = run(&whole).await;
    let want: Vec<u32> = (0..30).map(|i| 3_000 + i * 2_000).collect();
    assert_eq!(
        subtitle_reference(&whole, &probed, &CancellationToken::new()).await,
        Ok(InFile::Mp4(want))
    );
}

/// Reads of one cache block fail: a block that timed out in the middle.
struct Hole {
    inner: Mem,
    from: u64,
}

impl RangeReader for Hole {
    fn len(&self) -> BoxFuture<'_, Result<u64, ProbeError>> {
        self.inner.len()
    }

    fn read_at(&self, offset: u64, len: u64) -> BoxFuture<'_, Result<Bytes, ProbeError>> {
        if offset < self.from + 64 * 1024 && offset + len > self.from {
            return Box::pin(async { Err(ProbeError::Http("timed out".into())) });
        }
        self.inner.read_at(offset, len)
    }
}

/// Code review r3: a readable edit list does not prove the
/// track's boxes were all read. Here the `ctts` header (presentation
/// offsets of 3 s) sits alone in a cache block that times out, behind a
/// readable `elst`, `stts` and `stsz`: the track is refused, not timed by
/// its decode times.
#[tokio::test]
async fn mp4_text_with_a_readable_edit_list_and_an_unread_box_is_refused() {
    let rate = 0x1_0000;
    let edits = [(600 * 61, 0, rate)];
    let ctts = full(b"ctts", &[0, 0, 0, 1, 0, 0, 0, 1, 0, 0, 0xB, 0xB8]);
    let block = 64 * 1024;
    let build = |pad: usize| {
        let before = bx(b"free", &vec![0; pad]);
        let after = bx(b"free", &vec![0; block]);
        mp4_text_with(
            &alternating(),
            1_000,
            &edits,
            &[before, ctts.clone(), after],
            61,
        )
    };
    let at = |data: &[u8]| data.windows(4).rposition(|w| w == b"ctts").unwrap() - 4;
    let pad = (block - at(&build(0)) % block) % block;
    let data = build(pad);
    let from = at(&data);
    assert_eq!(from % block, 0, "ctts starts a cache block");
    let reader = Hole {
        inner: mem(&data),
        from: from as u64,
    };
    let probed = run(&reader).await;
    let found = subtitle_reference(&reader, &probed, &CancellationToken::new()).await;
    assert_eq!(found, Err(ReferenceReason::Mp4EditListUnsupported));
}

fn hvcc(profile: u8, level: u8, bit_depth: u8, avg_fps_x256: u16) -> Vec<u8> {
    let mut c = vec![
        1, profile, 0x60, 0, 0, 0, 0x90, 0, 0, 0, 0, 0, level, 0xF0, 0, 0xFC,
    ];
    c.push(0xFD);
    c.push(0xF8 | (bit_depth - 8));
    c.push(0xF8 | (bit_depth - 8));
    c.extend_from_slice(&avg_fps_x256.to_be_bytes());
    c.extend_from_slice(&[0x0F, 0]);
    c
}

/// DOVIDecoderConfigurationRecord, 24 bytes.
fn dovi(profile: u8, level: u8, el: bool, compat: u8) -> Vec<u8> {
    let mut c = vec![
        1,
        0,
        profile << 1 | level >> 5,
        (level & 0x1F) << 3 | 1 << 2 | u8::from(el) << 1 | 1,
        compat << 4,
    ];
    c.resize(24, 0);
    c
}

fn mkv_track(kind: u64, codec: &str, extra: Vec<Vec<u8>>) -> Vec<u8> {
    let mut kids = vec![eu(0xD7, 1), eu(0x83, kind), es(0x86, codec)];
    kids.extend(extra);
    em(0xAE, &kids)
}

fn audio_ch(n: u64) -> Vec<u8> {
    em(0xE1, &[el(0xB5, &48000f64.to_be_bytes()), eu(0x9F, n)])
}

fn mkv_hdr10() -> Vec<u8> {
    let info = em(
        INFO,
        &[
            eu(0x2A_D7B1, 1_000_000),
            el(0x4489, &5_400_000f64.to_be_bytes()),
        ],
    );
    let video = mkv_track(
        1,
        "V_MPEGH/ISO/HEVC",
        vec![
            el(0x63A2, &hvcc(2, 153, 10, 0)),
            eu(0x23_E383, 41_708_333),
            em(
                0xE0,
                &[
                    eu(0xB0, 3840),
                    eu(0xBA, 2160),
                    em(0x55B0, &[eu(0x55B2, 10), eu(0x55BA, 16), eu(0x55BB, 9)]),
                ],
            ),
        ],
    );
    let tracks = em(
        TRACKS,
        &[
            video,
            mkv_track(
                2,
                "A_EAC3",
                vec![
                    es(0x536E, "English DDP 5.1 Atmos"),
                    es(0x22_B59C, "eng"),
                    audio_ch(6),
                ],
            ),
            mkv_track(
                2,
                "A_TRUEHD",
                vec![
                    es(0x536E, "TrueHD 7.1"),
                    es(0x22_B59C, "eng"),
                    es(0x22_B59D, "en-US"),
                    eu(0x88, 0),
                    // FlagVisualImpaired: described for blind viewers.
                    eu(0x55AC, 1),
                    audio_ch(8),
                ],
            ),
            mkv_track(
                2,
                "A_AAC",
                vec![
                    es(0x536E, "Commentary"),
                    es(0x22_B59C, "jpn"),
                    eu(0x88, 0),
                    audio_ch(2),
                ],
            ),
            mkv_track(
                2,
                "A_AAC",
                vec![
                    es(0x536E, "English Audio Description"),
                    es(0x22_B59C, "eng"),
                    eu(0x88, 0),
                    audio_ch(2),
                ],
            ),
            mkv_track(
                0x11,
                "S_TEXT/ASS",
                vec![es(0x536E, "Signs"), es(0x22_B59C, "eng"), eu(0x55AA, 1)],
            ),
            mkv_track(0x11, "S_HDMV/PGS", vec![eu(0x88, 0), eu(0x55AB, 1)]),
            mkv_track(
                0x11,
                "S_TEXT/UTF8",
                vec![
                    es(0x536E, "Forced (SDH)"),
                    es(0x22_B59C, "und"),
                    eu(0x88, 0),
                ],
            ),
        ],
    );
    let attachments = em(
        ATTACHMENTS,
        &[
            font("Arial.ttf", "font/ttf", 80 * 1024),
            font("Noto.otf", "font/otf", 40 * 1024),
        ],
    );
    mkv(info, tracks, Some(attachments), 300 * 1024, true)
}

fn font(name: &str, mime: &str, size: usize) -> Vec<u8> {
    em(
        0x61A7,
        &[
            es(0x466E, name),
            es(0x4660, mime),
            el(0x465C, &vec![0xAA; size]),
            eu(0x46AE, 7),
        ],
    )
}

/// Anime-style release: 40 fonts of 100 KiB, more than the byte budget.
fn mkv_many_fonts() -> Vec<u8> {
    let tracks = em(TRACKS, &[mkv_track(0x11, "S_TEXT/ASS", vec![])]);
    let fonts: Vec<_> = (0..40)
        .map(|i| font(&format!("font{i}.ttf"), "font/ttf", 100 * 1024))
        .collect();
    mkv(
        em(INFO, &[]),
        tracks,
        Some(em(ATTACHMENTS, &fonts)),
        100 * 1024,
        true,
    )
}

fn mkv_dv_p7() -> Vec<u8> {
    let video = mkv_track(
        1,
        "V_MPEGH/ISO/HEVC",
        vec![
            el(0x63A2, &hvcc(2, 153, 10, 24 * 256)),
            em(
                0xE0,
                &[
                    eu(0xB0, 3840),
                    eu(0xBA, 2160),
                    em(0x55B0, &[eu(0x55BA, 16)]),
                ],
            ),
            em(
                0x41E4,
                &[
                    eu(0x41E7, u64::from(u32::from_be_bytes(*b"dvcC"))),
                    el(0x41ED, &dovi(7, 6, true, 6)),
                ],
            ),
        ],
    );
    let tracks = em(TRACKS, &[video, mkv_track(2, "A_DTS", vec![audio_ch(6)])]);
    mkv(
        em(INFO, &[eu(0x2A_D7B1, 1_000_000)]),
        tracks,
        None,
        1024,
        false,
    )
}

// ---------------------------------------------------------------- MP4 writer

fn bx(kind: &[u8; 4], body: &[u8]) -> Vec<u8> {
    [&((body.len() + 8) as u32).to_be_bytes()[..], kind, body].concat()
}

fn full(kind: &[u8; 4], body: &[u8]) -> Vec<u8> {
    bx(kind, &[&[0, 0, 0, 0][..], body].concat())
}

fn mvhd(scale: u32, duration: u32) -> Vec<u8> {
    let mut b = vec![0; 8];
    b.extend(scale.to_be_bytes());
    b.extend(duration.to_be_bytes());
    b.resize(96, 0);
    full(b"mvhd", &b)
}

fn packed_lang(lang: &str) -> [u8; 2] {
    let v = lang
        .bytes()
        .fold(0u16, |acc, c| acc << 5 | u16::from(c - 0x60));
    v.to_be_bytes()
}

fn visual(kind: &[u8; 4], w: u16, h: u16, children: &[Vec<u8>]) -> Vec<u8> {
    let mut b = vec![0; 6];
    b.extend([0, 1]);
    b.extend([0; 16]);
    b.extend(w.to_be_bytes());
    b.extend(h.to_be_bytes());
    b.extend(0x0048_0000u32.to_be_bytes());
    b.extend(0x0048_0000u32.to_be_bytes());
    b.extend([0; 4]);
    b.extend(1u16.to_be_bytes());
    b.extend([0; 32]);
    b.extend(0x18u16.to_be_bytes());
    b.extend(0xFFFFu16.to_be_bytes());
    assert_eq!(b.len(), 78);
    b.extend(children.concat());
    bx(kind, &b)
}

fn sound(kind: &[u8; 4], channels: u16, children: &[Vec<u8>]) -> Vec<u8> {
    let mut b = vec![0; 6];
    b.extend([0, 1]);
    b.extend([0; 8]);
    b.extend(channels.to_be_bytes());
    b.extend(16u16.to_be_bytes());
    b.extend([0; 4]);
    b.extend((48000u32 << 16).to_be_bytes());
    assert_eq!(b.len(), 28);
    b.extend(children.concat());
    bx(kind, &b)
}

struct Trak<'a> {
    handler: &'a [u8; 4],
    name: &'a str,
    lang: &'a str,
    scale: u32,
    duration: u32,
    entry: Vec<u8>,
    stts: Vec<(u32, u32)>,
    samples: u32,
    edit: Option<u32>,
}

fn trak(t: Trak<'_>) -> Vec<u8> {
    let mut mdhd = vec![0; 8];
    mdhd.extend(t.scale.to_be_bytes());
    mdhd.extend(t.duration.to_be_bytes());
    mdhd.extend(packed_lang(t.lang));
    mdhd.extend([0, 0]);
    let mut hdlr = vec![0; 4];
    hdlr.extend(t.handler);
    hdlr.extend([0; 12]);
    hdlr.extend(t.name.as_bytes());
    hdlr.push(0);
    let mut stts = (t.stts.len() as u32).to_be_bytes().to_vec();
    for (n, d) in &t.stts {
        stts.extend(n.to_be_bytes());
        stts.extend(d.to_be_bytes());
    }
    let mut stsz = vec![0; 4];
    stsz.extend(t.samples.to_be_bytes());
    stsz.extend(vec![0; 4 * t.samples as usize]);
    let stbl = bx(
        b"stbl",
        &[
            full(b"stsd", &[&1u32.to_be_bytes()[..], &t.entry].concat()),
            full(b"stts", &stts),
            full(b"stsz", &stsz),
            full(b"stco", &[0, 0, 0, 1, 0, 0, 0, 8]),
        ]
        .concat(),
    );
    let mdia = bx(
        b"mdia",
        &[
            full(b"mdhd", &mdhd),
            full(b"hdlr", &hdlr),
            bx(b"minf", &stbl),
        ]
        .concat(),
    );
    let edts = t.edit.map_or_else(Vec::new, |d| {
        let mut e = 1u32.to_be_bytes().to_vec();
        e.extend(d.to_be_bytes());
        e.extend(0u32.to_be_bytes());
        e.extend(0x0001_0000u32.to_be_bytes());
        bx(b"edts", &full(b"elst", &e))
    });
    bx(b"trak", &[full(b"tkhd", &[0; 80]), edts, mdia].concat())
}

/// HEVC DV P8.1 + HDR10, E-AC-3 JOC, AAC and a tx3g track, `moov` after `mdat`.
fn mp4_dv_tail(samples: u32) -> Vec<u8> {
    let colr = bx(b"colr", &[&b"nclx"[..], &[0, 9, 0, 16, 0, 9, 0]].concat());
    let video = trak(Trak {
        handler: b"vide",
        name: "VideoHandler",
        lang: "und",
        scale: 24000,
        duration: 129_600 * 1001,
        entry: visual(
            b"hvc1",
            3840,
            2160,
            &[
                bx(b"hvcC", &hvcc(2, 153, 10, 0)),
                bx(b"dvvC", &dovi(8, 6, false, 1)),
                colr,
            ],
        ),
        stts: vec![(129_600, 1001)],
        samples,
        edit: None,
    });
    let eac3 = trak(Trak {
        handler: b"soun",
        name: "Surround Atmos",
        lang: "eng",
        scale: 48000,
        duration: 48000 * 5400,
        entry: sound(
            b"ec-3",
            2,
            &[bx(b"dec3", &[0x14, 0x00, 0x20, 0x0F, 0x00, 0x01, 0x10])],
        ),
        stts: vec![(1, 1536)],
        samples: 1,
        edit: None,
    });
    let aac = trak(Trak {
        handler: b"soun",
        name: "SoundHandler",
        lang: "deu",
        scale: 48000,
        duration: 48000 * 5400,
        entry: sound(b"mp4a", 2, &[full(b"esds", &[3, 0])]),
        stts: vec![(1, 1024)],
        samples: 1,
        edit: None,
    });
    let text = trak(Trak {
        handler: b"sbtl",
        name: "",
        lang: "fra",
        scale: 1000,
        duration: 5_400_000,
        entry: bx(b"tx3g", &[0; 38]),
        stts: vec![(1, 1000)],
        samples: 1,
        edit: None,
    });
    let moov = bx(
        b"moov",
        &[mvhd(1000, 5_400_000), video, eac3, aac, text].concat(),
    );
    let ftyp = bx(
        b"ftyp",
        &[&b"isom"[..], &[0, 0, 2, 0], b"isomiso2"].concat(),
    );
    [ftyp, bx(b"mdat", &vec![0x11; 300 * 1024]), moov].concat()
}

/// H.264 High 4.1 + AC-3 5.1 in a QuickTime file with `moov` first.
fn mov_avc_head() -> Vec<u8> {
    let mut avcc = vec![1, 100, 0, 41, 0xFF, 0xE1];
    avcc.extend(4u16.to_be_bytes());
    avcc.extend([0x67, 100, 0, 41]);
    avcc.push(1);
    avcc.extend(2u16.to_be_bytes());
    avcc.extend([0x68, 0xEE]);
    let video = trak(Trak {
        handler: b"vide",
        name: "Core Media Video",
        lang: "und",
        scale: 12800,
        duration: 250 * 512,
        entry: visual(b"avc1", 1920, 1080, &[bx(b"avcC", &avcc)]),
        stts: vec![(100, 512), (150, 512)],
        samples: 250,
        edit: Some(60_000),
    });
    let ac3 = trak(Trak {
        handler: b"soun",
        name: "",
        lang: "spa",
        scale: 48000,
        duration: 48000 * 100,
        entry: sound(b"ac-3", 2, &[bx(b"dac3", &[0x10, 0x3D, 0xE0])]),
        stts: vec![(1, 1536)],
        samples: 1,
        edit: None,
    });
    let moov = bx(b"moov", &[mvhd(600, 0), video, ac3].concat());
    let ftyp = bx(b"ftyp", &[&b"qt  "[..], &[0, 0, 2, 0], b"qt  "].concat());
    [ftyp, moov, bx(b"mdat", &vec![0x22; 4096])].concat()
}

// ---------------------------------------------------------------- MKV tests

#[tokio::test]
async fn mkv_hevc_hdr10_tracks_fonts_and_tail_cues() {
    let data = mkv_hdr10();
    let p = run(&mem(&data)).await;
    assert_eq!(val(&p.container), Container::Matroska);
    assert_eq!(val(&p.duration_ms), 5_400_000);
    assert_eq!(p.duration_ms.provenance, Provenance::ContainerHeader);

    let v = p.video.as_ref().unwrap();
    assert_eq!(val(&v.codec), VideoCodec::Hevc);
    assert_eq!(val(&v.profile), "Main 10");
    assert_eq!(val(&v.level), "5.1");
    assert_eq!((val(&v.width), val(&v.height)), (3840, 2160));
    assert!((val(&v.fps) - 23.976).abs() < 0.001);
    assert_eq!(val(&v.bit_depth), 10);
    assert_eq!(val(&v.hdr), vec![Hdr::Hdr10]);
    assert_eq!(v.dv_profile, Field::unknown());

    let [eac3, truehd, aac, described] = &p.audio[..] else {
        panic!("{:?}", p.audio)
    };
    // Core backlog C35: the container's flag, or the name.
    assert_eq!(
        truehd.audio_description,
        Field::new(true, Provenance::ContainerHeader)
    );
    assert_eq!(
        described.audio_description,
        Field::new(true, Provenance::ParsedName)
    );
    assert!(eac3.audio_description.value != Some(true));
    assert!(aac.audio_description.value != Some(true));
    assert_eq!(val(&eac3.codec), AudioCodec::Eac3);
    assert_eq!(val(&eac3.channels), 6);
    assert_eq!(eac3.atmos_hint, Field::new(true, Provenance::ParsedName));
    assert!(val(&eac3.default));
    assert_eq!(val(&truehd.codec), AudioCodec::TrueHd);
    assert_eq!(val(&truehd.channels), 8);
    assert_eq!(val(&truehd.language), "en-US");
    assert_eq!(truehd.atmos_hint, Field::unknown());
    assert!(!val(&truehd.default));
    assert_eq!(val(&aac.codec), AudioCodec::Aac);
    assert_eq!(val(&aac.language), "jpn");
    assert_eq!(val(&aac.title), "Commentary");
    assert!(!val(&aac.atmos_hint));

    let [ass, pgs, srt] = &p.subtitles[..] else {
        panic!("{:?}", p.subtitles)
    };
    assert_eq!(val(&ass.codec), SubtitleCodec::Ass);
    assert_eq!(ass.forced, Field::new(true, Provenance::ContainerHeader));
    assert!(val(&ass.default));
    assert_eq!(ass.hearing_impaired, Field::unknown());
    assert_eq!(val(&pgs.codec), SubtitleCodec::Pgs);
    assert_eq!(val(&pgs.language), "eng");
    assert!(val(&pgs.hearing_impaired));
    assert_eq!(val(&srt.codec), SubtitleCodec::Srt);
    assert_eq!(srt.language, Field::unknown());
    assert_eq!(srt.forced, Field::new(true, Provenance::ParsedName));
    assert_eq!(
        srt.hearing_impaired,
        Field::new(true, Provenance::ParsedName)
    );

    let names: Vec<_> = p
        .attachments
        .iter()
        .map(|a| (val(&a.filename), val(&a.mime)))
        .collect();
    assert_eq!(
        names,
        [
            ("Arial.ttf".into(), "font/ttf".into()),
            ("Noto.otf".to_string(), "font/otf".to_string())
        ]
    );

    let cues = val(&p.seek_index);
    assert_eq!(cues.offset + cues.len, data.len() as u64);
    assert!(cues.offset > 400 * 1024, "cues at the tail");
    assert!(!p.budget_exhausted && !p.cancelled && p.error.is_none());
    // Head, attachments and the tail block; the 300 KiB cluster is skipped.
    assert!(p.bytes_read <= 4 * BLOCK_SIZE, "{}", p.bytes_read);
}

#[tokio::test]
async fn mkv_fonts_over_budget_still_get_cues_first() {
    let data = mkv_many_fonts();
    let reader = mem(&data);
    let p = run(&reader).await;
    // Cues are read before the font walk, which then runs out of bytes.
    let cues = val(&p.seek_index);
    assert_eq!(cues.offset + cues.len, data.len() as u64);
    assert!(p.budget_exhausted);
    assert!(
        (10..40).contains(&p.attachments.len()),
        "{}",
        p.attachments.len()
    );
    assert_eq!(val(&p.attachments[0].filename), "font0.ttf");
    assert_eq!(val(&p.subtitles[0].codec), SubtitleCodec::Ass);
    assert!(p.bytes_read <= ProbeBudget::default().max_bytes);
    // The SeekHead already located everything, so the block holding the
    // first Cluster header (after 4 MB of fonts) is never fetched.
    // Cluster: 12 byte header, 17 byte Timestamp, 9 + 100 KiB SimpleBlock.
    let cluster = data.len() as u64 - cues.len - (12 + 17 + 9 + 100 * 1024);
    let cluster_block = cluster / BLOCK_SIZE * BLOCK_SIZE;
    let log = reader.log.lock().unwrap().clone();
    assert!(!log.contains(&cluster_block), "{log:?}");
    assert_eq!(log[1], cues.offset / BLOCK_SIZE * BLOCK_SIZE, "{log:?}");
}

#[tokio::test]
async fn mkv_dolby_vision_p7_without_seek_head() {
    let p = run(&mem(&mkv_dv_p7())).await;
    let v = p.video.unwrap();
    assert_eq!(val(&v.dv_profile), 7);
    assert_eq!(val(&v.dv_bl_compat_id), 6);
    assert_eq!(val(&v.hdr), vec![Hdr::DolbyVision, Hdr::Hdr10]);
    // No DefaultDuration: fps from the hvcC average frame rate.
    assert_eq!(val(&v.fps), 24.0);
    assert_eq!(p.duration_ms, Field::unknown());
    assert_eq!(p.seek_index, Field::unknown());
    assert_eq!(val(&p.audio[0].codec), AudioCodec::Dts);
    assert_eq!(val(&p.audio[0].channels), 6);
}

// ---------------------------------------------------------------- MP4 tests

#[tokio::test]
async fn mp4_dv_p81_eac3_joc_with_moov_at_tail() {
    let data = mp4_dv_tail(1000);
    let p = run(&mem(&data)).await;
    assert_eq!(val(&p.container), Container::Mp4);
    assert_eq!(val(&p.duration_ms), 5_400_000);
    let v = p.video.as_ref().unwrap();
    assert_eq!(val(&v.codec), VideoCodec::Hevc);
    assert_eq!(val(&v.profile), "Main 10");
    assert_eq!(val(&v.bit_depth), 10);
    assert_eq!((val(&v.width), val(&v.height)), (3840, 2160));
    assert!((val(&v.fps) - 23.976).abs() < 0.001);
    assert_eq!(val(&v.dv_profile), 8);
    assert_eq!(val(&v.dv_bl_compat_id), 1);
    assert_eq!(val(&v.hdr), vec![Hdr::DolbyVision, Hdr::Hdr10]);

    let [eac3, aac] = &p.audio[..] else {
        panic!("{:?}", p.audio)
    };
    assert_eq!(val(&eac3.codec), AudioCodec::Eac3);
    assert_eq!(val(&eac3.channels), 6);
    assert_eq!(
        eac3.atmos_hint,
        Field::new(true, Provenance::ContainerHeader)
    );
    assert_eq!(val(&eac3.language), "eng");
    assert_eq!(val(&eac3.title), "Surround Atmos");
    assert_eq!(val(&aac.codec), AudioCodec::Aac);
    assert_eq!(val(&aac.channels), 2);
    assert_eq!(val(&aac.language), "deu");
    assert_eq!(aac.title, Field::unknown());
    assert!(!val(&aac.atmos_hint));

    let [sub] = &p.subtitles[..] else {
        panic!("{:?}", p.subtitles)
    };
    assert_eq!(val(&sub.codec), SubtitleCodec::MovText);
    assert_eq!(val(&sub.language), "fra");

    let moov = val(&p.seek_index);
    assert_eq!(moov.offset + moov.len, data.len() as u64);
    assert!(!p.budget_exhausted);
}

#[tokio::test]
async fn mov_avc_with_moov_at_head() {
    let p = run(&mem(&mov_avc_head())).await;
    assert_eq!(val(&p.container), Container::QuickTime);
    // mvhd duration is 0, so the edit list decides: 60000 / 600 s.
    assert_eq!(val(&p.duration_ms), 100_000);
    let v = p.video.unwrap();
    assert_eq!(val(&v.codec), VideoCodec::H264);
    assert_eq!(val(&v.profile), "High");
    assert_eq!(val(&v.level), "4.1");
    assert_eq!(val(&v.bit_depth), 8);
    assert_eq!(val(&v.fps), 25.0);
    // No colr box and no Dolby Vision record: HDR is unknown, not SDR.
    assert_eq!(v.hdr, Field::unknown());
    assert_eq!(val(&p.audio[0].codec), AudioCodec::Ac3);
    assert_eq!(val(&p.audio[0].channels), 6);
    assert_eq!(val(&p.audio[0].language), "spa");
}

#[tokio::test]
async fn mp4_moov_larger_than_budget_is_walked_lazily() {
    // 130k samples: a 520 KB stsz inside a moov bigger than the budget.
    let data = mp4_dv_tail(130_000);
    let budget = ProbeBudget {
        max_bytes: 5 * BLOCK_SIZE,
        ..Default::default()
    };
    let p = probe(&mem(&data), budget, &CancellationToken::new()).await;
    let moov = val(&p.seek_index);
    assert!(moov.len > budget.max_bytes, "{moov:?}");
    assert_eq!(val(&p.video.unwrap().dv_profile), 8);
    assert_eq!(p.audio.len(), 2);
    assert_eq!(p.subtitles.len(), 1);
    assert!(p.bytes_read <= budget.max_bytes);
}

// ---------------------------------------------------------------- budget, cancel, errors

#[tokio::test]
async fn byte_budget_exhausted_keeps_partial_results() {
    // MP4: only the head block fits, moov at the tail is out of reach.
    let one_block = ProbeBudget {
        max_bytes: BLOCK_SIZE,
        ..Default::default()
    };
    let p = probe(&mem(&mp4_dv_tail(10)), one_block, &CancellationToken::new()).await;
    assert!(p.budget_exhausted);
    assert_eq!(val(&p.container), Container::Mp4);
    assert!(p.video.is_none());
    assert_eq!(p.bytes_read, BLOCK_SIZE);

    // MKV: head and Cues fit; the second font header, one block further,
    // does not.
    let two_blocks = ProbeBudget {
        max_bytes: 2 * BLOCK_SIZE,
        ..Default::default()
    };
    let p = probe(&mem(&mkv_hdr10()), two_blocks, &CancellationToken::new()).await;
    assert!(p.budget_exhausted);
    assert!(p.video.is_some());
    assert_eq!(p.audio.len(), 4);
    assert!(p.seek_index.value.is_some());
    assert_eq!(p.attachments.len(), 1);
}

#[tokio::test(start_paused = true)]
async fn time_budget_and_cancellation() {
    let slow = Mem {
        delay: Duration::from_millis(400),
        ..mem(&mkv_hdr10())
    };
    let budget = ProbeBudget {
        max_time: Duration::from_millis(1000),
        ..Default::default()
    };
    let p = probe(&slow, budget, &CancellationToken::new()).await;
    assert!(p.budget_exhausted && !p.cancelled);
    assert_eq!(p.elapsed, Duration::from_millis(1000));
    // Head and Cues landed at 400 and 800 ms; the font prefetch did not.
    assert!(p.video.is_some());
    assert!(p.seek_index.value.is_some());
    assert_eq!(p.attachments.len(), 1);

    let cancel = CancellationToken::new();
    let trigger = cancel.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(100)).await;
        trigger.cancel();
    });
    let p = probe(&slow, ProbeBudget::default(), &cancel).await;
    assert!(p.cancelled && !p.budget_exhausted);
    assert_eq!(p.elapsed, Duration::from_millis(100));
    assert_eq!(p.container, Field::unknown());
}

#[tokio::test]
async fn reader_errors_are_reported() {
    let broken = Mem {
        fail: true,
        ..mem(&mkv_hdr10())
    };
    let p = run(&broken).await;
    assert_eq!(p.error, Some(ProbeError::Http("boom".into())));
    assert_eq!(p.container, Field::unknown());
}

// ---------------------------------------------------------------- OpenSubtitles hash

#[tokio::test]
async fn opensubtitles_hash_matches_reference() {
    // Expected value from the reference Python implementation in the
    // OpenSubtitles docs, run over the same bytes.
    let data: Vec<u8> = (0..200_000u32).map(|i| ((i * 7 + 3) % 251) as u8).collect();
    let (hash, size) = opensubtitles_hash(&mem(&data)).await.unwrap();
    assert_eq!((hash.as_str(), size), ("e6ed0e283146465f", 200_000));
    // All zero: the hash is the size.
    let (hash, _) = opensubtitles_hash(&mem(&[0; 131_072])).await.unwrap();
    assert_eq!(hash, "0000000000020000");
    assert_eq!(
        opensubtitles_hash(&mem(&[0; 1000])).await,
        Err(ProbeError::Truncated)
    );
}

// ---------------------------------------------------------------- HTTP

/// Minimal HTTP/1.1 file server; `ranges` false answers every request 200.
async fn serve(data: Vec<u8>, ranges: bool) -> (String, Arc<AtomicUsize>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let hits = Arc::new(AtomicUsize::new(0));
    let counter = hits.clone();
    let data = Arc::new(data);
    tokio::spawn(async move {
        while let Ok((mut sock, _)) = listener.accept().await {
            let (data, counter) = (data.clone(), counter.clone());
            tokio::spawn(async move {
                let mut buf = vec![0u8; 8192];
                let mut n = 0;
                while !buf[..n].windows(4).any(|w| w == b"\r\n\r\n") {
                    match sock.read(&mut buf[n..]).await {
                        Ok(0) | Err(_) => return,
                        Ok(r) => n += r,
                    }
                }
                counter.fetch_add(1, Ordering::SeqCst);
                let head = String::from_utf8_lossy(&buf[..n]).to_ascii_lowercase();
                let range = head
                    .lines()
                    .find_map(|l| l.strip_prefix("range: bytes="))
                    .and_then(|r| {
                        let (a, b) = r.trim().split_once('-')?;
                        Some((a.parse::<usize>().ok()?, b.parse::<usize>().ok()?))
                    })
                    .filter(|_| ranges);
                let (status, extra, body) = match range {
                    Some((a, _)) if a >= data.len() => {
                        ("416 Range Not Satisfiable", String::new(), &data[..0])
                    }
                    Some((a, b)) => {
                        let b = b.min(data.len() - 1);
                        let cr = format!("Content-Range: bytes {a}-{b}/{}\r\n", data.len());
                        ("206 Partial Content", cr, &data[a..=b])
                    }
                    None => ("200 OK", String::new(), &data[..]),
                };
                let head = format!(
                    "HTTP/1.1 {status}\r\nContent-Length: {}\r\n{extra}Connection: close\r\n\r\n",
                    body.len()
                );
                let _ = sock.write_all(head.as_bytes()).await;
                let _ = sock.write_all(body).await;
                let _ = sock.shutdown().await;
            });
        }
    });
    (format!("http://{addr}/file"), hits)
}

fn http_reader(url: &str, cache: Arc<ByteCache>) -> HttpRangeReader {
    let http = HttpClient::new(ClientConfig::default()).unwrap();
    HttpRangeReader::new(http, url, Vec::new(), cache).allow_private(true)
}

#[tokio::test]
async fn http_reader_learns_length_and_shares_the_cache() {
    let data = mkv_hdr10();
    let (url, hits) = serve(data.clone(), true).await;
    let cache = Arc::new(ByteCache::new(8 << 20));
    let reader = http_reader(&url, cache.clone());
    assert_eq!(reader.len().await.unwrap(), data.len() as u64);
    assert_eq!(hits.load(Ordering::SeqCst), 1);
    // Inside the first block: served from the cache.
    assert_eq!(&reader.read_at(10, 100).await.unwrap()[..], &data[10..110]);
    assert_eq!(hits.load(Ordering::SeqCst), 1);
    let at = 2 * BLOCK_SIZE as usize + 5;
    assert_eq!(
        &reader.read_at(at as u64, 10).await.unwrap()[..],
        &data[at..at + 10]
    );
    assert_eq!(hits.load(Ordering::SeqCst), 2);
    assert!(
        reader
            .read_at(data.len() as u64 + 10, 5)
            .await
            .unwrap()
            .is_empty()
    );

    let over_http = run(&reader).await;
    let in_memory = run(&mem(&data)).await;
    assert_eq!(over_http.video, in_memory.video);
    assert_eq!(over_http.audio, in_memory.audio);
    assert_eq!(over_http.attachments, in_memory.attachments);
    assert_eq!(over_http.seek_index, in_memory.seek_index);

    // A second reader for the same URL starts warm.
    let before = hits.load(Ordering::SeqCst);
    let warm = http_reader(&url, cache);
    warm.read_at(0, 1000).await.unwrap();
    assert_eq!(hits.load(Ordering::SeqCst), before);
}

#[tokio::test]
async fn http_reader_reports_ignored_range() {
    let (url, _) = serve(vec![7; 300 * 1024], false).await;
    let reader = http_reader(&url, Arc::new(ByteCache::new(1 << 20)));
    assert_eq!(reader.len().await, Err(ProbeError::RangeUnsupported));
    let p = run(&reader).await;
    assert_eq!(p.error, Some(ProbeError::RangeUnsupported));

    // A small file sent whole with 200 is still usable.
    let data = mov_avc_head();
    let (url, _) = serve(data.clone(), false).await;
    let reader = http_reader(&url, Arc::new(ByteCache::new(1 << 20)));
    assert_eq!(reader.len().await.unwrap(), data.len() as u64);
    let p = run(&reader).await;
    assert_eq!(val(&p.video.unwrap().codec), VideoCodec::H264);
}

#[tokio::test]
async fn opensubtitles_hash_over_http() {
    let data: Vec<u8> = (0..200_000u32).map(|i| ((i * 7 + 3) % 251) as u8).collect();
    let (url, hits) = serve(data, true).await;
    let reader = http_reader(&url, Arc::new(ByteCache::new(1 << 20)));
    let (hash, size) = opensubtitles_hash(&reader).await.unwrap();
    assert_eq!((hash.as_str(), size), ("e6ed0e283146465f", 200_000));
    assert_eq!(hits.load(Ordering::SeqCst), 2);
}

// ---------------------------------------------------------------- fuzz

fn probe_blocking(data: Vec<u8>) -> StreamProbe {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .build()
        .unwrap();
    rt.block_on(async { run(&mem(&data)).await })
}

static SEEDS: std::sync::LazyLock<[Vec<u8>; 4]> =
    std::sync::LazyLock::new(|| [mkv_hdr10(), mkv_dv_p7(), mp4_dv_tail(50), mov_avc_head()]);

proptest! {
    #![proptest_config(ProptestConfig::with_cases(2048))]

    #[test]
    fn random_bytes_never_panic(
        prefix in prop_oneof![
            Just(vec![]),
            Just(vec![0x1A, 0x45, 0xDF, 0xA3]),
            Just(b"\0\0\0\x18ftypisom".to_vec()),
        ],
        tail in proptest::collection::vec(any::<u8>(), 0..2048),
    ) {
        probe_blocking([prefix, tail].concat());
    }

    #[test]
    fn mutated_files_never_panic(
        seed in 0usize..4,
        edits in proptest::collection::vec((any::<prop::sample::Index>(), any::<u8>()), 1..24),
        cut in any::<prop::sample::Index>(),
        truncate in any::<bool>(),
    ) {
        let mut data = SEEDS[seed].clone();
        // Bias edits toward the headers, where sizes and IDs live.
        let head = data.len().min(4096);
        for (i, (at, byte)) in edits.iter().enumerate() {
            let pos = if i % 2 == 0 { at.index(head) } else { at.index(data.len()) };
            data[pos] = *byte;
        }
        if truncate {
            data.truncate(cut.index(data.len()));
        }
        probe_blocking(data);
    }
}

// ---------------------------------------------------------------- hev1

/// A synthetic file from `tests/fixtures` (ffmpeg's testsrc, 64x64, 1 s).
fn fixture(name: &str) -> Vec<u8> {
    let path = format!("{}/tests/fixtures/{name}", env!("CARGO_MANIFEST_DIR"));
    std::fs::read(path).unwrap()
}

fn at(data: &[u8], kind: &[u8; 4]) -> u64 {
    data.windows(4)
        .position(|w| w == kind)
        .expect("type in file") as u64
}

async fn hev1(data: &[u8]) -> Vec<Hev1Entry> {
    hev1_entries(
        &mem(data),
        ProbeBudget::default(),
        &CancellationToken::new(),
    )
    .await
}

/// ffmpeg's hev1 files carry VPS, SPS and PPS in `hvcC`: the entry is
/// found where `moov` sits, at the head or after `mdat`, and the full
/// probe reports the same.
#[tokio::test]
async fn hev1_entries_are_found_with_moov_at_the_head_or_the_tail() {
    for name in ["hev1-moov-head.mp4", "hev1-moov-tail.mp4"] {
        let data = fixture(name);
        let want = vec![Hev1Entry {
            fourcc_at: at(&data, b"hev1"),
            serve_as: *b"hvc1",
            parameter_sets: true,
        }];
        assert_eq!(hev1(&data).await, want, "{name}");
        assert_eq!(run(&mem(&data)).await.hev1, want, "{name}");
    }
}

/// An `hvcC` with no parameter set arrays: listed, but not relabelable.
#[tokio::test]
async fn an_hev1_entry_without_parameter_sets_says_so() {
    let mut data = fixture("hev1-moov-tail.mp4");
    let record = at(&data, b"hvcC") as usize + 4;
    data[record + 22] = 0; // numOfArrays
    let want = vec![Hev1Entry {
        fourcc_at: at(&data, b"hev1"),
        serve_as: *b"hvc1",
        parameter_sets: false,
    }];
    assert_eq!(hev1(&data).await, want);
}

/// Dolby Vision's `dvhe` is listed to serve as `dvh1`, and `dvh1` is left
/// alone. ffmpeg writes no `dvhe`, so the hev1 fixture's type is set to it.
#[tokio::test]
async fn a_dvhe_entry_serves_as_dvh1_and_dvh1_is_left_alone() {
    let mut data = fixture("hev1-moov-head.mp4");
    let fourcc = at(&data, b"hev1") as usize;
    data[fourcc..fourcc + 4].copy_from_slice(b"dvhe");
    let want = vec![Hev1Entry {
        fourcc_at: fourcc as u64,
        serve_as: *b"dvh1",
        parameter_sets: true,
    }];
    assert_eq!(hev1(&data).await, want);
    data[fourcc..fourcc + 4].copy_from_slice(b"dvh1");
    assert!(hev1(&data).await.is_empty());
}

/// `hvc1` and H.264 files have none, and any other container costs one
/// read: its first bytes, read as a box of 1 MiB, would send an MP4 walk on.
#[tokio::test]
async fn hvc1_h264_and_other_containers_have_no_hev1_entries() {
    for name in ["hvc1.mp4", "h264.mp4"] {
        assert!(hev1(&fixture(name)).await.is_empty(), "{name}");
    }
    let mut other = vec![0, 0x10, 0, 0];
    other.extend_from_slice(b"RIFF");
    other.resize(2 << 20, 0);
    let reader = mem(&other);
    let found = hev1_entries(&reader, ProbeBudget::default(), &CancellationToken::new()).await;
    assert!(found.is_empty());
    assert_eq!(*reader.log.lock().unwrap(), vec![0]);
}
