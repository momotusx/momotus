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
/// Playing time from the source's start with no cluster read whole yet:
/// `streamed unavailable`. Playing time after which it gives up, and
/// observed time, both without a commit (decision 3).
const UNAVAILABLE_AFTER_MS: u64 = 10 * 60_000;
const PLAYING_MAX_MS: u64 = 45 * 60_000;
const OBSERVED_MAX_MS: u64 = 30 * 60_000;
/// A step between two progress reports counts as played up to this long.
const STEP_MAX_MS: u64 = 15_000;
/// The reference is rebuilt (a walk of every cluster read) once this many
/// more subtitle blocks or clusters were read, or the file became
/// complete; never per chunk, so a long play in small clusters costs a
/// bounded number of walks. A line is decided again every ten lines.
const REPUBLISH_LINES: usize = 10;
const REPUBLISH_CLUSTERS: usize = 64;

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
        match say.borrow_and_update().clone() {
            Say::Armed => {}
            Say::Eligible(tracks) if feed.is_none() => feed = Feed::start(&playback, tracks),
            Say::Eligible(_) => {}
            Say::Dropped => return,
        }
        if let Some(f) = feed.as_mut() {
            f.publish(&blocks);
            if let Some(why) = f.spent(&blocks, &playback) {
                f.hand_over(&playback, why);
                return;
            }
        }
        tokio::select! {
            chunk = rx.recv() => {
                let Some((pos, bytes)) = chunk else { return };
                blocks.feed(pos, &bytes);
                while let Ok((pos, bytes)) = rx.try_recv() {
                    blocks.feed(pos, &bytes);
                }
                if blocks.not_matroska() {
                    if let Some(f) = &feed {
                        f.hand_over(&playback, "streamed unavailable");
                    }
                    return;
                }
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
    /// Subtitle blocks, clusters and completeness at the last rebuild.
    mark: Option<(usize, usize, bool)>,
    playing_ms: u64,
    last: Option<Playhead>,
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
        })
    }

    /// What the blocks hold now, once enough more was read.
    fn publish(&mut self, blocks: &Blocks) {
        let now = (blocks.lines(), blocks.clusters(), blocks.complete());
        let due = match self.mark {
            None => now.1 > 0,
            Some((lines, clusters, complete)) => {
                now.2 != complete
                    || now.0 >= lines + REPUBLISH_LINES
                    || now.1 >= clusters + REPUBLISH_CLUSTERS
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

    /// Why the source gives up, once it does: no shown line holds a
    /// commit and a limit of decision 3 is reached.
    fn spent(&self, blocks: &Blocks, playback: &Weak<Playback>) -> Option<&'static str> {
        let committed = playback.upgrade().is_some_and(|p| p.timing.watching());
        if committed || blocks.complete() {
            return None;
        }
        let observed = self.tx.borrow().observed_ms();
        if blocks.clusters() == 0 && self.playing_ms >= UNAVAILABLE_AFTER_MS {
            Some("streamed unavailable")
        } else if self.playing_ms >= PLAYING_MAX_MS || observed >= OBSERVED_MAX_MS {
            Some("streamed limit")
        } else {
            None
        }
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
        let info = el(0x1549_A966, &uint(0x2A_D7B1, 1_000_000));
        let entry = [uint(0xD7, 1), uint(0x83, 0x11), el(0x86, b"S_TEXT/UTF8")].concat();
        let tracks = el(0x1654_AE6B, &el(0xAE, &entry));
        let mut segment = [info, tracks].concat();
        for c in 0..clusters {
            let mut kids = uint(0xE7, u64::from(c) * 1_000);
            if c % 5 == 0 {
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

    /// A three-hour play in one-second clusters, served in chunks of about
    /// one cluster each, as a slow or seeking player gives them: the reader
    /// rebuilds its reference a bounded number of times, each a bounded
    /// walk, and asking whether the file is complete costs nothing.
    #[test]
    fn a_long_play_in_small_clusters_rebuilds_the_reference_boundedly() {
        let clusters = 3 * 3_600;
        let bytes = film(clusters);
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
        };
        let mut blocks = Blocks::new();
        let (mut rebuilt, mut slowest) = (0usize, std::time::Duration::ZERO);
        for (i, chunk) in bytes.chunks(40).enumerate() {
            blocks.feed((i * 40) as u64, chunk);
            let begun = std::time::Instant::now();
            feed.publish(&blocks);
            slowest = slowest.max(begun.elapsed());
            if rx.has_changed().unwrap() {
                rx.borrow_and_update();
                rebuilt += 1;
            }
        }
        let p = rx.borrow().clone();
        assert!(p.complete);
        assert_eq!(p.starts.len(), clusters as usize / 5);
        let lines = clusters as usize / 5;
        let bound = lines / REPUBLISH_LINES + clusters as usize / REPUBLISH_CLUSTERS + 2;
        assert!(rebuilt <= bound, "{rebuilt} rebuilds, bound {bound}");
        let begun = std::time::Instant::now();
        for _ in 0..10_000 {
            assert!(blocks.complete());
        }
        let asked = begun.elapsed();
        assert!(
            asked < std::time::Duration::from_millis(100),
            "10000 completeness checks took {asked:?}"
        );
        eprintln!("{rebuilt} rebuilds (bound {bound}), slowest {slowest:?}, checks {asked:?}");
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
}
