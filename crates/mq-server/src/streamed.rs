//! Subtitle blocks read from the bytes served to the player, as a growing
//! timing reference for a Matroska file whose index leaves its subtitle
//! tracks out (plans/2026-12-11-subtitle-timing-v2.md decision 10). The tap
//! sits on every body `serve` answers with, from the first byte of the
//! play; it never waits and makes no request of its own.

use crate::{Partial, PartialSource, Playback, Playhead, Reference, count, pick_picture};
use axum::body::Body;
use axum::response::Response;
use bytes::Bytes;
use futures_util::StreamExt;
use http::{StatusCode, header};
use mq_media::{Blocks, InFile, SubtitleCodec, SubtitleTrack};
use std::sync::{Arc, OnceLock, Weak};
use tokio::sync::{mpsc, watch};

/// Chunks queued for the reader; more are dropped (a cluster they cut
/// stays unobserved), so the body never waits.
const QUEUE: usize = 64;
/// Chunks parsed per pass over the queue before the reader yields: the
/// queue holds `QUEUE`, and a producer on another worker can refill it, so
/// one poll would otherwise parse without end.
const DRAIN_MAX: usize = 8;
/// Playing time from the source's start with no cluster read whole yet:
/// `streamed unavailable`. Playing time after which it gives up, and
/// observed time, both without a commit (decision 3).
const UNAVAILABLE_AFTER_MS: u64 = 10 * 60_000;
const PLAYING_MAX_MS: u64 = 45 * 60_000;
const OBSERVED_MAX_MS: u64 = 30 * 60_000;
/// A step between two progress reports counts as played up to this long.
const STEP_MAX_MS: u64 = 15_000;
/// The reference is rebuilt (a walk of the starts and the spans read) once
/// this many more subtitle blocks or this much more film was read, or the
/// file became complete; never per chunk or per cluster, so a long play in
/// small clusters costs as many walks as a play in large ones. A line is
/// decided again every ten lines.
const REPUBLISH_LINES: usize = 10;
const REPUBLISH_OBSERVED_MS: u64 = 60_000;

pub(crate) type Tracks = (Vec<SubtitleTrack>, Vec<SubtitleCodec>);

/// One playback's tap and what the reference chain said of it.
pub(crate) struct Streamed {
    tx: OnceLock<mpsc::Sender<(u64, Bytes)>>,
    say: watch::Sender<Say>,
}

#[derive(Clone)]
pub(crate) enum Say {
    /// Nothing yet: blocks are read, nothing is published.
    Armed,
    /// The reference: blocks of the best of these tracks, and the picture
    /// codecs that apply.
    Eligible(Arc<Tracks>),
    /// Another reference rules: the reader stops.
    Dropped,
}

impl Default for Streamed {
    fn default() -> Self {
        Self {
            tx: OnceLock::new(),
            say: watch::Sender::new(Say::Armed),
        }
    }
}

impl Streamed {
    pub(crate) fn say(&self, say: Say) {
        self.say.send_replace(say);
    }

    /// The reader stopped before it was told the reference: none to give.
    pub(crate) fn gone(&self) -> bool {
        self.tx.get().is_some_and(mpsc::Sender::is_closed)
    }
}

/// `response` with every body byte also handed to the playback's reader,
/// at the file offset it was served from.
pub(crate) fn tapped(playback: &Arc<Playback>, response: Response) -> Response {
    let start = match response.status() {
        StatusCode::OK => 0,
        StatusCode::PARTIAL_CONTENT => match range_start(response.headers()) {
            Some(start) => start,
            None => return response,
        },
        _ => return response,
    };
    let tx = sender(playback);
    if tx.is_closed() {
        return response;
    }
    let (parts, body) = response.into_parts();
    let mut pos = start;
    let body = body.into_data_stream().map(move |chunk| {
        if let Ok(bytes) = &chunk {
            let _ = tx.try_send((pos, bytes.clone()));
            pos += bytes.len() as u64;
        }
        chunk
    });
    Response::from_parts(parts, Body::from_stream(body))
}

/// `bytes START-END/LEN`'s start.
fn range_start(headers: &http::HeaderMap) -> Option<u64> {
    let value = headers.get(header::CONTENT_RANGE)?.to_str().ok()?;
    value
        .trim()
        .strip_prefix("bytes ")?
        .split_once('-')?
        .0
        .trim()
        .parse()
        .ok()
}

/// The playback's reader, started by the first body.
fn sender(playback: &Arc<Playback>) -> mpsc::Sender<(u64, Bytes)> {
    playback
        .streamed
        .tx
        .get_or_init(|| {
            let (tx, rx) = mpsc::channel(QUEUE);
            let say = playback.streamed.say.subscribe();
            mq_rt::spawn(read(Arc::downgrade(playback), rx, say));
            tx
        })
        .clone()
}

/// Reads every served chunk until the chain says another reference rules,
/// the file proves not Matroska, or the source gives up; publishes what it
/// read once the chain says it is the reference.
async fn read(
    playback: Weak<Playback>,
    mut rx: mpsc::Receiver<(u64, Bytes)>,
    mut say: watch::Receiver<Say>,
) {
    let Some((released, mut playhead)) = playback
        .upgrade()
        .map(|p| (p.released.clone(), p.timing.playhead.subscribe()))
    else {
        return;
    };
    let mut blocks = Blocks::new();
    let mut feed: Option<Feed> = None;
    loop {
        if released.is_cancelled() {
            return;
        }
        match say.borrow_and_update().clone() {
            Say::Armed => {}
            Say::Eligible(tracks) if feed.is_none() => feed = Feed::start(&playback, tracks),
            Say::Eligible(_) => {}
            Say::Dropped => return,
        }
        if let Some(f) = feed.as_mut() {
            f.publish(&blocks);
            if let Some(why) = f.spent(&blocks, &playback) {
                f.give_up(&blocks, &playback, why);
                return;
            }
        }
        tokio::select! {
            chunk = rx.recv() => {
                let Some((pos, bytes)) = chunk else { return };
                blocks.feed(pos, &bytes);
                for _ in 1..DRAIN_MAX {
                    let Ok((pos, bytes)) = rx.try_recv() else { break };
                    blocks.feed(pos, &bytes);
                }
                // Nothing in this file can be a reference: let go.
                if blocks.over_budget() {
                    tracing::info!("subtitle reference: streamed blocks over budget");
                }
                if blocks.not_matroska() || blocks.over_budget() || blocks.no_subtitles() {
                    if let Some(f) = &feed {
                        f.hand_over(&playback, "streamed unavailable");
                    }
                    return;
                }
                mq_rt::yield_now().await;
            }
            said = say.changed() => if said.is_err() { return },
            heard = playhead.changed(), if feed.is_some() => {
                if heard.is_err() {
                    return;
                }
                let now = *playhead.borrow_and_update();
                if let (Some(f), Some(now)) = (feed.as_mut(), now) {
                    f.played(now);
                }
            }
            () = released.cancelled() => return,
        }
    }
}

/// The reader once it is the reference.
struct Feed {
    tx: watch::Sender<Partial>,
    tracks: Arc<Tracks>,
    /// Subtitle blocks, film read (ms) and completeness at the last rebuild.
    mark: Option<(usize, u64, bool)>,
    playing_ms: u64,
    last: Option<Playhead>,
    /// The playing time (ms) and observed minute when a limit last asked the
    /// runtime whether a committed line shows.
    asked: Option<(u64, u64)>,
}

impl Feed {
    fn start(playback: &Weak<Playback>, tracks: Arc<Tracks>) -> Option<Feed> {
        let playback = playback.upgrade()?;
        let (tx, rx) = watch::channel(Partial::new(PartialSource::Streamed));
        playback
            .timing
            .reference
            .send_replace(Reference::Growing(rx));
        Some(Feed {
            tx,
            tracks,
            mark: None,
            playing_ms: 0,
            last: None,
            asked: None,
        })
    }

    /// What the blocks hold now, once enough more was read.
    fn publish(&mut self, blocks: &Blocks) {
        let now = (blocks.lines(), blocks.observed_ms(), blocks.complete());
        let due = match self.mark {
            None => blocks.clusters() > 0,
            Some((lines, observed, complete)) => {
                now.2 != complete
                    || now.0 >= lines + REPUBLISH_LINES
                    || now.1 >= observed + REPUBLISH_OBSERVED_MS
            }
        };
        if !due {
            return;
        }
        self.mark = Some(now);
        let (tracks, live) = &*self.tracks;
        let (starts, shadow) = reference(tracks, live, &blocks.starts());
        self.tx.send_replace(Partial {
            starts: Arc::new(starts),
            observed: Arc::new(blocks.observed()),
            complete: blocks.complete(),
            source: PartialSource::Streamed,
            shadow,
        });
    }

    /// A progress report: the time since the last one counts as played
    /// when both say the play advances.
    fn played(&mut self, now: Playhead) {
        if let Some(last) = self.last.filter(|l| l.playing && now.playing) {
            let step = now.at.duration_since(last.at).as_millis() as u64;
            self.playing_ms += step.min(STEP_MAX_MS);
        }
        self.last = Some(now);
    }

    /// Why the source gives up, once it does: a limit of decision 3 is
    /// reached and no shown line holds a commit. Whether one shows is the
    /// runtime's to say, under its lock: asked once a limit is reached, and
    /// again only when the playing time or the observed minute moved, never
    /// per chunk.
    fn spent(&mut self, blocks: &Blocks, playback: &Weak<Playback>) -> Option<&'static str> {
        if blocks.complete() {
            return None;
        }
        let observed = blocks.observed_ms();
        let why = if blocks.clusters() == 0 && self.playing_ms >= UNAVAILABLE_AFTER_MS {
            "streamed unavailable"
        } else if self.playing_ms >= PLAYING_MAX_MS || observed >= OBSERVED_MAX_MS {
            "streamed limit"
        } else {
            return None;
        };
        let now = (self.playing_ms, observed / 60_000);
        if self.asked.replace(now) == Some(now) {
            return None;
        }
        let committed = playback.upgrade().is_some_and(|p| p.timing.watching());
        (!committed).then_some(why)
    }
}

/// The reference the blocks read so far give, by the indexed path's own
/// ranking (a text track, else the picture track a majority picks), and
/// whether it is a picture codec outside `live` (shadow).
fn reference(
    tracks: &[SubtitleTrack],
    live: &[SubtitleCodec],
    found: &[(u64, Vec<u32>)],
) -> (Vec<u32>, bool) {
    match mq_media::rank_reference(tracks, found) {
        Some(InFile::Text(starts) | InFile::Mp4(starts)) => (starts, false),
        Some(InFile::Pictures(mut pictures)) => {
            let lists: Vec<Vec<u32>> = pictures.iter().map(|p| p.starts.clone()).collect();
            match pick_picture(&lists) {
                Some(i) => {
                    let picture = pictures.swap_remove(i);
                    let shadow = !live.contains(&picture.codec);
                    (picture.starts, shadow)
                }
                None => (Vec::new(), false),
            }
        }
        None => (Vec::new(), false),
    }
}

impl Feed {
    /// Ends the source at a limit, after publishing what it read: the
    /// parser's total runs ahead of the last publish, and the line decides
    /// on what was published before the next source takes over.
    fn give_up(&mut self, blocks: &Blocks, playback: &Weak<Playback>, why: &str) {
        self.mark = None;
        self.publish(blocks);
        self.hand_over(playback, why);
    }

    /// The next source, audio, takes over in the same watch, while it
    /// still holds this feed: a reference the chain set since stays.
    fn hand_over(&self, playback: &Weak<Playback>, why: &str) {
        let Some(playback) = playback.upgrade() else {
            return;
        };
        let mine = self.tx.subscribe();
        let handed = playback.timing.reference.send_if_modified(|r| {
            let ours = matches!(r, Reference::Growing(rx) if rx.same_channel(&mine));
            if ours {
                *r = Reference::Growing(playback.timing.audio.tx.subscribe());
            }
            ours
        });
        if handed {
            count(&Arc::downgrade(&playback), why);
            tracing::info!("subtitle reference: audio ({why})");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn el(id: u32, body: &[u8]) -> Vec<u8> {
        let id = id.to_be_bytes();
        let skip = id.iter().position(|&b| b != 0).unwrap_or(3);
        let mut out = id[skip..].to_vec();
        out.push(0x01);
        out.extend_from_slice(&(body.len() as u64).to_be_bytes()[1..]);
        out.extend_from_slice(body);
        out
    }

    fn uint(id: u32, v: u64) -> Vec<u8> {
        el(id, &v.to_be_bytes())
    }

    /// A Matroska file of `clusters` one-second clusters with a subtitle
    /// block (track 1) in every fifth.
    fn film(clusters: u32) -> Vec<u8> {
        film_of(clusters, 1_000)
    }

    /// `clusters` clusters of `step` ms each, a subtitle block (track 1)
    /// every 5 s.
    fn film_of(clusters: u32, step: u32) -> Vec<u8> {
        let info = el(0x1549_A966, &uint(0x2A_D7B1, 1_000_000));
        let entry = [uint(0xD7, 1), uint(0x83, 0x11), el(0x86, b"S_TEXT/UTF8")].concat();
        let tracks = el(0x1654_AE6B, &el(0xAE, &entry));
        let mut segment = [info, tracks].concat();
        for c in 0..clusters {
            let mut kids = uint(0xE7, u64::from(c * step));
            if c % (5_000 / step) == 0 {
                kids.extend(el(0xA3, &[0x81, 0x01, 0x00, 0x80, b'x']));
            }
            segment.extend(el(0x1F43_B675, &kids));
        }
        [
            el(0x1A45_DFA3, &el(0x4282, b"matroska")),
            el(0x1853_8067, &segment),
        ]
        .concat()
    }

    /// Where each cluster of `bytes` starts.
    fn clusters_at(bytes: &[u8]) -> Vec<usize> {
        let id = 0x1F43_B675u32.to_be_bytes();
        (0..bytes.len() - 4)
            .filter(|&i| bytes[i..i + 4] == id)
            .collect()
    }

    /// Bytes allocated and not freed on this thread, for the long play's
    /// memory.
    struct Counting;

    thread_local! {
        static LIVE: std::cell::Cell<isize> = const { std::cell::Cell::new(0) };
    }

    // SAFETY: every call goes to the system allocator unchanged; the count
    // is a thread-local cell with no destructor.
    unsafe impl std::alloc::GlobalAlloc for Counting {
        unsafe fn alloc(&self, layout: std::alloc::Layout) -> *mut u8 {
            let _ = LIVE.try_with(|l| l.set(l.get() + layout.size() as isize));
            // SAFETY: the caller's layout, as given.
            unsafe { std::alloc::System.alloc(layout) }
        }

        unsafe fn dealloc(&self, ptr: *mut u8, layout: std::alloc::Layout) {
            let _ = LIVE.try_with(|l| l.set(l.get() - layout.size() as isize));
            // SAFETY: allocated above with this layout.
            unsafe { std::alloc::System.dealloc(ptr, layout) }
        }
    }

    #[global_allocator]
    static COUNTING: Counting = Counting;

    /// A three-hour play in 100 ms clusters, served in chunks of about one
    /// cluster each, as a slow or seeking player gives them (code review
    /// r1 #4 and r2): the reader keeps the subtitle starts and the merged
    /// spans read, not a record per cluster, and rebuilds its reference a
    /// number of times set by the lines and the film's length, not by how
    /// small its clusters are, each rebuild a walk of those alone.
    #[test]
    fn a_long_play_in_small_clusters_holds_and_rebuilds_boundedly() {
        let (clusters, step) = (3 * 36_000, 100);
        let bytes = film_of(clusters, step);
        let track = SubtitleTrack {
            number: Some(1),
            codec: mq_media::Field::new(SubtitleCodec::Srt, mq_media::Provenance::ContainerHeader),
            ..Default::default()
        };
        let (tx, mut rx) = watch::channel(Partial::new(PartialSource::Streamed));
        let mut feed = Feed {
            tx,
            tracks: Arc::new((vec![track], Vec::new())),
            mark: None,
            playing_ms: 0,
            last: None,
            asked: None,
        };
        let mut blocks = Blocks::new();
        let before = LIVE.with(std::cell::Cell::get);
        let (mut rebuilt, mut spent) = (0usize, std::time::Duration::ZERO);
        for (i, chunk) in bytes.chunks(40).enumerate() {
            blocks.feed((i * 40) as u64, chunk);
            let begun = std::time::Instant::now();
            feed.publish(&blocks);
            spent += begun.elapsed();
            if rx.has_changed().unwrap() {
                rx.borrow_and_update();
                rebuilt += 1;
            }
        }
        let held = LIVE.with(std::cell::Cell::get) - before;
        let p = rx.borrow().clone();
        assert!(p.complete);
        let lines = (clusters * step / 5_000) as usize;
        assert_eq!(p.starts.len(), lines);
        let film_ms = u64::from(clusters * step);
        let bound = lines / REPUBLISH_LINES + (film_ms / REPUBLISH_OBSERVED_MS) as usize + 2;
        assert!(rebuilt <= bound, "{rebuilt} rebuilds, bound {bound}");
        // The starts (a set in the parser, a list in the reference) and a
        // few spans; a record per cluster would be megabytes.
        assert!(held < 256 << 10, "{held} bytes held after the play");
        assert!(
            spent < std::time::Duration::from_secs(2),
            "publishing took {spent:?}"
        );
        let begun = std::time::Instant::now();
        for _ in 0..10_000 {
            assert!(blocks.complete());
        }
        let asked = begun.elapsed();
        assert!(
            asked < std::time::Duration::from_millis(100),
            "10000 completeness checks took {asked:?}"
        );
        eprintln!(
            "{rebuilt} rebuilds (bound {bound}), publishing {spent:?}, {held} bytes held, checks {asked:?}"
        );
    }

    /// Code review r2: the reader asks the runtime whether a committed line
    /// shows (its State lock) only once a limit is reached, and again only
    /// when the playing or observed time moved: never per chunk.
    #[test]
    fn the_limits_ask_the_runtime_only_when_one_is_reached() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let playback = crate::bare_playback();
        let weak = Arc::downgrade(&playback);
        let asked = Arc::new(AtomicUsize::new(0));
        let count = asked.clone();
        *crate::lock(&playback.timing.shown) = Some(Arc::new(move |_: &str| {
            count.fetch_add(1, Ordering::Relaxed);
            true
        }));
        let _commit = crate::Commit::hold(&weak, "t");
        let (tx, _rx) = watch::channel(Partial::new(PartialSource::Streamed));
        let mut feed = Feed {
            tx,
            tracks: Arc::new((Vec::new(), Vec::new())),
            mark: None,
            playing_ms: 0,
            last: None,
            asked: None,
        };
        let blocks = Blocks::new();
        for _ in 0..1_000 {
            assert_eq!(feed.spent(&blocks, &weak), None);
        }
        assert_eq!(asked.load(Ordering::Relaxed), 0, "no limit reached");
        feed.playing_ms = PLAYING_MAX_MS;
        for _ in 0..1_000 {
            assert_eq!(feed.spent(&blocks, &weak), None, "a shown commit");
        }
        assert_eq!(asked.load(Ordering::Relaxed), 1);
        feed.playing_ms += 5_000;
        assert_eq!(feed.spent(&blocks, &weak), None);
        assert_eq!(asked.load(Ordering::Relaxed), 2, "played on");
    }

    /// Code review r4 (G3): the limits read the parser's own observed time
    /// (kept as a running sum), not a walk of the spans last published, which
    /// is also a minute behind it.
    #[test]
    fn the_observed_limit_follows_the_parser_not_the_last_publish() {
        let playback = crate::bare_playback();
        let weak = Arc::downgrade(&playback);
        let (tx, _rx) = watch::channel(Partial::new(PartialSource::Streamed));
        let mut feed = Feed {
            tx,
            tracks: Arc::new((Vec::new(), Vec::new())),
            mark: None,
            playing_ms: 0,
            last: None,
            asked: None,
        };
        let bytes = film_of(1_900, 1_000);
        let mut blocks = Blocks::new();
        blocks.feed(0, &bytes[..bytes.len() - 100]);
        assert!(!blocks.complete());
        assert!(blocks.observed_ms() >= OBSERVED_MAX_MS);
        assert_eq!(feed.spent(&blocks, &weak), Some("streamed limit"));
    }

    /// Review r5 (R5-2): the observed limit reads the parser's own total, up
    /// to a minute ahead of the last publish; the source hands over only
    /// after publishing what it read, so the evidence that crossed the limit
    /// is decided on.
    #[test]
    fn the_hand_over_publishes_what_crossed_the_limit() {
        let playback = crate::bare_playback();
        let weak = Arc::downgrade(&playback);
        let track = SubtitleTrack {
            number: Some(1),
            codec: mq_media::Field::new(SubtitleCodec::Srt, mq_media::Provenance::ContainerHeader),
            ..Default::default()
        };
        let (tx, rx) = watch::channel(Partial::new(PartialSource::Streamed));
        let mut feed = Feed {
            tx,
            tracks: Arc::new((vec![track], Vec::new())),
            mark: None,
            playing_ms: 0,
            last: None,
            asked: None,
        };
        let bytes = film_of(1_900, 1_000);
        let at = clusters_at(&bytes);
        let mut blocks = Blocks::new();
        // Published a few seconds short of the limit.
        blocks.feed(0, &bytes[..at[1_790]]);
        feed.publish(&blocks);
        let published = rx
            .borrow()
            .observed
            .iter()
            .map(|&(a, b)| u64::from(b - a))
            .sum::<u64>();
        // Read on across the limit: too little for another publish.
        blocks.feed(at[1_790] as u64, &bytes[at[1_790]..at[1_805]]);
        assert!(blocks.observed_ms() >= OBSERVED_MAX_MS);
        assert_eq!(feed.spent(&blocks, &weak), Some("streamed limit"));
        feed.give_up(&blocks, &weak, "streamed limit");
        let after = rx
            .borrow()
            .observed
            .iter()
            .map(|&(a, b)| u64::from(b - a))
            .sum::<u64>();
        assert!(published < after, "{published} then {after}");
        assert_eq!(after, blocks.observed_ms(), "everything read is published");
    }

    /// Review r5 (R5-2): past a limit with a commit standing, the runtime is
    /// asked again when the playing minute or the observed minute changes,
    /// not at every cluster the parser adds.
    #[test]
    fn past_a_limit_the_runtime_is_asked_once_a_minute_not_per_cluster() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let playback = crate::bare_playback();
        let weak = Arc::downgrade(&playback);
        let asked = Arc::new(AtomicUsize::new(0));
        let count = asked.clone();
        *crate::lock(&playback.timing.shown) = Some(Arc::new(move |_: &str| {
            count.fetch_add(1, Ordering::Relaxed);
            true
        }));
        let _commit = crate::Commit::hold(&weak, "t");
        let (tx, _rx) = watch::channel(Partial::new(PartialSource::Streamed));
        let mut feed = Feed {
            tx,
            tracks: Arc::new((Vec::new(), Vec::new())),
            mark: None,
            playing_ms: 0,
            last: None,
            asked: None,
        };
        let bytes = film_of(1_900, 1_000);
        let at = clusters_at(&bytes);
        let mut blocks = Blocks::new();
        blocks.feed(0, &bytes[..at[1_790]]);
        // Ten more seconds of film cross the limit, then another 49 s
        // arrive one cluster at a time, inside the same minute.
        for c in 1_790..1_849 {
            blocks.feed(at[c] as u64, &bytes[at[c]..at[c + 1]]);
            assert_eq!(feed.spent(&blocks, &weak), None, "a shown commit");
        }
        assert!(blocks.observed_ms() >= OBSERVED_MAX_MS);
        let asks = asked.load(Ordering::Relaxed);
        assert!(asks <= 2, "{asks} asks for 49 clusters");
    }

    /// Code review r1: the reader lets go of its parser and channel once
    /// the chain picks another reference, and once the served bytes prove
    /// no Matroska file, though none of them was at offset 0.
    #[tokio::test]
    async fn the_reader_closes_once_another_source_rules_or_the_file_is_not_matroska() {
        let wait = std::time::Duration::from_secs(5);
        let playback = crate::bare_playback();
        let tx = sender(&playback);
        tx.send((0, Bytes::from(film(10)))).await.unwrap();
        playback.streamed.say(Say::Dropped);
        tokio::time::timeout(wait, tx.closed())
            .await
            .expect("another source rules");

        let playback = crate::bare_playback();
        let tx = sender(&playback);
        for i in 0..17u64 {
            let _ = tx
                .send((1_000 + (i << 20), Bytes::from(vec![0u8; 1 << 20])))
                .await;
        }
        tokio::time::timeout(wait, tx.closed())
            .await
            .expect("no head in 17 MiB");
    }

    /// The head of a Matroska file whose segment size is unknown (so a
    /// cluster may claim any size), with a track of `kind` (0x11 subtitle,
    /// 1 video).
    fn open_head(kind: u64) -> Vec<u8> {
        let info = el(0x1549_A966, &uint(0x2A_D7B1, 1_000_000));
        let entry = [uint(0xD7, 1), uint(0x83, kind), el(0x86, b"S_TEXT/UTF8")].concat();
        let tracks = el(0x1654_AE6B, &el(0xAE, &entry));
        [
            el(0x1A45_DFA3, &el(0x4282, b"matroska")),
            vec![
                0x18, 0x53, 0x80, 0x67, 0x01, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF,
            ],
            info,
            tracks,
        ]
        .concat()
    }

    /// Code review r3: once Tracks lists no subtitle track,
    /// the reader lets go though no other source has spoken.
    #[tokio::test]
    async fn the_reader_closes_when_the_file_has_no_subtitle_track() {
        let wait = std::time::Duration::from_secs(5);
        let playback = crate::bare_playback();
        let tx = sender(&playback);
        tx.send((0, Bytes::from(open_head(1)))).await.unwrap();
        tokio::time::timeout(wait, tx.closed())
            .await
            .expect("no subtitle track");

        let playback = crate::bare_playback();
        let tx = sender(&playback);
        tx.send((0, Bytes::from(open_head(0x11)))).await.unwrap();
        tokio::time::timeout(std::time::Duration::from_millis(300), tx.closed())
            .await
            .expect_err("a subtitle track keeps it reading");
    }

    /// Code review r3: a cluster that claims a terabyte and
    /// never closes ends the reader once it holds too many blocks.
    #[tokio::test]
    async fn the_reader_closes_when_a_cluster_holds_too_many_blocks() {
        let wait = std::time::Duration::from_secs(5);
        let playback = crate::bare_playback();
        let tx = sender(&playback);
        let mut bytes = open_head(0x11);
        bytes.extend(0x1F43_B675u32.to_be_bytes());
        bytes.push(0x01);
        bytes.extend(&(1u64 << 40).to_be_bytes()[1..]);
        bytes.extend(uint(0xE7, 0));
        for t in 0..60_000u32 {
            bytes.extend(el(0xA3, &[0x81, (t >> 8) as u8, t as u8, 0x80, b'x']));
        }
        let mut pos = 0u64;
        for chunk in bytes.chunks(1 << 16) {
            if tx.send((pos, Bytes::copy_from_slice(chunk))).await.is_err() {
                break;
            }
            pos += chunk.len() as u64;
        }
        tokio::time::timeout(wait, tx.closed())
            .await
            .expect("too many blocks in one cluster");
    }

    /// Code review r3: a full queue is parsed a few chunks per
    /// poll, then the reader yields: the other tasks of its executor run
    /// with most of the queue still waiting.
    #[tokio::test]
    async fn a_full_queue_is_drained_a_few_chunks_per_poll() {
        let playback = crate::bare_playback();
        let tx = sender(&playback);
        for i in 0..QUEUE as u64 {
            tx.try_send((1_000 + i * 1_000, Bytes::from(vec![0u8; 1_000])))
                .unwrap();
        }
        let probe = tx.clone();
        // Spawned after the reader, so it first runs when the reader yields.
        let drained = tokio::spawn(async move { probe.capacity() }).await.unwrap();
        assert!(
            drained <= DRAIN_MAX,
            "{drained} of {QUEUE} chunks parsed in one poll"
        );
    }
}
