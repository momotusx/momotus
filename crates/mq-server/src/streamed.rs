//! Subtitle blocks read from the bytes served to the player, as a growing
//! timing reference for a Matroska file whose index leaves its subtitle
//! tracks out (plans/2026-12-11-subtitle-timing-v2.md decision 10). The tap
//! sits on every body `serve` answers with, from the first byte of the
//! play; it never waits and makes no request of its own.

use crate::{Partial, PartialSource, Playback, Playhead, Reference, count, pick_picture, unfed};
use axum::body::Body;
use axum::response::Response;
use bytes::Bytes;
use futures_util::StreamExt;
use http::{StatusCode, header};
use mq_media::{Blocks, InFile, SubtitleCodec, SubtitleTrack};
use std::sync::atomic::Ordering;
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
    clusters: Option<usize>,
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
            clusters: None,
            playing_ms: 0,
            last: None,
        })
    }

    /// What the blocks hold now, when another cluster was read.
    fn publish(&mut self, blocks: &Blocks) {
        if self.clusters == Some(blocks.clusters()) {
            return;
        }
        self.clusters = Some(blocks.clusters());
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

    /// Why the source gives up, once it does: no line was committed and
    /// a limit of decision 3 is reached.
    fn spent(&self, blocks: &Blocks, playback: &Weak<Playback>) -> Option<&'static str> {
        let committed = playback
            .upgrade()
            .is_some_and(|p| p.timing.committed.load(Ordering::Relaxed));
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
                *r = Reference::Growing(unfed(PartialSource::Audio));
            }
            ours
        });
        if handed {
            count(&Arc::downgrade(&playback), why);
            tracing::info!("subtitle reference: audio ({why})");
        }
    }
}
