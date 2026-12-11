//! Container probe for remote media.
//!
//! [`probe`] reads MKV and MP4 headers through a [`RangeReader`] inside a byte
//! and time budget and returns a [`StreamProbe`] whose fields each carry a
//! provenance. Reads are block aligned so they can share a [`ByteCache`] with
//! the loopback server. [`opensubtitles_hash`] computes the classic movie hash.

mod blocks;
mod cache;
mod codec;
// mq-rt: native-only
#[cfg(not(target_arch = "wasm32"))]
mod file;
mod http;
mod io;
mod mkv;
mod mp4;

use bytes::Bytes;
use futures_util::future::BoxFuture;
use std::time::Duration;

pub use blocks::Blocks;
pub use cache::{BLOCK_SIZE, ByteCache};
#[cfg(not(target_arch = "wasm32"))]
pub use file::FileRangeReader;
pub use http::HttpRangeReader;
pub use tokio_util::sync::CancellationToken;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ProbeError {
    #[error("server ignored the range request")]
    RangeUnsupported,
    #[error("source length unknown")]
    UnknownLength,
    #[error("source shorter than expected")]
    Truncated,
    #[error("http: {0}")]
    Http(String),
}

/// Random access to a byte source. Futures are boxed so the trait stays
/// usable as `&dyn RangeReader`.
#[allow(clippy::len_without_is_empty)]
pub trait RangeReader: Send + Sync {
    /// Total length in bytes.
    fn len(&self) -> BoxFuture<'_, Result<u64, ProbeError>>;
    /// Up to `len` bytes at `offset`; shorter only at the end of the source.
    fn read_at(&self, offset: u64, len: u64) -> BoxFuture<'_, Result<Bytes, ProbeError>>;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProbeBudget {
    pub max_bytes: u64,
    pub max_time: Duration,
}

impl Default for ProbeBudget {
    fn default() -> Self {
        Self {
            max_bytes: 2 * 1024 * 1024,
            max_time: Duration::from_millis(1500),
        }
    }
}

/// Where a value came from. This crate produces `ContainerHeader` and
/// `ParsedName`; the playback session merges `AddonHint` and `Sampled`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Provenance {
    ContainerHeader,
    Sampled,
    AddonHint,
    ParsedName,
    #[default]
    Unknown,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Field<T> {
    pub value: Option<T>,
    pub provenance: Provenance,
}

impl<T> Default for Field<T> {
    fn default() -> Self {
        Self::unknown()
    }
}

impl<T> Field<T> {
    pub const fn unknown() -> Self {
        Self {
            value: None,
            provenance: Provenance::Unknown,
        }
    }

    pub const fn new(value: T, provenance: Provenance) -> Self {
        Self {
            value: Some(value),
            provenance,
        }
    }

    pub(crate) fn header(value: Option<T>) -> Self {
        value.map_or_else(Self::unknown, |v| Self::new(v, Provenance::ContainerHeader))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Container {
    Matroska,
    WebM,
    Mp4,
    QuickTime,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VideoCodec {
    H264,
    Hevc,
    Av1,
    Vp9,
    Vp8,
    Mpeg2,
    Mpeg4,
    Vvc,
    Other(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AudioCodec {
    Aac,
    Ac3,
    Eac3,
    TrueHd,
    Dts,
    Flac,
    Opus,
    Vorbis,
    Mp3,
    Mp2,
    Pcm,
    Alac,
    Other(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SubtitleCodec {
    Srt,
    /// ASS and SSA; libass renders both.
    Ass,
    WebVtt,
    Pgs,
    VobSub,
    DvbSub,
    MovText,
    Ttml,
    Other(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hdr {
    Hdr10,
    Hlg,
    DolbyVision,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct VideoInfo {
    pub codec: Field<VideoCodec>,
    /// Codec profile name, for example "Main 10" or "High".
    pub profile: Field<String>,
    /// Codec level, for example "5.1".
    pub level: Field<String>,
    pub width: Field<u32>,
    pub height: Field<u32>,
    pub fps: Field<f64>,
    pub bit_depth: Field<u8>,
    /// Known and empty means SDR.
    pub hdr: Field<Vec<Hdr>>,
    pub dv_profile: Field<u8>,
    pub dv_bl_compat_id: Field<u8>,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct AudioTrack {
    pub codec: Field<AudioCodec>,
    pub channels: Field<u8>,
    pub language: Field<String>,
    pub title: Field<String>,
    pub default: Field<bool>,
    pub forced: Field<bool>,
    pub atmos_hint: Field<bool>,
    /// Described for blind and low-vision viewers (audio description): the
    /// container's flag, or the track's name ("Audio Description").
    pub audio_description: Field<bool>,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct SubtitleTrack {
    /// The container's track number (MKV `TrackNumber`), which its Cues
    /// name.
    pub number: Option<u64>,
    pub codec: Field<SubtitleCodec>,
    pub language: Field<String>,
    pub title: Field<String>,
    pub default: Field<bool>,
    pub forced: Field<bool>,
    pub hearing_impaired: Field<bool>,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Attachment {
    pub filename: Field<String>,
    pub mime: Field<String>,
}

/// An MP4 or MOV video sample entry of type `hev1` (HEVC) or `dvhe` (Dolby
/// Vision): parameter sets that may come in band. Apple's AVFoundation
/// decodes these only as `hvc1` and `dvh1` entries: an `hev1` file plays
/// its sound with no picture. The same entry served under the other type
/// decodes when its `hvcC` carries the parameter sets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Hev1Entry {
    /// File offset of the entry's four-byte type.
    pub fourcc_at: u64,
    /// The type Apple decodes: `hvc1` for `hev1`, `dvh1` for `dvhe`.
    pub serve_as: [u8; 4],
    /// The `hvcC` holds VPS, SPS and PPS: served as `serve_as` it plays on
    /// Apple. Without them it plays there in no form.
    pub parameter_sets: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ByteSpan {
    pub offset: u64,
    pub len: u64,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct StreamProbe {
    pub container: Field<Container>,
    pub duration_ms: Field<u64>,
    pub video: Option<VideoInfo>,
    pub audio: Vec<AudioTrack>,
    pub subtitles: Vec<SubtitleTrack>,
    pub attachments: Vec<Attachment>,
    /// MKV `Cues` or MP4 `moov`: the region a player reads to seek.
    pub seek_index: Field<ByteSpan>,
    /// MKV `TimestampScale`: nanoseconds per tick of a Cues time.
    pub timestamp_scale_ns: Option<u64>,
    /// Every video track's `hev1` and `dvhe` sample entries (MP4 and MOV
    /// only).
    pub hev1: Vec<Hev1Entry>,
    pub budget_exhausted: bool,
    pub cancelled: bool,
    /// Error that stopped the probe early, for example `RangeUnsupported`.
    pub error: Option<ProbeError>,
    pub bytes_read: u64,
    pub elapsed: Duration,
}

/// Probes the container headers. Never fails: missing facts stay `Unknown`
/// and the flags say why the probe stopped.
pub async fn probe(
    reader: &dyn RangeReader,
    budget: ProbeBudget,
    cancel: &CancellationToken,
) -> StreamProbe {
    let started = mq_rt::Instant::now();
    let mut src = io::Src::new(reader, budget, cancel);
    let mut out = StreamProbe::default();
    src.load_len().await;
    if let Some(head) = src.read(0, 16).await {
        if mkv::sniff(&head) {
            mkv::probe(&mut src, &mut out).await;
        } else if mp4::sniff(&head) {
            mp4::probe(&mut src, &mut out).await;
        }
    }
    out.budget_exhausted = src.exhausted;
    out.cancelled = src.cancelled;
    out.error = src.error;
    out.bytes_read = src.bytes_read;
    out.elapsed = started.elapsed();
    out
}

/// Whether a file's first bytes are a video container's: Matroska or
/// WebM, MP4 or MOV, MPEG-TS, AVI. A download whose source answered with a
/// page (a dead debrid link, a captive portal) is refused by this
/// (plans/offline-downloads.md 4.7).
pub fn looks_like_video(head: &[u8]) -> bool {
    let ts = head.len() > 188 && head[0] == 0x47 && head[188] == 0x47;
    let avi = head.len() >= 12 && &head[..4] == b"RIFF" && &head[8..12] == b"AVI ";
    mkv::sniff(head) || mp4::sniff(head) || ts || avi
}

/// The `hev1` and `dvhe` sample entries of an MP4 or MOV file; none for any
/// other container. Only the MP4 path runs, so a Matroska file costs one
/// read.
pub async fn hev1_entries(
    reader: &dyn RangeReader,
    budget: ProbeBudget,
    cancel: &CancellationToken,
) -> Vec<Hev1Entry> {
    let mut src = io::Src::new(reader, budget, cancel);
    let mut out = StreamProbe::default();
    src.load_len().await;
    if src.read(0, 16).await.is_some_and(|head| mp4::sniff(&head)) {
        mp4::probe(&mut src, &mut out).await;
    }
    out.hev1
}

/// How much the reference read may take: the Cues of a two-hour film with
/// thirty subtitle tracks are about 1 MiB.
const REFERENCE_BUDGET: ProbeBudget = ProbeBudget {
    max_bytes: 8 * 1024 * 1024,
    max_time: Duration::from_secs(6),
};

/// The fewest cue starts a reference track needs.
const REFERENCE_MIN_STARTS: usize = 20;

/// Starts closer than this are one line (ASS layers, a line split in two).
const SAME_LINE_MS: u32 = 100;

/// Why a play's subtitles are, or are not, timed against a reference
/// (plans/2026-12-11-subtitle-timing-v2.md decision 19): one per source
/// tried, said in the log and counted on the device. The hash reasons live
/// here too, so one type names them all.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReferenceReason {
    /// The file's own text track (Matroska Cues).
    InFileText,
    /// The file's own picture track, and its lines.
    InFilePicture {
        codec: SubtitleCodec,
        lines: usize,
    },
    /// Text tracks whose blocks the Cues do not name.
    TextNotIndexed(usize),
    /// Picture tracks whose blocks the Cues do not name.
    PictureNotIndexed(usize),
    /// Picture tracks with no majority among them (decision 6).
    PicturesDisagree,
    NoSubtitleTrack,
    /// The MP4's own `tx3g` track.
    Mp4Text,
    /// An MP4 text track whose edits or tables are not one plain map.
    Mp4EditListUnsupported,
    NotMatroska,
    NoIndex,
    IndexUnread,
    TooFewLines,
    NoReader,
    /// Hash rows read (with those unread), distinct sources among them, and
    /// the largest group that agrees.
    Hash {
        rows: usize,
        distinct: usize,
        agree: usize,
    },
}

impl ReferenceReason {
    /// The reason without its counts: the device tally's key.
    pub fn kind(&self) -> String {
        match self {
            Self::InFilePicture { codec, .. } => format!("in-file picture {}", picture(codec)),
            Self::TextNotIndexed(_) => "text tracks not indexed".into(),
            Self::PictureNotIndexed(_) => "picture tracks not indexed".into(),
            Self::Hash { .. } => "hash".into(),
            other => other.to_string(),
        }
    }
}

impl std::fmt::Display for ReferenceReason {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::InFileText => f.write_str("in-file text"),
            Self::InFilePicture { codec, lines } => {
                write!(f, "in-file picture ({} {lines})", picture(codec))
            }
            Self::TextNotIndexed(n) => write!(f, "text tracks not indexed ({n})"),
            Self::PictureNotIndexed(n) => write!(f, "picture tracks not indexed ({n})"),
            Self::PicturesDisagree => f.write_str("picture tracks disagree"),
            Self::NoSubtitleTrack => f.write_str("no subtitle track"),
            Self::Mp4Text => f.write_str("mp4 text"),
            Self::Mp4EditListUnsupported => f.write_str("mp4 edit list unsupported"),
            Self::NotMatroska => f.write_str("not matroska"),
            Self::NoIndex => f.write_str("no index"),
            Self::IndexUnread => f.write_str("index unread"),
            Self::TooFewLines => f.write_str("too few lines"),
            Self::NoReader => f.write_str("no reader"),
            Self::Hash {
                rows,
                distinct,
                agree,
            } => write!(f, "hash rows {rows}, distinct {distinct}, agree {agree}"),
        }
    }
}

/// A picture codec's short name.
fn picture(codec: &SubtitleCodec) -> &'static str {
    match codec {
        SubtitleCodec::Pgs => "pgs",
        SubtitleCodec::VobSub => "vobsub",
        SubtitleCodec::DvbSub => "dvb",
        _ => "other",
    }
}

/// The file's own lines a timing reference is taken from.
#[derive(Debug, Clone, PartialEq)]
pub enum InFile {
    /// The text track v1 picks, from the Matroska Cues.
    Text(Vec<u32>),
    /// The MP4's `tx3g` track, on the movie timeline.
    Mp4(Vec<u32>),
    /// Picture tracks with enough starts, the most lines first: the caller
    /// picks one (decision 6).
    Pictures(Vec<Picture>),
}

/// A picture subtitle track's starts: every cue point, clears included.
#[derive(Debug, Clone, PartialEq)]
pub struct Picture {
    pub codec: SubtitleCodec,
    pub starts: Vec<u32>,
}

/// When the file's own subtitle lines start, from the index alone (MKV
/// Cues, MP4 sample tables; no text is read). A text track first: not
/// forced, not commentary or signs, plain before hearing impaired, a plain
/// text track before an ASS one, then the most lines. Else the picture
/// tracks, for the caller to pick from. Else why not.
pub async fn subtitle_reference(
    reader: &dyn RangeReader,
    probe: &StreamProbe,
    cancel: &CancellationToken,
) -> Result<InFile, ReferenceReason> {
    let mut src = io::Src::new(reader, REFERENCE_BUDGET, cancel);
    match probe.container.value {
        Some(Container::Matroska | Container::WebM) => {}
        Some(Container::Mp4) => {
            let span = probe.seek_index.value.ok_or(ReferenceReason::NoIndex)?;
            src.load_len().await;
            let starts = mp4::text_starts(&mut src, span).await?;
            return (starts.len() >= REFERENCE_MIN_STARTS)
                .then(|| InFile::Mp4(one_per_line(starts)))
                .ok_or(ReferenceReason::TooFewLines);
        }
        _ => return Err(ReferenceReason::NotMatroska),
    }
    let text: Vec<&SubtitleTrack> = probe
        .subtitles
        .iter()
        .filter(|t| usable(t, &TEXT))
        .collect();
    let pictures: Vec<&SubtitleTrack> = probe
        .subtitles
        .iter()
        .filter(|t| usable(t, &PICTURE))
        .collect();
    let numbers: Vec<u64> = text
        .iter()
        .chain(&pictures)
        .filter_map(|t| t.number)
        .collect();
    if numbers.is_empty() {
        return Err(ReferenceReason::NoSubtitleTrack);
    }
    let span = probe.seek_index.value.ok_or(ReferenceReason::NoIndex)?;
    src.load_len().await;
    let cues = mkv::element(&mut src, span.offset, mkv::CUES)
        .await
        .ok_or(ReferenceReason::IndexUnread)?;
    let scale = probe.timestamp_scale_ns.unwrap_or(1_000_000);
    let found = mkv::cue_starts(&cues, scale, &numbers);
    if let Some(reference) = rank_reference(&probe.subtitles, &found) {
        return Ok(reference);
    }
    // Nothing in the Cues at all: the tracks are there, their blocks are
    // not indexed (streamed blocks may read them, decision 2).
    let silent = found.iter().all(|(_, s)| s.is_empty());
    let named = |t: &[&SubtitleTrack]| t.iter().filter(|t| t.number.is_some()).count();
    Err(match (silent, named(&text)) {
        (true, 0) => ReferenceReason::PictureNotIndexed(named(&pictures)),
        (true, n) => ReferenceReason::TextNotIndexed(n),
        (false, _) => ReferenceReason::TooFewLines,
    })
}

/// The file's own lines a timing reference is taken from, of `found`
/// starts per track number (sorted ms, from the index or from served
/// blocks) of `tracks`: the text track v1 takes, else the picture tracks
/// with enough starts, the most lines first. Tracks are never pooled.
pub fn rank_reference(tracks: &[SubtitleTrack], found: &[(u64, Vec<u32>)]) -> Option<InFile> {
    let of = |codecs: &[SubtitleCodec]| -> Vec<&SubtitleTrack> {
        tracks.iter().filter(|t| usable(t, codecs)).collect()
    };
    let (text, pictures) = (
        starts_of(found, &of(&TEXT)),
        starts_of(found, &of(&PICTURE)),
    );
    if let Some(starts) = best_text(&text) {
        return Some(InFile::Text(starts));
    }
    let mut indexed: Vec<Picture> = pictures
        .iter()
        .filter_map(|(t, starts)| {
            Some(Picture {
                codec: t.codec.value.clone()?,
                starts: one_per_picture(starts),
            })
        })
        .filter(|p| p.starts.len() >= REFERENCE_MIN_STARTS)
        .collect();
    indexed.sort_by_key(|p| std::cmp::Reverse(p.starts.len()));
    (!indexed.is_empty()).then_some(InFile::Pictures(indexed))
}

/// Each of `tracks` with its starts.
fn starts_of<'a>(
    found: &[(u64, Vec<u32>)],
    tracks: &[&'a SubtitleTrack],
) -> Vec<(&'a SubtitleTrack, Vec<u32>)> {
    found
        .iter()
        .filter_map(|(n, starts)| {
            let track = tracks.iter().find(|t| t.number == Some(*n))?;
            Some((*track, starts.clone()))
        })
        .collect()
}

/// The text track v1 takes, when one has enough lines.
fn best_text(text: &[(&SubtitleTrack, Vec<u32>)]) -> Option<Vec<u32>> {
    text.iter()
        .map(|(track, starts)| {
            let hearing = track.hearing_impaired.value == Some(true);
            // An ASS track may be typeset (signs, karaoke) with many more
            // lines than speech: a plain one first.
            let styled = track.codec.value == Some(SubtitleCodec::Ass);
            ((!hearing, !styled), one_per_line(starts.clone()))
        })
        .filter(|(_, starts)| starts.len() >= REFERENCE_MIN_STARTS)
        .max_by_key(|(rank, starts)| (*rank, starts.len()))
        .map(|(_, starts)| starts)
}

const TEXT: [SubtitleCodec; 3] = [
    SubtitleCodec::Srt,
    SubtitleCodec::Ass,
    SubtitleCodec::WebVtt,
];
const PICTURE: [SubtitleCodec; 3] = [
    SubtitleCodec::Pgs,
    SubtitleCodec::VobSub,
    SubtitleCodec::DvbSub,
];

/// A track of one of `codecs` that can stand for when lines are spoken:
/// not forced, not commentary, signs or songs.
fn usable(t: &SubtitleTrack, codecs: &[SubtitleCodec]) -> bool {
    let title = t.title.value.as_deref();
    t.codec.value.as_ref().is_some_and(|c| codecs.contains(c))
        && t.forced.value != Some(true)
        && !["commentary", "signs", "songs"]
            .iter()
            .any(|w| codec::name_has(title, w))
}

/// Sorted starts with those of one line merged.
fn one_per_line(starts: Vec<u32>) -> Vec<u32> {
    let mut out: Vec<u32> = Vec::with_capacity(starts.len());
    for s in starts {
        if out
            .last()
            .is_none_or(|&last| s.saturating_sub(last) >= SAME_LINE_MS)
        {
            out.push(s);
        }
    }
    out
}

/// Picture events with those of one moment merged into the last: a clear
/// two frames before the next line's show stands for that show, so its
/// time is the show's.
fn one_per_picture(starts: &[u32]) -> Vec<u32> {
    let mut out: Vec<u32> = Vec::with_capacity(starts.len());
    for &s in starts {
        match out.last_mut() {
            Some(last) if s.saturating_sub(*last) < SAME_LINE_MS => *last = s,
            _ => out.push(s),
        }
    }
    out
}

/// OpenSubtitles hash: file size plus the wrapping sum of the little-endian
/// u64 words of the first and last 64 KiB, as 16 hex digits.
pub async fn opensubtitles_hash(reader: &dyn RangeReader) -> Result<(String, u64), ProbeError> {
    const CHUNK: u64 = 64 * 1024;
    let size = reader.len().await?;
    if size < CHUNK {
        return Err(ProbeError::Truncated);
    }
    let head = reader.read_at(0, CHUNK).await?;
    let tail = reader.read_at(size - CHUNK, CHUNK).await?;
    if head.len() as u64 != CHUNK || tail.len() as u64 != CHUNK {
        return Err(ProbeError::Truncated);
    }
    let hash = head
        .as_chunks::<8>()
        .0
        .iter()
        .chain(tail.as_chunks::<8>().0)
        .fold(size, |acc, w| acc.wrapping_add(u64::from_le_bytes(*w)));
    Ok((format!("{hash:016x}"), size))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Starts within 100 ms of `u32::MAX` (a malformed file) merge without
    /// overflowing.
    #[test]
    fn starts_at_the_end_of_the_range_merge() {
        let end = u32::MAX;
        assert_eq!(one_per_line(vec![1, end - 50, end]), vec![1, end - 50]);
        assert_eq!(one_per_picture(&[1, end - 50, end]), vec![1, end]);
    }
}
