//! Loopback stream server. Every playback gets one URL,
//! `http://127.0.0.1:<port>/s/<token>/<filename>`, where the token is 32
//! random bytes. Players never learn where bytes come from: an upstream
//! HTTP(S) URL served through a read-ahead block cache (`ahead`), or
//! (feature `torrent`, full builds only) a file of the embedded torrent
//! engine served from verified pieces.
//!
//! Its subtitles get `http://127.0.0.1:<port>/sub/<token>/<id>/<lang>.vtt`
//! under the same token: the addon's file fetched on request and served as
//! UTF-8 WebVTT. A token exists only while its `Lease` does.
//!
//! An HLS or DASH stream is found at open and served as a manifest
//! rewritten on every request (`manifest`): each child it names is
//! `http://127.0.0.1:<port>/c/<token>/<id>/<name>`, served by the role that
//! named it, and each DASH base or template directory
//! `http://127.0.0.1:<port>/t/<token>/<id>/<tail>`, so a player never
//! fetches from an origin.

// mq-rt: native-only
#[cfg(not(target_arch = "wasm32"))]
mod ahead;
// mq-rt: native-only
#[cfg(not(target_arch = "wasm32"))]
mod file;
// mq-rt: native-only
#[cfg(not(target_arch = "wasm32"))]
mod store;
#[cfg(not(target_arch = "wasm32"))]
mod streamed;
// webOS uses only its detection: the player fetches a playlist itself.
mod align;
mod anchor;
pub mod audio;
#[cfg_attr(target_arch = "wasm32", allow(dead_code, unused_imports))]
mod manifest;
#[cfg(all(target_arch = "wasm32", feature = "selftest"))]
mod selftest;
pub mod speech;
mod subtitles;
#[cfg(all(test, feature = "torrent"))]
#[allow(dead_code)]
#[path = "../../mq-engine/tests/support/mod.rs"]
mod torrent_support;
#[cfg(target_arch = "wasm32")]
mod wasm;

pub use align::{
    Verdict, contradicts, decide, decide_partial, known_ratio, line_spans, line_starts,
};
pub use anchor::{Anchor, hash_majority, pick_picture};
pub use subtitles::to_vtt;

#[cfg(not(target_arch = "wasm32"))]
pub use store::DiskStore;

#[cfg(not(target_arch = "wasm32"))]
use axum::Router;
#[cfg(not(target_arch = "wasm32"))]
use axum::body::Body;
#[cfg(not(target_arch = "wasm32"))]
use axum::extract::{Path, State};
#[cfg(not(target_arch = "wasm32"))]
use axum::middleware::Next;
#[cfg(not(target_arch = "wasm32"))]
use axum::response::{IntoResponse, Response};
#[cfg(not(target_arch = "wasm32"))]
use axum::routing::get;
use bytes::Bytes;
#[cfg(not(target_arch = "wasm32"))]
use bytes::BytesMut;
#[cfg(not(target_arch = "wasm32"))]
use futures_util::{FutureExt, Stream, StreamExt, stream};
use http::{HeaderMap, StatusCode, header};
#[cfg(not(target_arch = "wasm32"))]
use http::{HeaderValue, Method, Request};
#[cfg(not(target_arch = "wasm32"))]
use manifest::{Children, Role};
use manifest::{Declared, Sniffed};
use mq_http::{HopRule, HttpClient, HttpError, Priority, RequestOptions, Url};
use mq_media::CancellationToken;
use mq_rt::StdInstant as Instant;
use std::collections::HashMap;
#[cfg(not(target_arch = "wasm32"))]
use std::future::Future;
use std::net::{IpAddr, SocketAddr};
#[cfg(not(target_arch = "wasm32"))]
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, Weak};
#[cfg(not(target_arch = "wasm32"))]
use std::task::{Context, Poll};
use std::time::Duration;
#[cfg(not(target_arch = "wasm32"))]
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};

/// Where the bytes of one playback come from.
#[derive(Debug, Clone)]
pub enum Upstream {
    Http {
        url: String,
        /// Request headers from the stream's `proxyHeaders`.
        headers: Vec<(String, String)>,
        /// The transport URL of the install that listed the stream: its own
        /// host is the only private address the playback may reach. `None`
        /// (a debrid link) reaches public addresses only.
        addon_url: Option<Url>,
    },
    /// A file of a torrent, read as the claim's profile: the claim lives as
    /// long as the playback.
    #[cfg(feature = "torrent")]
    Torrent {
        claim: mq_engine::Claim,
        file: usize,
    },
    /// A file on this device: an offline download (plans/offline-downloads.md
    /// 4.12). `len` is the whole video's; `held`, for one still being
    /// written, is how much of it is on disk now and ends when its download
    /// stops.
    File {
        path: std::path::PathBuf,
        len: u64,
        held: Option<tokio::sync::watch::Receiver<u64>>,
    },
}

/// A subtitle file, served converted.
#[derive(Clone)]
struct Subtitle {
    lang: String,
    origin: Origin,
    /// Its automatic timing was started: once per track and playback, by
    /// the first answer with cues.
    timed: Arc<AtomicBool>,
}

#[derive(Clone)]
enum Origin {
    /// An addon's file. `addon_url` is the install whose answer named it:
    /// its scope, no headers.
    Url { url: String, addon_url: Option<Url> },
    /// A file the core fetches itself, compared by `key`.
    Fetch { key: String, fetch: Fetch },
}

/// How the core fetches a file of a built-in source: its bytes, or `None`
/// when there are none, which the source has already reported.
pub type Fetch =
    Arc<dyn Fn() -> futures_util::future::BoxFuture<'static, Option<Vec<u8>>> + Send + Sync>;

impl PartialEq for Subtitle {
    fn eq(&self, other: &Self) -> bool {
        self.lang == other.lang
            && match (&self.origin, &other.origin) {
                (
                    Origin::Url { url, addon_url },
                    Origin::Url {
                        url: u,
                        addon_url: a,
                    },
                ) => (url, addon_url) == (u, a),
                (Origin::Fetch { key, .. }, Origin::Fetch { key: k, .. }) => key == k,
                _ => false,
            }
    }
}

/// The addresses an install's own host adds to its playbacks' scope
/// (`mq_http::local_addrs`); none without an install, nor for a built-in
/// source (`mq-builtin:`), which has no host.
fn scope(addon_url: Option<&Url>) -> Vec<IpAddr> {
    addon_url
        .and_then(Url::host_str)
        .map(mq_http::local_addrs)
        .unwrap_or_default()
}

/// The built-in Internet Archive source's link: its streams carry it as
/// their `addon_url` (plans/plugins-and-marketplace.md 5.3).
pub const ARCHIVE: &str = "mq-builtin:archive";

/// Where the Internet Archive source's requests may go: archive.org and its
/// download nodes, over https.
pub fn archive_hops() -> HopRule {
    HopRule::under("archive.org")
}

/// The handle one playback's requests go out on, its body, ahead-reads, HLS
/// children and subtitles alike: scoped to the listing install's host, and
/// for the Archive source held to `archive_hops` on every hop. Plugin
/// (`mq-plugin:`) and addon links get no hop rule, and may redirect to plain
/// http.
pub fn upstream_http(http: &HttpClient, addon_url: Option<&Url>) -> HttpClient {
    let scoped = http.scoped(&scope(addon_url));
    match addon_url {
        // The Archive is the one built-in source: any `mq-builtin:` link
        // keeps to archive.org rather than going anywhere.
        Some(link) if link.scheme() == "mq-builtin" => scoped.with_hops(archive_hops()),
        _ => scoped.to_plain_http(),
    }
}

/// Where one playback's bytes come from.
enum Content {
    #[cfg(not(target_arch = "wasm32"))]
    Http(Arc<ahead::Source>),
    /// webOS: the player reads the source itself; the core only probes it.
    #[cfg(target_arch = "wasm32")]
    Http(Arc<wasm::RangeSource>),
    /// An HLS playlist or a DASH manifest, fetched fresh and rewritten for
    /// every request.
    #[cfg(not(target_arch = "wasm32"))]
    Hls(Arc<Hls>),
    #[cfg(feature = "torrent")]
    Torrent {
        claim: mq_engine::Claim,
        file: usize,
    },
    #[cfg(not(target_arch = "wasm32"))]
    File(Arc<file::LocalFile>),
}

/// One playback: its body and its subtitles, under one token.
struct Playback {
    body: Content,
    /// Cancelled at release: bodies being served and fetches in flight end.
    released: CancellationToken,
    /// By the id in `/sub/{token}/{id}/...`; deduplicated within the playback.
    subtitles: Mutex<Vec<Subtitle>>,
    /// Told when a subtitle could not be served (`SubtitleSlot::on_trouble`).
    trouble: Mutex<Option<Reporter>>,
    timing: AutoTiming,
    /// The served bytes' subtitle blocks, a reference once the chain says
    /// so (`SubtitleSlot::set_streamed`).
    #[cfg(not(target_arch = "wasm32"))]
    streamed: streamed::Streamed,
    /// File offsets of `hev1` and `dvhe` types and the types they are
    /// served as, found by the first body of a file (`relabels`).
    relabel: tokio::sync::OnceCell<Scan>,
    /// The source's last failure behind an answer to the player, and when
    /// (`Lease::source_failure`).
    fault: Mutex<Option<(Instant, SourceFault)>>,
    /// The player's reads of a torrent body that waited for pieces
    /// (`Lease::starved`).
    waits: Arc<Mutex<Waits>>,
}

/// The player's torrent reads pending now (an id and when each began), and
/// when the last one that waited `SLOW` or longer ended
/// (plans/pace-at-ready.md v2).
#[derive(Default)]
struct Waits {
    #[cfg_attr(not(feature = "torrent"), allow(dead_code))]
    next: u64,
    pending: Vec<(u64, Instant)>,
    /// The reads that ended within `STARVED_FRESH`: when each ended, and
    /// how long it waited.
    ended: std::collections::VecDeque<(Instant, Duration)>,
}

/// The player's reads waiting this long in all within `STARVED_FRESH`
/// waited on the swarm, not the player.
const SLOW: Duration = Duration::from_secs(5);
/// How long a slow read explains the player's failure: narrower than
/// `FAULT_FRESH`, so an older wait never hides a real decode failure.
const STARVED_FRESH: Duration = Duration::from_secs(10);

/// `Lease::source_failure`: the source's own fault within `FAULT_FRESH`
/// first, else a starved torrent read as `timeout`.
fn fault_of(
    fault: Option<(Instant, SourceFault)>,
    starved: bool,
) -> Option<(&'static str, Option<u16>)> {
    if let Some((at, SourceFault(status))) = fault
        && at.elapsed() < FAULT_FRESH
    {
        return Some(match status {
            Some(status) => ("http", Some(status)),
            None => ("network", None),
        });
    }
    starved.then_some(("timeout", None))
}

impl Waits {
    /// The player's reads waited `SLOW` or longer in all within the last
    /// `STARVED_FRESH`: those that ended in it and those pending now. A
    /// swarm that trickles makes many short waits, never one long one
    /// (the owner's South Park play, 2026-11-15: six waits in 31 s).
    fn starved(&self) -> bool {
        let ended: Duration = self
            .ended
            .iter()
            .filter(|(at, _)| at.elapsed() < STARVED_FRESH)
            .map(|&(_, waited)| waited)
            .sum();
        let pending: Duration = self.pending.iter().map(|&(_, began)| began.elapsed()).sum();
        ended + pending >= SLOW
    }
}

/// One player read in `waits` while it lasts. Dropped when the read ends
/// or when the player drops the request mid-wait, which is how a player
/// that gives a source up leaves it: either way a long wait is stamped.
#[cfg(feature = "torrent")]
struct WaitMark {
    waits: Arc<Mutex<Waits>>,
    id: u64,
    began: Instant,
}

#[cfg(feature = "torrent")]
impl WaitMark {
    fn new(waits: &Arc<Mutex<Waits>>) -> Self {
        let began = Instant::now();
        let mut w = lock(waits);
        w.next += 1;
        let id = w.next;
        w.pending.push((id, began));
        Self {
            waits: waits.clone(),
            id,
            began,
        }
    }
}

#[cfg(feature = "torrent")]
impl Drop for WaitMark {
    fn drop(&mut self) {
        let mut w = lock(&self.waits);
        w.pending.retain(|&(id, _)| id != self.id);
        let now = Instant::now();
        while w
            .ended
            .front()
            .is_some_and(|(at, _)| now.duration_since(*at) >= STARVED_FRESH)
        {
            w.ended.pop_front();
        }
        w.ended.push_back((now, self.began.elapsed()));
    }
}

/// What the source did when an answer to the player failed: its error
/// status, or `None` when it sent no answer. Kept on the response by the
/// fetch that saw it, and by the playback from there (`Playback::note`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct SourceFault(Option<u16>);

/// How long a source's failure explains the player's: a player gives a
/// source up within seconds of the read that failed it.
const FAULT_FRESH: Duration = Duration::from_secs(30);

/// The source's error status in a failed fetch; `None` for no answer.
#[cfg(not(target_arch = "wasm32"))]
fn error_status(e: &HttpError) -> Option<u16> {
    match e {
        HttpError::Status { status, .. } => Some(*status),
        _ => None,
    }
}

/// `answer` for the player, with the source's failure behind it kept.
#[cfg(not(target_arch = "wasm32"))]
fn faulted(answer: impl IntoResponse, fault: Option<u16>) -> Response {
    let mut response = answer.into_response();
    response.extensions_mut().insert(SourceFault(fault));
    response
}

/// A source's failure in `failOver`'s terms: its kind (`http`, `timeout`,
/// `network`) and, for `http`, the status.
pub type Fault = (&'static str, Option<u16>);

/// Why a subtitle was answered with an empty WebVTT instead of its cues.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SubtitleTrouble {
    /// The file did not come this time: a timeout, the network, a 5xx, 408
    /// or 429.
    Unreachable,
    /// Asking again gives the same: gone (4xx), refused, too large, or no
    /// format `to_vtt` reads.
    Unreadable,
}

type Reporter = Arc<dyn Fn(&str, SubtitleTrouble) + Send + Sync>;

/// A subtitle's automatic timing: its times map onto the playing file's at
/// `t * ratio + offset_ms` (plans/2026-12-08-subtitle-auto-timing.md 5).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Timing {
    pub ratio: f64,
    pub offset_ms: i32,
}

/// Hears a subtitle's automatic timing: its URL, then the timing, or
/// `None` when a timing given before is withdrawn.
type TimingReporter = Arc<dyn Fn(&str, Option<Timing>) + Send + Sync>;
type Counter = Arc<dyn Fn(&str) + Send + Sync>;
type Display = Arc<dyn Fn(&str, Option<Timing>) -> Timing + Send + Sync>;
type Shown = Arc<dyn Fn(&str) -> bool + Send + Sync>;

/// Where a reference that grows as the film plays comes from
/// (plans/2026-12-11-subtitle-timing-v2.md decision 2).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PartialSource {
    /// Subtitle blocks read from the bytes served to the player.
    Streamed,
    /// Speech in the audio the player decodes.
    Audio,
}

/// A reference known over part of the film so far.
#[derive(Debug, Clone)]
pub struct Partial {
    /// When its lines start, in ms (speech onsets for audio).
    pub starts: Arc<Vec<u32>>,
    /// The spans of the film (ms) it has seen whole. Audio sends one span
    /// as long as its observed total: the scorer reads the timeline itself.
    pub observed: Arc<Vec<(u32, u32)>>,
    /// Every moment of the film is observed: the whole-file `decide` rules.
    pub complete: bool,
    pub source: PartialSource,
    /// Its lines are a picture codec whose gate has not passed (decision
    /// 6): decided for the log only.
    pub shadow: bool,
}

impl Partial {
    pub fn new(source: PartialSource) -> Self {
        Self {
            starts: Arc::default(),
            observed: Arc::default(),
            complete: false,
            source,
            shadow: false,
        }
    }

    /// What it decides is applied: its source's gate passed, and its lines
    /// are not in shadow.
    fn applies(&self) -> bool {
        !self.shadow
            && match self.source {
                PartialSource::Streamed => STREAMED_LIVE,
                PartialSource::Audio => AUDIO_LIVE,
            }
    }

    /// The source without its counts: the device tally's key.
    fn kind(&self) -> String {
        let source = match self.source {
            PartialSource::Streamed => "streamed",
            PartialSource::Audio => "audio",
        };
        let shadow = if self.applies() { "" } else { " shadow" };
        format!("{source}{shadow}")
    }

    fn observed_ms(&self) -> u64 {
        self.observed
            .iter()
            .map(|&(a, b)| u64::from(b.saturating_sub(a)))
            .sum()
    }

    /// The reason the verdict line names: `streamed (n lines, m min)`, or
    /// `audio (downmix, m min)` (the one channel the apps send).
    fn reason(&self) -> String {
        let minutes = self.observed_ms() / 60_000;
        let shadow = if self.applies() { "" } else { ", shadow" };
        match self.source {
            PartialSource::Streamed => {
                format!(
                    "streamed ({} lines, {minutes} min){shadow}",
                    self.starts.len()
                )
            }
            PartialSource::Audio => format!("audio (downmix, {minutes} min){shadow}"),
        }
    }
}

/// Streamed blocks apply what they decide: their held-out check passed with
/// the frozen values (`align::tests::the_held_out_partial_check_passes`,
/// decision 9). Audio logs its verdicts and applies nothing until its own
/// gate (phase 5a) passes. A source in shadow logs `, shadow` after its
/// reason.
const STREAMED_LIVE: bool = true;
const AUDIO_LIVE: bool = false;

/// What the playing file's subtitles are timed against.
#[derive(Clone)]
enum Reference {
    /// The runtime is still looking.
    Pending,
    /// There is none for this playback.
    Absent,
    /// What the reference's lines are (`Anchor`).
    Ready(Arc<Anchor>),
    /// A reference that grows as the film plays; the slot's watch moves on
    /// to the next source when this one is done (decision 2).
    Growing(tokio::sync::watch::Receiver<Partial>),
}

/// Where the player was at its last progress report, and how fast its
/// position moves (decision 5).
#[derive(Debug, Clone, Copy)]
struct Playhead {
    pos_ms: u64,
    /// The runtime saw the play advancing (not paused, seeking or stalled).
    playing: bool,
    at: mq_rt::Instant,
    /// Film ms per wall ms, while it is known: never across a seek.
    rate: Option<f64>,
    /// The last playing step's own rate, while no rate is known: a rate
    /// is taken again once a step agrees with it.
    stepped: Option<f64>,
}

/// A playhead older than this says nothing about where the player is.
const PLAYHEAD_FRESH: Duration = Duration::from_secs(15);

impl Playhead {
    /// Where the player is now, while it plays and the report is fresh.
    fn estimate(&self) -> Option<i64> {
        self.estimate_at(mq_rt::Instant::now())
    }

    fn estimate_at(&self, now: mq_rt::Instant) -> Option<i64> {
        let age = now.saturating_duration_since(self.at);
        let rate = self
            .rate
            .filter(|_| self.playing && age <= PLAYHEAD_FRESH)?;
        Some(self.pos_ms as i64 + (age.as_millis() as f64 * rate) as i64)
    }

    fn next(before: Option<Playhead>, pos_ms: u64, playing: bool, rate: Option<f64>) -> Playhead {
        Self::next_at(before, pos_ms, playing, rate, mq_rt::Instant::now())
    }

    /// The report at `pos_ms` made `at`, with the rate the player said it
    /// plays at, if it did: that is the rate. Without one, after a report
    /// that did not play, the rate is a player's usual 1 (the runtime
    /// reports a long or backward seek as not playing). Between two playing
    /// reports the step must match the wall time at the rate known so far;
    /// one that does not is a short seek (a 10 s skip), and the rate stays
    /// unknown, with no estimate, until the next steady step gives it again
    /// (a speed change costs one report).
    fn next_at(
        before: Option<Playhead>,
        pos_ms: u64,
        playing: bool,
        said: Option<f64>,
        at: mq_rt::Instant,
    ) -> Playhead {
        let said = said.filter(|r| PLAYHEAD_RATES.contains(r));
        let rate = match before {
            _ if playing && said.is_some() => said,
            Some(b) if b.playing && playing => {
                let wall = at.saturating_duration_since(b.at).as_millis() as f64;
                let step = pos_ms as f64 - b.pos_ms as f64;
                let measured = (wall >= 500.0)
                    .then(|| step / wall)
                    .filter(|r| PLAYHEAD_RATES.contains(r));
                let fits = |r: f64| (step - wall * r).abs() <= SEEK_SLACK_MS + wall * r / 10.0;
                match b.rate {
                    Some(r) if fits(r) => measured.or(Some(r)),
                    Some(_) => None,
                    // After a skip, a step at a player's usual 1, or two
                    // steps in a row at one rate: never a skip after a skip.
                    None if fits(1.0) => measured,
                    None => {
                        measured.filter(|&m| b.stepped.is_some_and(|s| (m - s).abs() <= s / 10.0))
                    }
                }
            }
            _ => playing.then_some(1.0),
        };
        let stepped = match before {
            Some(b) if rate.is_none() && b.playing && playing => {
                let wall = at.saturating_duration_since(b.at).as_millis() as f64;
                (wall >= 500.0).then(|| (pos_ms as f64 - b.pos_ms as f64) / wall)
            }
            _ => None,
        };
        Playhead {
            pos_ms,
            playing,
            at,
            rate,
            stepped,
        }
    }
}

/// The rates players play at.
const PLAYHEAD_RATES: std::ops::RangeInclusive<f64> = 0.5..=4.0;

/// How far a playing step may miss the wall time at the known rate, past
/// a tenth of it, before it counts as a seek: report jitter, not a skip.
const SEEK_SLACK_MS: f64 = 1_000.0;

/// The automatic timing of one playback's subtitles.
struct AutoTiming {
    reference: tokio::sync::watch::Sender<Reference>,
    report: Mutex<Option<TimingReporter>>,
    count: Mutex<Option<Counter>>,
    stage: Mutex<Option<Counter>>,
    display: Mutex<Option<Display>>,
    /// A subtitle was served converted: the runtime looks for a reference
    /// only then, so plays without subtitles do no such work.
    served: tokio::sync::watch::Sender<bool>,
    playhead: tokio::sync::watch::Sender<Option<Playhead>>,
    /// Whether the player shows a subtitle (its URL) on one of its lines
    /// (`SubtitleSlot::on_shown`); without it every line is shown.
    shown: Mutex<Option<Shown>>,
    /// The lines (URLs) with an applied commit still followed, one entry
    /// each (`Commit`).
    commits: Mutex<Vec<String>>,
    /// The audio the player decodes, the chain's last source (decision 11).
    audio: AudioFeed,
}

/// The speech the app hears in the audio it plays, fed by `speech` ops
/// (`SubtitleSlot::speech`), and the growing reference it makes.
struct AudioFeed {
    timeline: Mutex<speech::SpeechTimeline>,
    /// Its observed total, sent again as it moves [`AUDIO_PUBLISH_MS`]:
    /// the scorer reads the timeline itself when it decides.
    tx: tokio::sync::watch::Sender<Partial>,
    /// The observed ms at the last send, of the current track.
    sent_ms: AtomicU64,
    /// Bumped on each new audio track: the timeline started over.
    track: AtomicU64,
    /// Bumped on each new `gen`: a scorer run in flight starts over.
    gens: AtomicU64,
    /// The app said it cannot tap the current track: the source stops
    /// until another track taps.
    stopped: AtomicBool,
    /// The video's frame rate, for the 25-family ratio the scorer tries.
    fps: Mutex<Option<f64>>,
    /// Told when a line starts or stops listening (`SubtitleSlot::on_listen`).
    listen: Mutex<Option<Listener>>,
}

type Listener = Arc<dyn Fn(&str, bool) + Send + Sync>;

/// The observed audio between two sends of the audio reference.
const AUDIO_PUBLISH_MS: u64 = 10_000;

impl Default for AudioFeed {
    fn default() -> Self {
        Self {
            timeline: Mutex::default(),
            tx: tokio::sync::watch::Sender::new(Partial::new(PartialSource::Audio)),
            sent_ms: AtomicU64::new(0),
            track: AtomicU64::new(0),
            gens: AtomicU64::new(0),
            stopped: AtomicBool::new(false),
            fps: Mutex::default(),
            listen: Mutex::default(),
        }
    }
}

impl AudioFeed {
    /// One `speech` op on the timeline, `unavailable` included: an older
    /// `gen`'s is dropped, and `unavailable` stops only its own track (a
    /// later track that taps starts the source again). The reference is
    /// sent again on a new track, when the observed time moved
    /// [`AUDIO_PUBLISH_MS`] either way from the last send, and on a stop.
    fn apply(&self, op: &speech::Op) {
        let mut timeline = lock(&self.timeline);
        let heard_before = timeline.observed_ms();
        let change = timeline.apply(op);
        match change {
            speech::Change::Stale => return,
            speech::Change::Gen => {
                self.gens.fetch_add(1, Ordering::Relaxed);
            }
            speech::Change::Track => {
                self.track.fetch_add(1, Ordering::Relaxed);
                self.stopped.store(false, Ordering::Relaxed);
            }
            speech::Change::None => {}
        }
        let stop = matches!(op, speech::Op::Unavailable { .. });
        if let speech::Op::Unavailable { why, .. } = op {
            tracing::info!("subtitle reference: audio unavailable ({why})");
            self.stopped.store(true, Ordering::Relaxed);
        }
        let observed = timeline.observed_ms();
        // Audio heard on a track that said it cannot tap overrides that: the
        // tap works after all, and the source starts again.
        let resumed = matches!(op, speech::Op::Chunk { .. })
            && observed > heard_before
            && self.stopped.swap(false, Ordering::Relaxed);
        drop(timeline);
        let sent = self.sent_ms.load(Ordering::Relaxed);
        if change != speech::Change::Track
            && !stop
            && !resumed
            && observed.abs_diff(sent) < AUDIO_PUBLISH_MS
        {
            return;
        }
        self.sent_ms.store(observed, Ordering::Relaxed);
        let total = u32::try_from(observed).unwrap_or(u32::MAX);
        self.tx
            .send_modify(|p| p.observed = Arc::new(vec![(0, total)]));
    }
}

/// A line the audio source follows (decision 13): the app sends speech
/// while any line holds one.
struct Listen {
    playback: Weak<Playback>,
    track: String,
}

impl Listen {
    fn hold(playback: &Weak<Playback>, track: &str) -> Listen {
        tell_listen(playback, track, true);
        Listen {
            playback: playback.clone(),
            track: track.to_owned(),
        }
    }
}

impl Drop for Listen {
    fn drop(&mut self) {
        tell_listen(&self.playback, &self.track, false);
    }
}

fn tell_listen(playback: &Weak<Playback>, track: &str, on: bool) {
    let listen = playback
        .upgrade()
        .and_then(|p| lock(&p.timing.audio.listen).clone());
    if let Some(listen) = listen {
        listen(track, on);
    }
}

impl AutoTiming {
    /// A growing source keeps observing past its limits: a line it gave an
    /// applied commit is still followed and still shown.
    #[cfg(not(target_arch = "wasm32"))]
    fn watching(&self) -> bool {
        let shown = lock(&self.shown).clone();
        let commits = lock(&self.commits).clone();
        commits
            .iter()
            .any(|track| shown.as_ref().is_none_or(|shown| shown(track)))
    }
}

/// A line's applied commit while the line is followed (`AutoTiming::commits`):
/// let go when the following ends, a withdraw included.
struct Commit {
    playback: Weak<Playback>,
    track: String,
}

impl Commit {
    fn hold(playback: &Weak<Playback>, track: &str) -> Commit {
        if let Some(p) = playback.upgrade() {
            lock(&p.timing.commits).push(track.to_owned());
        }
        Commit {
            playback: playback.clone(),
            track: track.to_owned(),
        }
    }
}

impl Drop for Commit {
    fn drop(&mut self) {
        if let Some(p) = self.playback.upgrade() {
            let mut commits = lock(&p.timing.commits);
            if let Some(i) = commits.iter().position(|t| *t == self.track) {
                commits.swap_remove(i);
            }
        }
    }
}

impl Default for AutoTiming {
    fn default() -> Self {
        Self {
            reference: tokio::sync::watch::Sender::new(Reference::Pending),
            report: Mutex::default(),
            count: Mutex::default(),
            stage: Mutex::default(),
            display: Mutex::default(),
            served: tokio::sync::watch::Sender::new(false),
            playhead: tokio::sync::watch::Sender::new(None),
            commits: Mutex::default(),
            shown: Mutex::default(),
            audio: AudioFeed::default(),
        }
    }
}

impl Playback {
    fn release(&self) {
        self.released.cancel();
        #[cfg(not(target_arch = "wasm32"))]
        if let Content::Http(source) = &self.body {
            source.shutdown();
        }
    }

    /// Keeps the source's failure behind `response`, if one is.
    #[cfg(not(target_arch = "wasm32"))]
    fn note(&self, response: Response) -> Response {
        if let Some(fault) = response.extensions().get::<SourceFault>() {
            *lock(&self.fault) = Some((Instant::now(), *fault));
        }
        response
    }
}

/// A manifest playback (HLS or DASH, `kind`): the stream URL's manifest
/// and the children its rewrites named, all fetched through the playback's
/// scoped handle.
#[cfg(not(target_arch = "wasm32"))]
struct Hls {
    url: Url,
    /// What the source is.
    kind: Format,
    /// What the player gets: DASH as HLS for a player without DASH.
    serve: Format,
    http: HttpClient,
    /// The stream's `proxyHeaders`: in full only to the stream URL's origin.
    headers: Vec<(String, String)>,
    /// `http://127.0.0.1:{port}/`, `{core}c/{token}/` where children go and
    /// `{core}t/{token}/` where DASH directories go.
    core: String,
    prefix: String,
    templates: String,
    /// `{core}h/{token}/`, where DASH served as HLS has its media playlists.
    renditions: String,
    /// DASH served as HLS: the media playlists of the last master, by index.
    media: Mutex<Vec<String>>,
    /// Held by a rewrite for its whole run on a blocking thread; a child's
    /// lookup waits for it without holding a runtime worker, and no longer
    /// than a playlist request may take.
    table: Arc<tokio::sync::Mutex<manifest::Table>>,
    /// Tests only: runs as a rewrite starts on its blocking thread, holding
    /// the table, so a test can hold it there.
    #[cfg(test)]
    hook: Option<Arc<dyn Fn() + Send + Sync>>,
}

#[cfg(not(target_arch = "wasm32"))]
impl Hls {
    fn options(&self) -> RequestOptions {
        RequestOptions {
            priority: Priority::Playback,
            headers: self.headers.clone(),
            owner: Some(self.url.clone()),
            ..Default::default()
        }
    }
}

/// How a playback's main URL is served, when it is not a file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    /// An HLS playlist: the main URL ends in `.m3u8`.
    Hls,
    /// A DASH manifest: the main URL ends in `.mpd`.
    Dash,
}

impl Format {
    /// The served main URL's extension, and the container the apps are
    /// told: `m3u8` or `mpd`.
    pub fn extension(self) -> &'static str {
        match self {
            Self::Hls => "m3u8",
            Self::Dash => "mpd",
        }
    }
}

/// Why an open failed, in a closed set a report can carry: never a URL, a
/// host or a body, only a status number or a kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OpenWhy {
    /// The origin answered with this error status.
    Status(u16),
    /// Nothing answered, and why: a word of `HttpError::reach`.
    Unreachable(&'static str),
    Silent,
    Private,
    /// A manifest that cannot be read.
    Playlist,
    /// A manifest in a format this device cannot play.
    Format,
    /// A manifest behind DRM or another copy protection.
    Protected,
    /// A web page where the video should be (an error page answering 200).
    Page,
}

/// A failed open: the words the attempt list shows, and why.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenError {
    pub words: String,
    pub why: OpenWhy,
}

impl OpenError {
    /// Nothing answered, for the reason `reach` names (`HttpError::reach`):
    /// one that waited in vain is the source that stayed silent.
    fn unreachable(reach: &'static str) -> Self {
        match reach {
            "silent" => Self::silent(),
            reach => Self::of(UNREACHABLE, OpenWhy::Unreachable(reach)),
        }
    }

    fn silent() -> Self {
        Self::of(SILENT, OpenWhy::Silent)
    }

    fn private() -> Self {
        Self::of(PRIVATE, OpenWhy::Private)
    }

    fn playlist() -> Self {
        Self::of(UNREADABLE_PLAYLIST, OpenWhy::Playlist)
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn page() -> Self {
        Self::of(PAGE, OpenWhy::Page)
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn format() -> Self {
        Self::of(FORMAT_NOT_HERE, OpenWhy::Format)
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn protected() -> Self {
        Self::of(COPY_PROTECTED, OpenWhy::Protected)
    }

    fn status(status: StatusCode) -> Self {
        Self::of(refused(status), OpenWhy::Status(status.as_u16()))
    }

    fn of(words: impl Into<String>, why: OpenWhy) -> Self {
        Self {
            words: words.into(),
            why,
        }
    }
}

/// The attempt list's words for a manifest that cannot be played.
const UNREADABLE_PLAYLIST: &str = "The stream's playlist could not be read";
/// A manifest this player cannot play (HLS without `m3u8` in its caps, DASH
/// without `m3u8` or `mpd`, a DASH shape the HLS conversion does not take),
/// and a DRM protected one: the version's own, never the source's reach.
pub use manifest::{COPY_PROTECTED, FORMAT_NOT_HERE};
/// A playlist's fetch, unless a blocking reload may wait longer.
#[cfg(not(target_arch = "wasm32"))]
const MANIFEST_DEADLINE: Duration = Duration::from_secs(10);

/// What the routes and every lease share.
struct Shared {
    http: HttpClient,
    playbacks: Mutex<HashMap<String, Arc<Playback>>>,
    /// Moves only when `revive` cannot get the old port back.
    addr: Mutex<SocketAddr>,
    logos: std::sync::OnceLock<&'static [Logo]>,
    /// One per server: as on every other route, a page cannot probe for
    /// the server without it.
    logo_token: String,
    /// The device's block store (`StreamServer::set_store`).
    #[cfg(not(target_arch = "wasm32"))]
    store: Mutex<Option<Arc<DiskStore>>>,
}

impl Shared {
    fn addr(&self) -> SocketAddr {
        *lock(&self.addr)
    }
}

/// A bundled image the apps show, such as a default addon's logo.
pub struct Logo {
    pub key: &'static str,
    pub mime: &'static str,
    pub bytes: &'static [u8],
}

pub struct StreamServer {
    shared: Arc<Shared>,
    /// Stops accepting and closes every connection, keep-alive ones too.
    #[cfg(not(target_arch = "wasm32"))]
    shutdown: CancellationToken,
    #[cfg(not(target_arch = "wasm32"))]
    app: Router,
    /// The accept loop on the current listener; none once it was closed
    /// and could not be bound again.
    #[cfg(not(target_arch = "wasm32"))]
    accepting: tokio::sync::Mutex<Option<mq_rt::JoinHandle<()>>>,
}

#[cfg(target_arch = "wasm32")]
pub use wasm::{Answer, set_origin};

impl StreamServer {
    /// Binds an ephemeral port on 127.0.0.1 only.
    #[cfg(not(target_arch = "wasm32"))]
    pub async fn start(http: HttpClient) -> std::io::Result<Self> {
        let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0)).await?;
        let shared = Arc::new(Shared {
            http,
            playbacks: Mutex::default(),
            addr: Mutex::new(listener.local_addr()?),
            logos: std::sync::OnceLock::new(),
            logo_token: new_token(),
            store: Mutex::default(),
        });
        let app = Router::new()
            .route("/s/{token}/{name}", get(serve).head(serve))
            .route("/c/{token}/{id}/{name}", get(serve_child).head(serve_child))
            .route(
                "/t/{token}/{id}/{*tail}",
                get(serve_template).head(serve_template),
            )
            .route("/h/{token}/{n}/{name}", get(serve_rendition))
            .route("/sub/{token}/{id}/{name}", get(serve_subtitle))
            .route("/logo/{token}/{key}", get(serve_logo))
            // On every path, the fallback's and wrong methods' included.
            .layer(axum::middleware::from_fn_with_state(
                shared.clone(),
                only_loopback,
            ))
            .with_state(shared.clone());
        let shutdown = CancellationToken::new();
        let accepting = accept(app.clone(), listener, shutdown.clone());
        Ok(Self {
            shared,
            shutdown,
            app,
            accepting: tokio::sync::Mutex::new(Some(accepting)),
        })
    }

    /// Binds again when the system took the listener: iOS and tvOS reclaim
    /// the listening sockets of a suspended app (Apple TN2277;
    /// plans/architecture.md 4.3). The same port first, so the URLs handed
    /// out keep working; another one when it is taken. True when the
    /// address moved: a player must open its URL again.
    #[cfg(not(target_arch = "wasm32"))]
    pub async fn revive(&self) -> std::io::Result<bool> {
        let mut accepting = self.accepting.lock().await;
        let addr = self.shared.addr();
        let reached =
            mq_rt::timeout(Duration::from_secs(1), tokio::net::TcpStream::connect(addr)).await;
        if matches!(reached, Ok(Ok(_))) {
            return Ok(false);
        }
        close(&mut accepting).await;
        let tcp = match tokio::net::TcpListener::bind(addr).await {
            Ok(tcp) => tcp,
            Err(_) => tokio::net::TcpListener::bind(("127.0.0.1", 0)).await?,
        };
        let now = tcp.local_addr()?;
        *lock(&self.shared.addr) = now;
        *accepting = Some(accept(self.app.clone(), tcp, self.shutdown.clone()));
        tracing::info!(moved = now != addr, "stream server bound again");
        Ok(now != addr)
    }

    /// Tests: the listener goes, as when the system takes it.
    #[doc(hidden)]
    #[cfg(not(target_arch = "wasm32"))]
    pub async fn close_listener(&self) {
        close(&mut *self.accepting.lock().await).await;
    }

    /// A playback that serves at once, with no check of its origin: for the
    /// CLI and examples. `filename` only helps players guess the container;
    /// it carries no secrets. An HTTP upstream starts reading at once.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn register(&self, upstream: Upstream, filename: &str) -> Lease {
        self.lease(
            new_token(),
            self.playback(upstream, filename, true, None),
            &file_name(filename),
            None,
        )
    }

    /// A playback whose origin answered within `deadline`, so a dead link
    /// fails here instead of in the player. For a file that answer is the
    /// read that goes on to serve the player; no extra request is made. A
    /// body declared or sniffed as a playlist is fetched whole and rewritten
    /// once within the same deadline, and then served as one (`format`); a
    /// declared one that is not a playlist, and DASH, fail. The token exists
    /// only once all that is done: dropping this future first leaves none,
    /// and stops the reads. A player that plays HLS only: see `open_for`.
    pub async fn open(
        &self,
        upstream: Upstream,
        filename: &str,
        deadline: Duration,
    ) -> Result<Lease, String> {
        self.open_for(upstream, filename, deadline, &[Format::Hls])
            .await
    }

    /// `open` for a player that plays the formats `plays` names (its device
    /// caps): a playlist of another format fails with its words, whether
    /// its type or path declared it or its first bytes did.
    #[cfg(not(target_arch = "wasm32"))]
    pub async fn open_for(
        &self,
        upstream: Upstream,
        filename: &str,
        deadline: Duration,
        plays: &[Format],
    ) -> Result<Lease, String> {
        self.open_kept(upstream, filename, deadline, plays, true, None)
            .await
            .map_err(|e| e.words)
    }

    /// `open_for`; `keep` says whether the playback's bytes may stay in the
    /// block store (`set_store`). The core says no for Incognito and for kids
    /// profiles, whose viewing is never written to disk. `received` counts
    /// the bytes the origin sends, from the first one on (the loading screen's
    /// live megabytes and speed, before the lease exists).
    #[cfg(not(target_arch = "wasm32"))]
    pub async fn open_kept(
        &self,
        upstream: Upstream,
        filename: &str,
        deadline: Duration,
        plays: &[Format],
        keep: bool,
        received: Option<Arc<AtomicU64>>,
    ) -> Result<Lease, OpenError> {
        let playback = self.playback(upstream, filename, keep, received);
        // The token goes in the map only at the end, but a playlist's dry run
        // writes it into the children's URLs, so the size limit sees them.
        let token = new_token();
        // Torrent playbacks are checked before they get here; a file on
        // this device needs no check.
        let Content::Http(source) = &playback.body else {
            return Ok(self.lease(token, playback, &file_name(filename), None));
        };
        let source = source.clone();
        let end = Instant::now() + deadline;
        // Set once the source answered with a playlist (declared or sniffed):
        // from then on, too slow is the playlist's fault, not the source's.
        let playlist = AtomicBool::new(false);
        let detect = self.detect(&source, &token, &playback.released, end, &playlist, plays);
        match mq_rt::timeout_at(end.into(), detect).await {
            Ok(Ok(None)) => Ok(self.lease(token, playback, &file_name(filename), None)),
            Ok(Ok(Some(hls))) => {
                // The cursors stop: every request fetches the playlist fresh.
                playback.release();
                // The player gets the served format: DASH as HLS ends in `.m3u8`.
                let kind = hls.serve;
                let playback = Arc::new(Playback {
                    body: Content::Hls(hls),
                    released: CancellationToken::new(),
                    subtitles: Mutex::default(),
                    trouble: Mutex::default(),
                    timing: AutoTiming::default(),
                    #[cfg(not(target_arch = "wasm32"))]
                    streamed: Default::default(),
                    relabel: Default::default(),
                    fault: Mutex::default(),
                    waits: Arc::default(),
                });
                let name = manifest_name(filename, kind);
                Ok(self.lease(token, playback, &name, Some(kind)))
            }
            Ok(Err(error)) => {
                playback.release();
                Err(error)
            }
            Err(_) => {
                playback.release();
                if playlist.load(Ordering::Relaxed) {
                    Err(OpenError::playlist())
                } else {
                    Err(OpenError::silent())
                }
            }
        }
    }

    /// A file (`None`) or a manifest, by the first answer's type, the
    /// URLs' paths and the body's first bytes (plans/c21-c23-loopback.md
    /// 3.3). A ranged origin's first bytes come from the read-ahead cache, a
    /// passthrough origin's from one fresh request; a video or audio type of
    /// a size no playlist has is a file at once, so files keep their start.
    #[cfg(not(target_arch = "wasm32"))]
    async fn detect(
        &self,
        source: &ahead::Source,
        token: &str,
        released: &CancellationToken,
        end: Instant,
        playlist: &AtomicBool,
        plays: &[Format],
    ) -> Result<Option<Arc<Hls>>, OpenError> {
        let listed = source.url().to_owned();
        let (declared, prefix, html) = match source.meta(0).await {
            Ok(meta) => {
                let content_type = header_text(&meta.headers);
                let urls = [listed.as_str(), &source.final_url()];
                let declared = manifest::declared(content_type, &urls);
                if declared.is_none() && !manifest::candidate(content_type, Some(meta.len)) {
                    return Ok(None);
                }
                playlist.store(declared.is_some(), Ordering::Relaxed);
                let want = meta.len.min(manifest::SNIFF as u64);
                let mut prefix = BytesMut::new();
                while (prefix.len() as u64) < want {
                    let more = source.read(prefix.len() as u64, want).await;
                    let more = more.map_err(|_| OpenError::unreachable("unreachable"))?;
                    if more.is_empty() {
                        break;
                    }
                    prefix.extend_from_slice(&more);
                }
                (declared, prefix.freeze(), manifest::html(content_type))
            }
            Err(ahead::Refusal::Passthrough) => {
                let opts = source.options();
                let upstream = source.http().stream(&listed, None, &opts).await;
                let mut upstream = upstream.map_err(|e| open_error(&e))?;
                if !(200..300).contains(&upstream.status) {
                    let status = StatusCode::from_u16(upstream.status);
                    return Err(status.map_or_else(
                        |_| OpenError::unreachable("unreachable"),
                        OpenError::status,
                    ));
                }
                let content_type = header_text(&upstream.headers);
                let html = manifest::html(content_type);
                let urls = [listed.as_str(), upstream.final_url.as_str()];
                let declared = manifest::declared(content_type, &urls);
                if declared.is_none() && !manifest::candidate(content_type, None) {
                    return Ok(None);
                }
                playlist.store(declared.is_some(), Ordering::Relaxed);
                let mut prefix = BytesMut::new();
                while prefix.len() < manifest::SNIFF {
                    match upstream.next_chunk().await {
                        Some(Ok(chunk)) => prefix.extend_from_slice(&chunk),
                        // A body cut short is judged by what arrived.
                        Some(Err(_)) | None => break,
                    }
                }
                prefix.truncate(manifest::SNIFF);
                (declared, prefix.freeze(), html)
            }
            Err(ahead::Refusal::Status(status, _)) => return Err(OpenError::status(status)),
            Err(ahead::Refusal::Blocked) => return Err(OpenError::private()),
            Err(ahead::Refusal::Failed(reason)) => {
                tracing::info!("stream source unreachable: {reason}");
                return Err(OpenError::unreachable(reason));
            }
        };
        // Markup the origin calls a web page is one, whatever its tags.
        let sniffed = match manifest::sniff(&prefix) {
            Sniffed::File if html && prefix.trim_ascii_start().starts_with(b"<") => Sniffed::Page,
            sniffed => sniffed,
        };
        let kind = match (sniffed, declared) {
            (Sniffed::Hls, None | Some(Declared::Hls)) => Format::Hls,
            (Sniffed::Dash, None | Some(Declared::Dash)) => Format::Dash,
            (Sniffed::File, None) => return Ok(None),
            (Sniffed::Page, _) => return Err(OpenError::page()),
            // Declared but not that format, a DASH patch, a DOCTYPE: a
            // declared body is never served raw.
            _ => return Err(OpenError::playlist()),
        };
        playlist.store(true, Ordering::Relaxed);
        // DASH goes to a player that plays HLS and not DASH as HLS.
        let serve = if plays.contains(&kind) {
            kind
        } else if kind == Format::Dash && plays.contains(&Format::Hls) {
            Format::Hls
        } else {
            return Err(OpenError::format());
        };
        let url = Url::parse(&listed).map_err(|_| OpenError::playlist())?;
        let core = format!("http://{}/", self.shared.addr());
        let hls = Arc::new(Hls {
            url,
            kind,
            serve,
            http: source.http().clone(),
            headers: source.headers().to_vec(),
            prefix: format!("{core}c/{token}/"),
            templates: format!("{core}t/{token}/"),
            renditions: format!("{core}h/{token}/"),
            core,
            table: Arc::default(),
            media: Mutex::default(),
            #[cfg(test)]
            hook: None,
        });
        let (body, base) = fetch_playlist(&hls, &hls.url, &[], MANIFEST_DEADLINE)
            .await
            .map_err(|e| match e {
                // The source answered with a playlist: too slow is the
                // playlist's.
                HttpError::Timeout(_) => OpenError::playlist(),
                e => open_error(&e),
            })?;
        // A dry run: the ids it registers stay valid for the real requests.
        let rewritten = rewrite(&hls, body, base, None, released, end).await;
        if let Err(reason) = rewritten {
            tracing::info!("stream playlist refused: {reason}");
            return Err(refusal(reason));
        }
        Ok(Some(hls))
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn playback(
        &self,
        upstream: Upstream,
        filename: &str,
        keep: bool,
        received: Option<Arc<AtomicU64>>,
    ) -> Arc<Playback> {
        let body = match upstream {
            Upstream::Http {
                url,
                headers,
                addon_url,
            } => {
                let http = upstream_http(&self.shared.http, addon_url.as_ref());
                let store = if keep {
                    lock(&self.shared.store).clone()
                } else {
                    None
                };
                let source = ahead::Source::new(http, url, headers, store, received);
                source.prefetch();
                Content::Http(source)
            }
            #[cfg(feature = "torrent")]
            Upstream::Torrent { claim, file } => Content::Torrent { claim, file },
            Upstream::File { path, len, held } => Content::File(Arc::new(file::LocalFile {
                path,
                name: file_name(filename),
                len,
                held,
            })),
        };
        Arc::new(Playback {
            body,
            released: CancellationToken::new(),
            subtitles: Mutex::default(),
            trouble: Mutex::default(),
            timing: AutoTiming::default(),
            #[cfg(not(target_arch = "wasm32"))]
            streamed: Default::default(),
            relabel: Default::default(),
            fault: Mutex::default(),
            waits: Arc::default(),
        })
    }

    /// `name` is already the main URL's name (`file_name`, `manifest_name`).
    #[cfg(not(target_arch = "wasm32"))]
    fn lease(
        &self,
        token: String,
        playback: Arc<Playback>,
        name: &str,
        format: Option<Format>,
    ) -> Lease {
        lock(&self.shared.playbacks).insert(token.clone(), playback.clone());
        let url = format!("http://{}/s/{token}/{name}", self.shared.addr());
        Lease {
            url,
            format,
            untried: false,
            token,
            playback,
            shared: self.shared.clone(),
        }
    }

    /// Playbacks with a live token.
    pub fn playbacks(&self) -> usize {
        lock(&self.shared.playbacks).len()
    }

    /// Keeps the bytes of HTTP playbacks in `store` from now on (unless a
    /// playback is opened with `open_kept(.., false)`): later seeks and later
    /// plays of the same file read them from disk.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn set_store(&self, store: Arc<DiskStore>) {
        *lock(&self.shared.store) = Some(store);
    }

    /// Deletes every kept block (sign-out, clear data).
    #[cfg(not(target_arch = "wasm32"))]
    pub fn clear_store(&self) {
        if let Some(store) = lock(&self.shared.store).as_ref() {
            store.clear();
        }
    }

    /// Serves `logos` from now on; set once, later calls change nothing.
    pub fn set_logos(&self, logos: &'static [Logo]) {
        let _ = self.shared.logos.set(logos);
    }

    /// The loopback URL of logo `key`, when it is one of `set_logos`'.
    pub fn logo_url(&self, key: &str) -> Option<String> {
        let known = self.shared.logos.get()?.iter().any(|l| l.key == key);
        known.then(|| {
            let port = self.shared.addr().port();
            format!(
                "http://127.0.0.1:{port}/logo/{}/{key}",
                self.shared.logo_token
            )
        })
    }

    pub fn addr(&self) -> SocketAddr {
        self.shared.addr()
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl Drop for StreamServer {
    /// Every token goes, every body and fetch ends, and axum closes the
    /// connections, keep-alive ones too.
    fn drop(&mut self) {
        self.shutdown.cancel();
        let playbacks = std::mem::take(&mut *lock(&self.shared.playbacks));
        for playback in playbacks.values() {
            playback.release();
        }
    }
}

/// The server's listener. Its connections fail every read and write once
/// the server is dropped, so a player that stopped reading cannot keep a
/// connection task, or graceful shutdown, waiting.
/// Ends the accept loop; its listener is closed once this returns.
#[cfg(not(target_arch = "wasm32"))]
async fn close(accepting: &mut Option<mq_rt::JoinHandle<()>>) {
    if let Some(task) = accepting.take() {
        task.abort();
        let _ = task.await;
    }
}

/// Serves `app` on `tcp` until the server stops or `revive` replaces the
/// listener (dropping this task closes only the listener: connections run
/// on their own tasks).
#[cfg(not(target_arch = "wasm32"))]
fn accept(
    app: Router,
    tcp: tokio::net::TcpListener,
    shutdown: CancellationToken,
) -> mq_rt::JoinHandle<()> {
    let stop = shutdown.clone().cancelled_owned();
    let listener = Loopback { tcp, shutdown };
    mq_rt::spawn(async move {
        let _ = axum::serve(listener, app)
            .with_graceful_shutdown(stop)
            .await;
    })
}

#[cfg(not(target_arch = "wasm32"))]
struct Loopback {
    tcp: tokio::net::TcpListener,
    shutdown: CancellationToken,
}

#[cfg(not(target_arch = "wasm32"))]
impl axum::serve::Listener for Loopback {
    type Io = Conn;
    type Addr = SocketAddr;

    async fn accept(&mut self) -> (Conn, SocketAddr) {
        let (io, addr) = axum::serve::Listener::accept(&mut self.tcp).await;
        let closed = Box::pin(self.shutdown.clone().cancelled_owned());
        (Conn { io, closed }, addr)
    }

    fn local_addr(&self) -> std::io::Result<SocketAddr> {
        self.tcp.local_addr()
    }
}

#[cfg(not(target_arch = "wasm32"))]
struct Conn {
    io: tokio::net::TcpStream,
    closed: Pin<Box<dyn Future<Output = ()> + Send>>,
}

#[cfg(not(target_arch = "wasm32"))]
impl Conn {
    /// An error once the server is gone. Polling also wakes a task that
    /// waits on the socket when that happens.
    fn open(&mut self, cx: &mut Context<'_>) -> std::io::Result<()> {
        match self.closed.as_mut().poll(cx) {
            Poll::Ready(()) => Err(std::io::ErrorKind::ConnectionAborted.into()),
            Poll::Pending => Ok(()),
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl AsyncRead for Conn {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<std::io::Result<()>> {
        self.open(cx)?;
        Pin::new(&mut self.io).poll_read(cx, buf)
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl AsyncWrite for Conn {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<std::io::Result<usize>> {
        self.open(cx)?;
        Pin::new(&mut self.io).poll_write(cx, buf)
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        self.open(cx)?;
        Pin::new(&mut self.io).poll_flush(cx)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.io).poll_shutdown(cx)
    }
}

/// A response body fed from a task of its own, which ends at release
/// whether or not the player reads, and when the player goes. So a player
/// that stopped reading keeps neither an upstream response and its request
/// slot nor a torrent range's demand.
#[cfg(not(target_arch = "wasm32"))]
fn pumped<S>(chunks: S, released: CancellationToken) -> Body
where
    S: Stream<Item = std::io::Result<bytes::Bytes>> + Send + 'static,
{
    let (tx, rx) = tokio::sync::mpsc::channel(1);
    mq_rt::spawn(async move {
        let pump = async {
            let mut chunks = std::pin::pin!(chunks);
            while let Some(chunk) = chunks.next().await {
                if tx.send(chunk).await.is_err() {
                    return;
                }
            }
        };
        tokio::select! {
            () = pump => {}
            () = tx.closed() => {}
            () = released.cancelled() => {}
        }
    });
    Body::from_stream(stream::unfold(rx, |mut rx| async move {
        rx.recv().await.map(|chunk| (chunk, rx))
    }))
}

/// One playback's token: its URL and its subtitles' work while the lease
/// lives. Dropping it removes the token, ends bodies being served and stops
/// every upstream read.
pub struct Lease {
    pub url: String,
    /// `None` for a file.
    pub format: Option<Format>,
    /// Nobody could read the link: a browser page's first read was blocked,
    /// so it may be dead. Nothing lasting is kept of it until it plays.
    pub untried: bool,
    token: String,
    playback: Arc<Playback>,
    shared: Arc<Shared>,
}

impl Lease {
    /// Where this playback's subtitle tracks are added, for as long as it
    /// lives.
    pub fn subtitles(&self) -> SubtitleSlot {
        SubtitleSlot {
            playback: Arc::downgrade(&self.playback),
            shared: Arc::downgrade(&self.shared),
            base: format!("http://{}/sub/{}", self.shared.addr(), self.token),
        }
    }

    /// The playback's bytes in process (through its read-ahead cache), for
    /// the subtitle hash; `None` for an origin that ignores ranges and for a
    /// torrent, which has its own reader.
    pub fn reader(&self) -> Option<Box<dyn mq_media::RangeReader>> {
        match &self.playback.body {
            #[cfg(target_arch = "wasm32")]
            Content::Http(source) => Some(Box::new(source.reader())),
            #[cfg(not(target_arch = "wasm32"))]
            Content::Http(source) if !source.passthrough() => {
                Some(Box::new(ahead::Reader(source.clone())))
            }
            #[cfg(not(target_arch = "wasm32"))]
            Content::File(file) => Some(Box::new(mq_media::FileRangeReader::new(&file.path))),
            #[allow(unreachable_patterns)]
            _ => None,
        }
    }

    /// The file's length as its origin said it, also for one that ignores
    /// ranges; `None` when it said none, and for a torrent or a kept file.
    pub fn size(&self) -> Option<u64> {
        match &self.playback.body {
            #[cfg(target_arch = "wasm32")]
            Content::Http(source) => source.len,
            #[cfg(not(target_arch = "wasm32"))]
            Content::Http(source) => source.told(),
            #[allow(unreachable_patterns)]
            _ => None,
        }
    }

    /// The connection's capacity as this playback measured it
    /// (plans/m13-stream-choice.md 5): bytes received while the origin's
    /// answer was awaited, and that time, in its first 30 s. `None` for a
    /// torrent (the engine counts its own), a manifest, or an origin that
    /// ignores ranges.
    pub fn sample(&self) -> Option<(u64, std::time::Duration)> {
        match &self.playback.body {
            #[cfg(not(target_arch = "wasm32"))]
            Content::Http(source) if !source.passthrough() => Some(source.sample()),
            // webOS: the player reads the source; the core sees no bytes.
            _ => None,
        }
    }

    /// One byte of the source, asked now through the playback's scoped
    /// client: how it answers, in `failOver`'s terms (`http` with the
    /// status, `timeout`, `network`), or `None` when it served it. For a
    /// player that cannot say why it failed (webOS: the player reads the
    /// source itself; plans/webos.md 3.4). `None` too for a body that is
    /// not an HTTP source, and once the playback was released.
    pub fn probe(&self) -> futures_util::future::BoxFuture<'static, Option<Fault>> {
        #[cfg(not(target_arch = "wasm32"))]
        let (http, url, opts) = match &self.playback.body {
            Content::Http(source) => (
                source.http().clone(),
                source.url().to_owned(),
                source.options(),
            ),
            _ => return Box::pin(async { None }),
        };
        #[cfg(target_arch = "wasm32")]
        let (http, url, opts) = match &self.playback.body {
            Content::Http(source) => (
                source.http.clone(),
                source.final_url.clone(),
                source.options(),
            ),
        };
        let opts = RequestOptions {
            timeout: Duration::from_secs(10),
            // A source that ignores the range sends its whole body: what
            // came is enough.
            max_bytes: 64 * 1024,
            ..opts
        };
        // webOS: the host drops the answer after its first byte, whatever
        // its status.
        #[cfg(target_arch = "wasm32")]
        let ask = async move {
            let prefix = http.get_prefix(&url, 0, 1, &opts).await?;
            match prefix.response.status {
                200..=299 => Ok(()),
                status => Err(HttpError::Status {
                    status,
                    body: Bytes::new(),
                    retry_after: None,
                }),
            }
        };
        #[cfg(not(target_arch = "wasm32"))]
        let ask = async move { http.get_range(&url, 0, 1, &opts).await.map(drop) };
        let released = self.playback.released.clone();
        Box::pin(async move {
            match released.run_until_cancelled(ask).await? {
                Ok(()) | Err(HttpError::TooLarge { .. }) => None,
                Err(HttpError::Status { status, .. }) => Some(("http", Some(status))),
                Err(HttpError::Timeout(_)) => Some(("timeout", None)),
                Err(_) => Some(("network", None)),
            }
        })
    }

    /// Whether the file has an `hev1` or `dvhe` entry with no parameter
    /// sets: Apple shows no picture from it, even relabelled. The same scan
    /// as the relabel (one per playback, an MP4 or MOV file only).
    pub fn picture_missing_on_apple(&self) -> futures_util::future::BoxFuture<'static, bool> {
        let playback = self.playback.clone();
        Box::pin(async move { scan(&playback).await.bare })
    }

    /// How the source failed an answer to the player in the last
    /// `FAULT_FRESH`, as a player's `failOver` says it (`http` with the
    /// status, or `network` for no answer), for `failure_words`: a player
    /// that calls a failed segment a format or decode error then says what
    /// really failed.
    /// A torrent read of the player's that waited `SLOW` for pieces answers
    /// `timeout`: the swarm's, never the version's.
    pub fn source_failure(&self) -> Option<(&'static str, Option<u16>)> {
        let fault = *lock(&self.playback.fault);
        fault_of(fault, self.starved())
    }

    /// Whether a read of the player's has waited `SLOW` or longer for the
    /// torrent's pieces (`Waits::starved`).
    pub fn starved(&self) -> bool {
        lock(&self.playback.waits).starved()
    }
}

impl std::fmt::Debug for Lease {
    /// Never the URL: its token is the playback's only secret.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Lease").finish_non_exhaustive()
    }
}

impl Drop for Lease {
    fn drop(&mut self) {
        let mut playbacks = lock(&self.shared.playbacks);
        if playbacks
            .get(&self.token)
            .is_some_and(|p| Arc::ptr_eq(p, &self.playback))
        {
            playbacks.remove(&self.token);
        }
        drop(playbacks);
        self.playback.release();
    }
}

/// Adds subtitle tracks to one playback. It never keeps the playback alive:
/// once the lease is gone, `add` gives `None`.
#[derive(Clone)]
pub struct SubtitleSlot {
    playback: Weak<Playback>,
    shared: Weak<Shared>,
    base: String,
}

impl SubtitleSlot {
    /// The URL that serves the addon's file `url` as UTF-8 WebVTT. The same
    /// file gets the same URL, so tracks compare by it. `addon_url` is the
    /// install whose answer named the file: the fetch reaches only its own
    /// host among private addresses. `None` once the playback was released.
    pub fn add(&self, url: &str, lang: &str, addon_url: Option<&Url>) -> Option<String> {
        let origin = Origin::Url {
            url: url.to_owned(),
            addon_url: addon_url.cloned(),
        };
        self.push(lang, origin)
    }

    /// The URL that serves what `fetch` gives as UTF-8 WebVTT, the same for
    /// the same `key`. `fetch` runs on every request of the URL, ends with
    /// the playback, and reports its own failures: the route answers them
    /// with an empty WebVTT and reports only a file it cannot read.
    pub fn add_fetched(&self, key: &str, lang: &str, fetch: Fetch) -> Option<String> {
        let origin = Origin::Fetch {
            key: key.to_owned(),
            fetch,
        };
        self.push(lang, origin)
    }

    fn push(&self, lang: &str, origin: Origin) -> Option<String> {
        let playback = self.playback.upgrade()?;
        if playback.released.is_cancelled() {
            return None;
        }
        let subtitle = Subtitle {
            lang: lang.to_owned(),
            origin,
            timed: Arc::default(),
        };
        let mut subtitles = lock(&playback.subtitles);
        let id = match subtitles.iter().position(|s| *s == subtitle) {
            Some(id) => id,
            None => {
                subtitles.push(subtitle);
                subtitles.len() - 1
            }
        };
        Some(format!("{}/{id}/{}.vtt", self.base, sanitize(lang)))
    }

    /// `report` hears of every subtitle of this playback that could not be
    /// served, with the URL `add` gave for it. The route answers those with
    /// an empty WebVTT, so no player ever sees a subtitle error: the
    /// playback says what happened instead.
    pub fn on_trouble(&self, report: impl Fn(&str, SubtitleTrouble) + Send + Sync + 'static) {
        if let Some(playback) = self.playback.upgrade() {
            *lock(&playback.trouble) = Some(Arc::new(report));
        }
    }

    /// `report` hears every subtitle the reference times: its URL, then the
    /// timing that maps its times onto the file's, or `None` when a timing
    /// a growing reference gave is withdrawn. A subtitle that fits, or that
    /// has no clear answer, is never reported.
    pub fn on_timing(&self, report: impl Fn(&str, Option<Timing>) + Send + Sync + 'static) {
        if let Some(playback) = self.playback.upgrade() {
            *lock(&playback.timing.report) = Some(Arc::new(report));
        }
    }

    /// `count` hears each verdict with its source (`fixed (hash)`) and each
    /// streamed source that gives up, for the device tally (decision 21).
    pub fn on_count(&self, count: impl Fn(&str) + Send + Sync + 'static) {
        if let Some(playback) = self.playback.upgrade() {
            *lock(&playback.timing.count) = Some(Arc::new(count));
        }
    }

    /// `stage` hears a subtitle (its URL) whose late timing, or its
    /// withdraw, was decided and now waits for a gap: the runtime checks at
    /// `on_timing` that the line and its edits did not change since
    /// (decision 5).
    pub fn on_stage(&self, stage: impl Fn(&str) + Send + Sync + 'static) {
        if let Some(playback) = self.playback.upgrade() {
            *lock(&playback.timing.stage) = Some(Arc::new(stage));
        }
    }

    /// `display` gives the map the player draws a subtitle (its URL) with
    /// when its automatic timing is the one given (`None`: none), the
    /// viewer's own timing in it: a late change waits for a gap in what is
    /// drawn (decision 5). Without it the automatic timing is drawn as is.
    pub fn on_display(
        &self,
        display: impl Fn(&str, Option<Timing>) -> Timing + Send + Sync + 'static,
    ) {
        if let Some(playback) = self.playback.upgrade() {
            *lock(&playback.timing.display) = Some(Arc::new(display));
        }
    }

    /// `shown` says whether the player shows a subtitle (its URL) on one of
    /// its lines: a commit for a line the viewer left no longer keeps a
    /// growing source past its limits (decision 3). Without it every line
    /// is shown.
    pub fn on_shown(&self, shown: impl Fn(&str) -> bool + Send + Sync + 'static) {
        if let Some(playback) = self.playback.upgrade() {
            *lock(&playback.timing.shown) = Some(Arc::new(shown));
        }
    }

    /// The reference the subtitles are timed against (`Anchor`), or `None`
    /// when there is none. Subtitles served before it came are timed now.
    pub fn set_reference(&self, anchor: Option<Anchor>) {
        self.refer(match anchor {
            Some(anchor) => Reference::Ready(Arc::new(anchor)),
            None => Reference::Absent,
        });
    }

    /// A reference that grows as the film plays, fed through `partial`.
    /// Subtitles are timed as it grows; a later source replaces it here.
    pub fn set_growing(&self, partial: tokio::sync::watch::Receiver<Partial>) {
        self.refer(Reference::Growing(partial));
    }

    /// The audio the player decodes becomes the reference, fed by the
    /// app's `speech` ops (`speech`).
    pub fn set_audio(&self) {
        if let Some(playback) = self.playback.upgrade() {
            self.refer(Reference::Growing(playback.timing.audio.tx.subscribe()));
        }
    }

    /// A `speech` op from the app (decision 11): earshot runs on the chunk
    /// here, inline. An app that cannot tap stops the audio source.
    pub fn speech(&self, op: &speech::Op) {
        if let Some(playback) = self.playback.upgrade() {
            playback.timing.audio.apply(op);
        }
    }

    /// The video's frame rate, when the file says: the audio scorer also
    /// tries the 25-family ratio it makes.
    pub fn set_frame_rate(&self, fps: Option<f64>) {
        if let Some(playback) = self.playback.upgrade() {
            *lock(&playback.timing.audio.fps) = fps;
        }
    }

    /// `listen` hears each line (its URL) the audio source starts (`true`)
    /// or stops (`false`) following: before its commit and through the
    /// observation after it (decision 13).
    pub fn on_listen(&self, listen: impl Fn(&str, bool) + Send + Sync + 'static) {
        if let Some(playback) = self.playback.upgrade() {
            *lock(&playback.timing.audio.listen) = Some(Arc::new(listen));
        }
    }

    /// Subtitle blocks read from the bytes served to the player become the
    /// reference: the best of `tracks` (`mq_media::rank_reference`, a
    /// picture track by `pick_picture`), for a Matroska file whose index
    /// leaves them out (decision 10). A picture codec outside `live` is
    /// decided in shadow. Blocks are read from the first byte served, so
    /// none served before this is missed. A playback with no tap (HLS,
    /// webOS) goes on to audio.
    pub fn set_streamed(
        &self,
        tracks: Vec<mq_media::SubtitleTrack>,
        live: &[mq_media::SubtitleCodec],
    ) {
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(playback) = self.playback.upgrade()
            && !matches!(playback.body, Content::Hls(_))
            && !playback.streamed.gone()
        {
            playback
                .streamed
                .say(streamed::Say::Eligible(Arc::new((tracks, live.to_vec()))));
            return;
        }
        #[cfg(target_arch = "wasm32")]
        let _ = (tracks, live);
        self.set_audio();
    }

    fn refer(&self, reference: Reference) {
        if let Some(playback) = self.playback.upgrade() {
            #[cfg(not(target_arch = "wasm32"))]
            playback.streamed.say(streamed::Say::Dropped);
            playback.timing.reference.send_replace(reference);
        }
    }

    /// The player is at `pos_ms` of the film, and `playing` when the play
    /// advances (not paused, seeking or stalled), at `rate` film ms per
    /// wall ms when the player said: a growing reference's late change
    /// waits for a gap between lines (decision 5).
    pub fn report_playhead(&self, pos_ms: u64, playing: bool, rate: Option<f64>) {
        if let Some(playback) = self.playback.upgrade() {
            playback
                .timing
                .playhead
                .send_modify(|p| *p = Some(Playhead::next(*p, pos_ms, playing, rate)));
        }
    }

    /// The position and play state the runtime last reported.
    pub fn playhead(&self) -> Option<(u64, bool)> {
        let playback = self.playback.upgrade()?;
        let head = (*playback.timing.playhead.borrow())?;
        Some((head.pos_ms, head.playing))
    }

    /// True once a subtitle of this playback was served converted; false
    /// once the playback is released first.
    pub fn served(&self) -> impl Future<Output = bool> + Send + 'static {
        let watch = self
            .playback
            .upgrade()
            .map(|p| (p.timing.served.subscribe(), p.released.clone()));
        async move {
            let Some((mut served, released)) = watch else {
                return false;
            };
            matches!(
                released.run_until_cancelled(served.wait_for(|s| *s)).await,
                Some(Ok(_))
            )
        }
    }

    /// When the lines of the track `add` gave as `url` start (`line_starts`),
    /// fetched without telling `on_trouble` or timing it: for a reference
    /// made of tracks nobody picked. `None` when it cannot be had.
    pub async fn starts(&self, url: &str) -> Option<Vec<u32>> {
        let id = url.strip_prefix(&self.base)?.strip_prefix('/')?;
        let id = parse_id(id.split('/').next()?)?;
        let playback = self.playback.upgrade()?;
        let shared = self.shared.upgrade()?;
        let subtitle = lock(&playback.subtitles).get(id).cloned()?;
        let vtt = fetch_vtt(&shared, &playback, subtitle).await?.ok()?;
        Some(line_starts(&vtt))
    }
}

/// Starts the automatic timing of the subtitle served as `vtt` at `track`,
/// once per playback (`timed`): when the reference is there (now or when it
/// comes), a clear map is reported; a growing reference is followed as it
/// grows (`follow`).
fn time(playback: &Arc<Playback>, timed: &AtomicBool, track: String, vtt: &str) {
    playback.timing.served.send_replace(true);
    if timed.load(Ordering::Relaxed) {
        return;
    }
    // An answer with no lines (a fetch that gave an empty file) leaves the
    // timing to the next one.
    let starts = line_starts(vtt);
    if starts.is_empty() || timed.swap(true, Ordering::Relaxed) {
        return;
    }
    let chosen_ms = playback
        .timing
        .playhead
        .borrow()
        .map_or(0, |h| h.estimate().unwrap_or(h.pos_ms as i64));
    let line = Line {
        track,
        starts,
        spans: align::cue_spans(vtt),
        spoken: audio::speech_cues(vtt),
        chosen_ms,
    };
    let reference = playback.timing.reference.subscribe();
    let released = playback.released.clone();
    let playback = Arc::downgrade(playback);
    mq_rt::spawn(async move {
        released
            .run_until_cancelled(follow(&playback, reference, &line))
            .await;
    });
}

/// One subtitle line being timed: its URL, its starts, and when each of
/// its cues is drawn.
struct Line {
    track: String,
    starts: Vec<u32>,
    spans: Vec<(u32, u32)>,
    /// Its spoken cues, which the audio scorer lays over the speech.
    spoken: Vec<(u32, u32)>,
    /// Where the player was when the line was chosen (0 before any report).
    chosen_ms: i64,
}

/// Follows the playback's reference for `line` until it is decided: a
/// whole-file reference at once, a growing one as it grows, and on to the
/// next source when one hands over without a commit.
async fn follow(
    playback: &Weak<Playback>,
    mut reference: tokio::sync::watch::Receiver<Reference>,
    line: &Line,
) {
    loop {
        let now = reference.borrow_and_update().clone();
        match now {
            Reference::Pending => {}
            Reference::Absent => return,
            Reference::Ready(anchor) => {
                if let Some(verdict) = anchor.shadow_verdict(&line.starts) {
                    tracing::info!("subtitle timing shadow: {verdict:?} (in-file picture)");
                }
                let verdict = anchor.decide(&line.starts);
                let source = anchor.source();
                let timing = match verdict {
                    Verdict::Fixed { ratio, offset_ms } => Some(Timing { ratio, offset_ms }),
                    _ => None,
                };
                verdict_line(playback, verdict_word(verdict), timing, source, None);
                // Before any progress report nothing has played; once the
                // play is on, a late one (a hash row) waits for a gap too.
                let played = playback
                    .upgrade()
                    .is_some_and(|p| p.timing.playhead.borrow().is_some());
                match timing {
                    Some(_) if played => publish(playback, line, None, timing).await,
                    Some(_) => report(playback, &line.track, timing),
                    None => {}
                }
                return;
            }
            Reference::Growing(partial) => {
                match observe(playback, line, partial, &mut reference).await {
                    Followed::Done => return,
                    Followed::Moved => continue,
                }
            }
        }
        if reference.changed().await.is_err() {
            return;
        }
    }
}

/// How following one growing source ended.
enum Followed {
    /// The line is decided (fits, or withdrawn), or keeps its commit: no
    /// later source times it again.
    Done,
    /// The reference moved on to the next source with no commit.
    Moved,
}

/// A growing reference decides again after this many new lines (streamed
/// blocks) or this much newly observed audio (decision 3).
const GROWTH_LINES: usize = 10;
const GROWTH_AUDIO_MS: u64 = 60_000;
/// Observed time without a commit after which a source gives up on a line:
/// 30 minutes of streamed blocks, 20 of audio. Audio observes 20 more
/// minutes after a commit; streamed blocks until fully parsed. The
/// streamed reader keeps its own playing-time limits.
const STREAMED_ACQUIRE_MS: u64 = 30 * 60_000;
const AUDIO_ACQUIRE_MS: u64 = 20 * 60_000;
const AUDIO_AFTER_COMMIT_MS: u64 = 20 * 60_000;
/// Audio's playing-time limits from the line's first listen (decision 3):
/// nothing observed in 10 minutes is `audio unavailable` (no chunk, or a
/// muted player's zeros); 40 minutes end acquisition, and 40 more from the
/// commit end the post-commit watch.
const AUDIO_UNHEARD_MS: u64 = 10 * 60_000;
const AUDIO_PLAYING_MS: u64 = 40 * 60_000;
/// A step between two progress reports counts as played up to this long.
const PLAY_STEP_MAX_MS: u64 = 15_000;

/// Playing time from the progress reports: the time between two reports
/// that both say the play advances.
#[derive(Default)]
struct PlayClock {
    ms: u64,
    last: Option<Playhead>,
}

impl PlayClock {
    // ponytail: the streamed reader's `Feed::played` counts the same way;
    // one clock for both once that file settles.
    fn played(&mut self, now: Playhead) {
        if let Some(last) = self.last.filter(|l| l.playing && now.playing) {
            let step = now.at.saturating_duration_since(last.at).as_millis() as u64;
            self.ms += step.min(PLAY_STEP_MAX_MS);
        }
        self.last = Some(now);
    }
}

/// The next progress report; `None` once the playback is gone.
async fn next_head(
    heads: &mut Option<tokio::sync::watch::Receiver<Option<Playhead>>>,
) -> Option<Option<Playhead>> {
    match heads {
        Some(rx) => {
            rx.changed().await.ok()?;
            Some(*rx.borrow_and_update())
        }
        None => std::future::pending().await,
    }
}

/// Times `line` against one growing source: decides on each growth step,
/// commits at most once, keeps observing after the commit and withdraws it
/// when a later window contradicts it (decision 3). A fix waiting for a
/// gap keeps observing too: a contradiction before the gap cancels it
/// unpublished.
async fn observe(
    playback: &Weak<Playback>,
    line: &Line,
    mut partial: tokio::sync::watch::Receiver<Partial>,
    reference: &mut tokio::sync::watch::Receiver<Reference>,
) -> Followed {
    let mut committed: Option<(Timing, u64)> = None;
    let mut _commit: Option<Commit> = None;
    let mut decided: Option<(usize, u64)> = None;
    let mut live = true;
    let mut pending: Option<std::pin::Pin<Box<dyn Future<Output = ()> + Send + '_>>> = None;
    // The audio scorer's evaluations of this line, the audio track they
    // were made on, the app's listening while the source follows it, the
    // playing time since the listen or the commit, the tracks whose shadow
    // fix was counted, and a stop because the app could not tap.
    let mut evaluations = audio::Evaluations::default();
    let mut heard_track = None;
    let mut _listening: Option<Listen> = None;
    let mut clock = PlayClock::default();
    let mut heads = playback.upgrade().map(|p| p.timing.playhead.subscribe());
    let mut counted: Vec<String> = Vec::new();
    let mut untapped = false;
    loop {
        let p = partial.borrow_and_update().clone();
        let heard = (p.source == PartialSource::Audio)
            .then(|| heard_state(playback))
            .flatten();
        if let Some((track, stopped)) = heard {
            // Another audio track started the timeline over: what this line
            // heard goes, and a fix not yet shown with it (decision 11). A
            // track that taps after one that could not starts again.
            if heard_track.is_some_and(|was| was != track) {
                evaluations = audio::Evaluations::default();
                decided = None;
                if pending.take().is_some() || !p.applies() {
                    (committed, _commit) = (None, None);
                }
            }
            heard_track = Some(track);
            // A tap that hears audio again (a track after one that could
            // not, or the same track late) starts the source with unheard
            // and acquisition clocks of its own.
            if untapped && !stopped {
                (live, untapped) = (true, false);
                clock.ms = 0;
            }
            if live && stopped {
                if committed.is_some() {
                    finish(pending).await;
                    return Followed::Done;
                }
                if p.observed_ms() > 0 {
                    verdict_line(playback, "unsure", None, &p.kind(), Some(&p.reason()));
                }
                (live, untapped) = (false, true);
            }
        }
        // The app sends speech only while the line listens: the line keeps
        // listening through a track that cannot tap, for the next one.
        if p.source == PartialSource::Audio && (live || untapped) {
            if _listening.is_none() {
                clock.ms = 0;
                _listening = Some(Listen::hold(playback, &line.track));
            }
        } else {
            _listening = None;
        }
        if live && due(&p, decided) {
            decided = Some((p.starts.len(), p.observed_ms()));
            match committed {
                None => match decide_growing(playback, &p, line, &mut evaluations).await {
                    Verdict::Fixed { ratio, offset_ms } => {
                        let timing = Timing { ratio, offset_ms };
                        if p.applies() {
                            _commit = Some(Commit::hold(playback, &line.track));
                            pending = Some(Box::pin(publish(playback, line, None, Some(timing))));
                        }
                        // A shadow fix counts once per audio track and play.
                        let again = !p.applies()
                            && heard_name(playback).is_some_and(|name| {
                                counted.contains(&name) || {
                                    counted.push(name);
                                    false
                                }
                            });
                        if !again {
                            verdict_line(
                                playback,
                                "fixed",
                                Some(timing),
                                &p.kind(),
                                Some(&p.reason()),
                            );
                        }
                        committed = Some((timing, p.observed_ms()));
                        clock.ms = 0;
                    }
                    Verdict::Fits => {
                        verdict_line(playback, "fits", None, &p.kind(), Some(&p.reason()));
                        return Followed::Done;
                    }
                    Verdict::Unsure => {}
                },
                Some((timing, _)) => {
                    if contradicted(playback, &p, line, timing).await {
                        // A fix still waiting for its gap was never shown.
                        if p.applies() && pending.take().is_none() {
                            publish(playback, line, Some(timing), None).await;
                        }
                        verdict_line(
                            playback,
                            "withdrawn",
                            Some(timing),
                            &p.kind(),
                            Some(&p.reason()),
                        );
                        return Followed::Done;
                    }
                }
            }
            if !within_budget(&p, committed.map(|(_, at)| at)) {
                if committed.is_some() {
                    finish(pending).await;
                    return Followed::Done;
                }
                verdict_line(playback, "unsure", None, &p.kind(), Some(&p.reason()));
                live = false;
            }
        }
        if untapped && clock.ms >= AUDIO_PLAYING_MS {
            untapped = false;
        }
        if live && p.source == PartialSource::Audio {
            let spent = clock.ms >= AUDIO_PLAYING_MS;
            if committed.is_some() && spent {
                finish(pending).await;
                return Followed::Done;
            }
            if committed.is_none() && spent {
                verdict_line(playback, "unsure", None, &p.kind(), Some(&p.reason()));
                live = false;
            } else if committed.is_none() && clock.ms >= AUDIO_UNHEARD_MS && p.observed_ms() == 0 {
                let why = if heard_muted(playback) {
                    "audio unavailable (muted)"
                } else {
                    "audio unavailable"
                };
                verdict_line(playback, "unsure", None, &p.kind(), Some(why));
                live = false;
            }
        }
        if !live && !untapped {
            _listening = None;
        }
        // What the source grew is read before a waiting fix may show: a
        // contradiction in at the gap's moment cancels the fix.
        tokio::select! {
            biased;
            head = next_head(&mut heads), if (live || untapped) && p.source == PartialSource::Audio => {
                match head {
                    Some(Some(head)) => clock.played(head),
                    Some(None) => {}
                    None => heads = None,
                }
            }
            fed = partial.changed(), if live || untapped => {
                if fed.is_err() && !live {
                    untapped = false;
                } else if fed.is_err() {
                    // The source stopped feeding: a commit stands; otherwise
                    // the line waits for the next source.
                    if committed.is_some() {
                        finish(pending).await;
                        return Followed::Done;
                    }
                    if p.observed_ms() > 0 {
                        verdict_line(playback, "unsure", None, &p.kind(), Some(&p.reason()));
                    }
                    live = false;
                }
            }
            moved = reference.changed() => {
                if committed.is_some() {
                    finish(pending).await;
                }
                return match (moved, committed) {
                    (Ok(()), None) => Followed::Moved,
                    _ => Followed::Done,
                };
            }
            () = async {
                match pending.as_mut() {
                    Some(shown) => shown.await,
                    None => std::future::pending().await,
                }
            } => pending = None,
        }
    }
}

/// A fix that stands once its source is done is still shown.
async fn finish(pending: Option<std::pin::Pin<Box<dyn Future<Output = ()> + Send + '_>>>) {
    if let Some(shown) = pending {
        shown.await;
    }
}

/// A growing reference has grown enough since the last decision to decide
/// again, or is complete.
fn due(p: &Partial, decided: Option<(usize, u64)>) -> bool {
    let Some((lines, observed)) = decided else {
        return true;
    };
    match p.source {
        PartialSource::Streamed => p.complete || p.starts.len() >= lines + GROWTH_LINES,
        PartialSource::Audio => p.observed_ms() >= observed + GROWTH_AUDIO_MS,
    }
}

/// The audio source's track count and whether it stopped.
fn heard_state(playback: &Weak<Playback>) -> Option<(u64, bool)> {
    let p = playback.upgrade()?;
    let audio = &p.timing.audio;
    Some((
        audio.track.load(Ordering::Relaxed),
        audio.stopped.load(Ordering::Relaxed),
    ))
}

/// Whether the audio heard so far was all zeros (a muted player).
fn heard_muted(playback: &Weak<Playback>) -> bool {
    playback
        .upgrade()
        .is_some_and(|p| lock(&p.timing.audio.timeline).muted())
}

/// The audio track the timeline is on, by the app's name for it.
fn heard_name(playback: &Weak<Playback>) -> Option<String> {
    let p = playback.upgrade()?;
    let timeline = lock(&p.timing.audio.timeline);
    timeline.track().map(str::to_owned)
}

/// The audio track and `gen` the timeline is on now.
fn heard_epoch(audio: &AudioFeed) -> (u64, u64) {
    (
        audio.track.load(Ordering::Relaxed),
        audio.gens.load(Ordering::Relaxed),
    )
}

/// `score` on a copy of the speech timeline and the frame rate, on
/// `mq_rt::spawn_blocking`, never on the request loop (decision 11). A new
/// `gen` while it runs starts it over on the new data; a new track cancels
/// it (`None`), as does a playback that is gone.
async fn score_heard<T: Send + 'static>(
    playback: &Weak<Playback>,
    score: impl Fn(&audio::Heard, Option<f64>) -> T + Clone + Send + 'static,
) -> Option<T> {
    loop {
        // Only the frames from the first observed one to the last are copied.
        let (base, probs, observed, fps, epoch) = {
            let p = playback.upgrade()?;
            let audio = &p.timing.audio;
            let fps = *lock(&audio.fps);
            let timeline = lock(&audio.timeline);
            let epoch = heard_epoch(audio);
            let (probs, observed) = (timeline.probs(), timeline.observed());
            let hull = audio::Heard::hull(&observed[..probs.len().min(observed.len())]);
            let (probs, observed) = (
                probs[hull.clone()].to_vec(),
                observed[hull.clone()].to_vec(),
            );
            (hull.start, probs, observed, fps, epoch)
        };
        let run = score.clone();
        let scored =
            mq_rt::spawn_blocking(move || run(&audio::Heard::at(base, &probs, &observed), fps))
                .await
                .ok()?;
        // ponytail: a stale run finishes before the next starts; a cancel
        // flag inside the scorer if runs grow long.
        let now = heard_epoch(&playback.upgrade()?.timing.audio);
        if now == epoch {
            return Some(scored);
        }
        if now.0 != epoch.0 {
            return None;
        }
    }
}

/// The verdict on what a growing source holds now: streamed blocks by
/// their lines (`judge`), audio by the speech scorer (`score_heard`),
/// which commits only once two evaluations agree.
async fn decide_growing(
    playback: &Weak<Playback>,
    p: &Partial,
    line: &Line,
    evaluations: &mut audio::Evaluations,
) -> Verdict {
    if p.source == PartialSource::Streamed {
        return judge(p, &line.starts);
    }
    let (before, spoken) = (evaluations.clone(), line.spoken.clone());
    let scored = score_heard(playback, move |heard, fps| {
        let mut run = before.clone();
        let verdict = run.evaluate(heard, &spoken, fps.and_then(audio::r25));
        (run, verdict)
    })
    .await;
    match scored {
        Some((after, verdict)) => {
            *evaluations = after;
            verdict.unwrap_or(Verdict::Unsure)
        }
        None => Verdict::Unsure,
    }
}

/// A later window contradicts the committed `timing` (decision 3).
async fn contradicted(playback: &Weak<Playback>, p: &Partial, line: &Line, timing: Timing) -> bool {
    if p.source == PartialSource::Streamed {
        return contradicts(
            &p.observed,
            &p.starts,
            &line.starts,
            timing.ratio,
            timing.offset_ms,
        );
    }
    let spoken = line.spoken.clone();
    let committed = Verdict::Fixed {
        ratio: timing.ratio,
        offset_ms: timing.offset_ms,
    };
    score_heard(playback, move |heard, _| {
        audio::contradicted(heard, &spoken, committed)
    })
    .await
    .unwrap_or(false)
}

/// The verdict on what a growing reference holds now: the whole-file rule
/// once every moment is observed (decision 9's hand-over).
fn judge(p: &Partial, candidate: &[u32]) -> Verdict {
    if p.complete {
        Anchor::new(p.starts.to_vec()).decide(candidate)
    } else {
        decide_partial(&p.observed, &p.starts, candidate)
    }
}

/// The source may still observe for this line: before a commit within its
/// acquisition budget, after one (`committed_at`, observed ms then) within
/// its post-commit budget; streamed blocks observe until fully parsed.
fn within_budget(p: &Partial, committed_at: Option<u64>) -> bool {
    let observed = p.observed_ms();
    match (p.source, committed_at) {
        (PartialSource::Streamed, None) => observed < STREAMED_ACQUIRE_MS,
        (PartialSource::Streamed, Some(_)) => !p.complete,
        (PartialSource::Audio, None) => observed < AUDIO_ACQUIRE_MS,
        (PartialSource::Audio, Some(at)) => observed < at + AUDIO_AFTER_COMMIT_MS,
    }
}

/// How often a change waiting for a gap looks again between reports.
const GAP_STEP: Duration = Duration::from_millis(250);
/// The gap a change needs around the estimated playhead: no line drawn
/// under either timing from a second before it to three after.
const GAP_BEFORE_MS: i64 = 1_000;
const GAP_AFTER_MS: i64 = 3_000;
/// After this much play without such a gap (dense dialogue may never give
/// one) the change goes out at the first moment no line is drawn at all.
#[cfg(not(test))]
const GAP_PATIENCE: Duration = Duration::from_secs(30);
/// Five seconds under this crate's unit tests, which play in real time (the
/// integration tests link the real value).
#[cfg(test)]
const GAP_PATIENCE: Duration = Duration::from_secs(5);

/// Reports `after` for `line` (`None`: back to no automatic timing) once
/// the player is in a gap where no line is drawn under `before` or `after`,
/// so a line on screen never jumps (decision 5). A fix for a line none of
/// whose cues was drawn since it was chosen has nothing to jump: it is
/// reported at once. Otherwise it waits for the gap, and after [`GAP_PATIENCE`] of play
/// for the first moment no cue is drawn under either timing, never inside
/// one.
async fn publish(
    playback: &Weak<Playback>,
    line: &Line,
    before: Option<Timing>,
    after: Option<Timing>,
) {
    let Some((mut playhead, stage, display)) = playback.upgrade().map(|p| {
        (
            p.timing.playhead.subscribe(),
            lock(&p.timing.stage).clone(),
            lock(&p.timing.display).clone(),
        )
    }) else {
        return;
    };
    let drawn = |timing: Option<Timing>| match &display {
        Some(display) => display(&line.track, timing),
        None => timing.unwrap_or(Timing {
            ratio: 1.0,
            offset_ms: 0,
        }),
    };
    // A withdraw changes a line that was shown, and always waits.
    if before.is_none() && undrawn(&line.spans, line.chosen_ms, *playhead.borrow(), drawn(None)) {
        report(playback, &line.track, after);
        return;
    }
    if let Some(stage) = stage {
        stage(&line.track);
    }
    let (mut played, mut last, mut ticking) = (Duration::ZERO, mq_rt::Instant::now(), false);
    loop {
        let now = mq_rt::Instant::now();
        if ticking {
            played += now.saturating_duration_since(last);
        }
        last = now;
        let head = *playhead.borrow_and_update();
        let patient = played >= GAP_PATIENCE;
        let maps = [drawn(before), drawn(after)];
        let open = |h| {
            in_gap(&line.spans, h, maps, (GAP_BEFORE_MS, GAP_AFTER_MS))
                || (patient && in_gap(&line.spans, h, maps, (0, 0)))
        };
        if head.is_some_and(open) {
            break;
        }
        // A gap opens by time alone only while there is an estimate;
        // paused or stale, only a report can open one.
        ticking = head.is_some_and(|h| h.estimate().is_some());
        tokio::select! {
            changed = playhead.changed() => if changed.is_err() { return },
            () = mq_rt::sleep(GAP_STEP), if ticking => {}
        }
    }
    report(playback, &line.track, after);
}

/// No cue of the line is drawn under `map` from where the player was when
/// the line was chosen up to where it is now, or it has not reported yet.
/// A seek back over lines already drawn counts the same: nothing is on
/// screen where the player is then either.
fn undrawn(spans: &[(u32, u32)], chosen_ms: i64, head: Option<Playhead>, map: Timing) -> bool {
    let Some(head) = head else {
        return true;
    };
    let now = head.estimate().unwrap_or(head.pos_ms as i64);
    let at = |t: u32| (f64::from(t) * map.ratio) as i64 + i64::from(map.offset_ms);
    !spans
        .iter()
        .any(|&(a, b)| at(b) > chosen_ms && at(a) <= now)
}

/// No cue is drawn under either map from `margin.0` before to `margin.1`
/// after where the player is estimated to be now.
fn in_gap(spans: &[(u32, u32)], head: Playhead, maps: [Timing; 2], margin: (i64, i64)) -> bool {
    let Some(now) = head.estimate() else {
        return false;
    };
    let (from, to) = (now - margin.0, now + margin.1);
    maps.into_iter().all(|Timing { ratio, offset_ms }| {
        let at = |t: u32| (f64::from(t) * ratio) as i64 + i64::from(offset_ms);
        !spans.iter().any(|&(a, b)| at(a) < to && at(b) > from)
    })
}

fn report(playback: &Weak<Playback>, track: &str, timing: Option<Timing>) {
    let report = playback
        .upgrade()
        .and_then(|p| lock(&p.timing.report).clone());
    if let Some(report) = report {
        report(track, timing);
    }
}

fn verdict_word(verdict: Verdict) -> &'static str {
    match verdict {
        Verdict::Fits => "fits",
        Verdict::Fixed { .. } => "fixed",
        Verdict::Unsure => "unsure",
    }
}

/// One more of `what` in the device tally.
pub(crate) fn count(playback: &Weak<Playback>, what: &str) {
    let count = playback
        .upgrade()
        .and_then(|p| lock(&p.timing.count).clone());
    if let Some(count) = count {
        count(what);
    }
}

/// The one line each decided track logs (decision 20), with no URL, and
/// its count by `source`; a growing reference first says its `reason`
/// (`streamed (n lines, m min)`, decision 19).
fn verdict_line(
    playback: &Weak<Playback>,
    word: &str,
    timing: Option<Timing>,
    source: &str,
    reason: Option<&str>,
) {
    count(playback, &format!("{word} ({source})"));
    if let Some(reason) = reason {
        tracing::info!("subtitle reference: {reason}");
    }
    match timing {
        Some(Timing { ratio, offset_ms }) => {
            tracing::info!("subtitle timing: {word} {ratio} {offset_ms} ({source})");
        }
        None => tracing::info!("subtitle timing: {word} ({source})"),
    }
}

/// A route id: decimal, no sign, no leading zero.
fn parse_id(id: &str) -> Option<usize> {
    let digits = !id.is_empty() && id.bytes().all(|b| b.is_ascii_digit());
    (digits && (id == "0" || !id.starts_with('0')))
        .then(|| id.parse::<u32>().ok())
        .flatten()
        .map(|id| id as usize)
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

fn new_token() -> String {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).expect("os randomness");
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// A URL's last part as a name: safe characters only, at most 120 of them,
/// cut in the stem so the extension players read stays.
fn sanitize(name: &str) -> String {
    let clean: String = name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_') {
                c
            } else {
                '_'
            }
        })
        .collect();
    // Every character is ASCII now, so byte offsets are character offsets.
    let clean = match clean.rsplit_once('.') {
        Some((stem, ext)) if !stem.is_empty() && ext.len() <= 16 => {
            let keep = 120 - ext.len() - 1;
            format!("{}.{ext}", &stem[..stem.len().min(keep)])
        }
        _ => clean[..clean.len().min(120)].to_owned(),
    };
    if clean.is_empty() {
        "stream".into()
    } else {
        clean
    }
}

/// Extensions players take for a playlist: Media3 by its source factory
/// (`.ism`, `.isml` for SmoothStreaming, which the app does not ship), mpv by
/// its headerless M3U probe.
#[cfg(not(target_arch = "wasm32"))]
const PLAYLIST_EXTENSIONS: [&str; 7] = ["m3u", "m3u8", "mpd", "strm", "pls", "ism", "isml"];

/// A file's main URL name: a playlist extension becomes `.bin`, so no
/// player takes the file for a playlist.
#[cfg(not(target_arch = "wasm32"))]
fn file_name(filename: &str) -> String {
    let name = sanitize(filename);
    match name.rsplit_once('.') {
        Some((stem, ext)) if PLAYLIST_EXTENSIONS.contains(&ext.to_ascii_lowercase().as_str()) => {
            format!("{stem}.bin")
        }
        _ => name,
    }
}

/// A manifest playback's main URL name: Media3 picks the source by `.m3u8`
/// or `.mpd`.
#[cfg(not(target_arch = "wasm32"))]
fn manifest_name(filename: &str, kind: Format) -> String {
    let name = file_name(filename);
    let stem = name
        .rsplit_once('.')
        .map_or(name.as_str(), |(stem, _)| stem);
    format!("{stem}.{}", kind.extension())
}

/// A response's `Content-Type`.
fn header_text(headers: &HeaderMap) -> Option<&str> {
    headers.get(header::CONTENT_TYPE)?.to_str().ok()
}

/// Response headers forwarded from the origin to the player.
#[cfg(not(target_arch = "wasm32"))]
const PASSTHROUGH: [header::HeaderName; 6] = [
    header::CONTENT_TYPE,
    header::CONTENT_LENGTH,
    header::CONTENT_RANGE,
    header::ACCEPT_RANGES,
    header::LAST_MODIFIED,
    header::ETAG,
];

/// DNS rebinding and proxy guard, before anything else on every path: only
/// a request addressed to this server is answered, by its one `Host` and by
/// the authority of an absolute-form or `CONNECT` target (a player sending
/// everything through the core as its proxy). Any other gets 403, and one
/// debug line that names no address (a hostile page can send many).
#[cfg(not(target_arch = "wasm32"))]
async fn only_loopback(
    State(shared): State<Arc<Shared>>,
    request: Request<Body>,
    next: Next,
) -> Response {
    let port = shared.addr().port();
    let ours = |h: &str| h == format!("127.0.0.1:{port}") || h == format!("localhost:{port}");
    // Exactly one: with two, a front end and this check could read
    // different ones.
    let mut hosts = request.headers().get_all(header::HOST).iter();
    let host = hosts.next().filter(|_| hosts.next().is_none());
    let host = host.and_then(|h| h.to_str().ok());
    let authority = request.uri().authority().map(|a| a.as_str());
    if host.is_some_and(ours) && authority.is_none_or(ours) {
        return next.run(request).await;
    }
    tracing::debug!("refused a request for another host");
    StatusCode::FORBIDDEN.into_response()
}

/// A logo of `set_logos`, under this server's logo token; anything else
/// is not found.
fn logo(shared: &Shared, token: &str, key: &str) -> Option<&'static Logo> {
    let logo = shared.logos.get()?.iter().find(|l| l.key == key)?;
    (token == shared.logo_token).then_some(logo)
}

/// A logo's answer headers.
fn logo_headers(logo: &Logo) -> [(header::HeaderName, &'static str); 3] {
    [
        (header::CONTENT_TYPE, logo.mime),
        (header::CACHE_CONTROL, "private, max-age=86400"),
        (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
    ]
}

#[cfg(not(target_arch = "wasm32"))]
async fn serve_logo(
    State(shared): State<Arc<Shared>>,
    Path((token, key)): Path<(String, String)>,
) -> Response {
    match logo(&shared, &token, &key) {
        Some(logo) => (logo_headers(logo), logo.bytes).into_response(),
        None => StatusCode::NOT_FOUND.into_response(),
    }
}

/// The playback a token names, while its lease lives.
fn playback(shared: &Shared, token: &str) -> Option<Arc<Playback>> {
    lock(&shared.playbacks).get(token).cloned()
}

/// Fetches the addon's subtitle file and answers with UTF-8 WebVTT. Any
/// origin may read it (a browser's `<track crossorigin>`); the token is the
/// capability.
#[cfg(not(target_arch = "wasm32"))]
async fn serve_subtitle(
    State(shared): State<Arc<Shared>>,
    Path((token, id, _name)): Path<(String, String, String)>,
) -> Response {
    match subtitle_vtt(&shared, &token, &id).await {
        Some(vtt) => cors((VTT_HEADERS, vtt).into_response()),
        None => StatusCode::NOT_FOUND.into_response(),
    }
}

/// Never kept by a player's or a browser's cache: a subtitle names what
/// plays (plans/batch-10-incognito.md 5.5), for every profile.
const VTT_HEADERS: [(header::HeaderName, &str); 2] = [
    (header::CONTENT_TYPE, "text/vtt; charset=utf-8"),
    (header::CACHE_CONTROL, "no-store"),
];

/// Subtitle `id` of the playback `token` names, as UTF-8 WebVTT; `None` is
/// not found (no such track, or the playback was released meanwhile).
async fn subtitle_vtt(shared: &Shared, token: &str, id: &str) -> Option<String> {
    let playback = playback(shared, token)?;
    let subtitle = parse_id(id).and_then(|id| lock(&playback.subtitles).get(id).cloned())?;
    let track = format!(
        "http://{}/sub/{token}/{id}/{}.vtt",
        shared.addr(),
        sanitize(&subtitle.lang)
    );
    let timed = subtitle.timed.clone();
    let vtt = fetch_vtt(shared, &playback, subtitle).await?;
    if let Ok(vtt) = &vtt {
        time(&playback, &timed, track.clone(), vtt);
    }
    let vtt = vtt.unwrap_or_else(|trouble| {
        let report = lock(&playback.trouble).clone();
        if let Some((report, trouble)) = report.zip(trouble) {
            report(&track, trouble);
        }
        // An empty track, never an error: a player that meets an error on a
        // subtitle may stop or fail over the video.
        EMPTY_VTT.to_owned()
    });
    Some(vtt)
}

/// `subtitle`'s file as UTF-8 WebVTT, or what kept it (`None` inside: its
/// source said it already); `None` once the playback was released.
async fn fetch_vtt(
    shared: &Shared,
    playback: &Playback,
    subtitle: Subtitle,
) -> Option<Result<String, Option<SubtitleTrouble>>> {
    let read =
        |bytes: &[u8]| to_vtt(bytes, &subtitle.lang).ok_or(Some(SubtitleTrouble::Unreadable));
    // Release ends the fetch too. `Err(None)`: its source said it already.
    let vtt = match subtitle.origin {
        Origin::Url { url, addon_url } => {
            let opts = RequestOptions {
                priority: Priority::Playback,
                timeout: Duration::from_secs(20),
                ..Default::default()
            };
            let http = upstream_http(&shared.http, addon_url.as_ref());
            match playback
                .released
                .run_until_cancelled(http.get(&url, &opts))
                .await
            {
                None => return None,
                Some(Ok(response)) => read(&response.body),
                Some(Err(e)) => {
                    tracing::warn!("subtitle upstream failed: {}", e.kind());
                    Err(Some(trouble(&e)))
                }
            }
        }
        Origin::Fetch { fetch, .. } => match playback.released.run_until_cancelled(fetch()).await {
            None => return None,
            Some(Some(bytes)) => read(&bytes),
            Some(None) => Err(None),
        },
    };
    Some(vtt)
}

/// What a subtitle that could not be served answers.
const EMPTY_VTT: &str = "WEBVTT\n\n";

fn trouble(e: &HttpError) -> SubtitleTrouble {
    match e {
        HttpError::Timeout(_) | HttpError::Network(_) => SubtitleTrouble::Unreachable,
        HttpError::Status { status, .. } if *status >= 500 || matches!(status, 408 | 429) => {
            SubtitleTrouble::Unreachable
        }
        // Gone, refused, too large, or an address it may not reach: asking
        // again gives the same.
        _ => SubtitleTrouble::Unreadable,
    }
}

#[cfg(not(target_arch = "wasm32"))]
async fn serve(
    State(shared): State<Arc<Shared>>,
    Path((token, _name)): Path<(String, String)>,
    request: Request<Body>,
) -> Response {
    let Some(playback) = playback(&shared, &token) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let range = range_of(&request);
    let head_only = request.method() == Method::HEAD;
    let response = match &playback.body {
        Content::Http(source) => {
            let relabel = relabels(playback.clone());
            playback.note(serve_http(source.clone(), range, head_only, relabel).await)
        }
        Content::Hls(hls) => {
            let query = request.uri().query();
            let main = hls.url.clone();
            cors(playback.note(serve_playlist(&playback, hls, None, main, query).await))
        }
        // A web page plays it in a `<video crossorigin>`, as it does the others.
        #[cfg(feature = "torrent")]
        Content::Torrent { claim, file } => {
            let released = playback.released.clone();
            let relabel = relabels(playback.clone());
            let waits = playback.waits.clone();
            cors(
                torrent::serve(
                    claim,
                    *file,
                    range.as_deref(),
                    head_only,
                    released,
                    relabel,
                    waits,
                )
                .await,
            )
        }
        Content::File(local) => {
            let released = playback.released.clone();
            let relabel = relabels(playback.clone());
            cors(
                file::serve(
                    local.clone(),
                    range.as_deref(),
                    head_only,
                    released,
                    relabel,
                )
                .await,
            )
        }
    };
    // Every body of the file, passthrough and kept torrent pieces included,
    // feeds the subtitle block reader (decision 10).
    match &playback.body {
        Content::Hls(_) => response,
        _ => streamed::tapped(&playback, response),
    }
}

/// Reads for a file's `hev1` entries. A torrent's MP4 is Ready only once its
/// whole `moov` is verified (mq-engine-sched README 12), so the scan reads it
/// in one go from disk: the budget fits a large `moov` (Tenzing's is
/// 5.07 MiB; a long 4K remux's tens of MiB).
const RELABEL_BUDGET: mq_media::ProbeBudget = mq_media::ProbeBudget {
    max_bytes: 64 << 20,
    max_time: Duration::from_secs(30),
};

/// A four-byte sample entry type at a file offset, and the type served.
type Relabelled = (u64, [u8; 4]);

/// What the scan of a file's sample entries found.
#[derive(Clone, Default)]
struct Scan {
    /// The entries to serve under the type Apple decodes.
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    relabel: Arc<[Relabelled]>,
    /// An `hev1` or `dvhe` entry whose `hvcC` has no parameter sets:
    /// Apple shows no picture from it in any form.
    bare: bool,
}

/// A body's relabels, awaited before its first bytes: the headers never
/// wait for the scan, and a HEAD request never starts it.
#[cfg(not(target_arch = "wasm32"))]
type Relabel = futures_util::future::BoxFuture<'static, Arc<[Relabelled]>>;

/// The offsets of the file's `hev1` types to serve as `hvc1`: Apple's
/// AVFoundation decodes HEVC only from an `hvc1` sample entry and plays an
/// `hev1` file's sound with no picture. Found once per playback, by the
/// first body sent, wherever `moov` sits; only entries whose `hvcC` holds
/// the parameter sets, since the label does not add them.
#[cfg(not(target_arch = "wasm32"))]
fn relabels(playback: Arc<Playback>) -> Relabel {
    Box::pin(async move { scan(&playback).await.relabel })
}

async fn scan(playback: &Playback) -> Scan {
    let found = playback.relabel.get_or_init(|| async {
        let reader: Box<dyn mq_media::RangeReader> = match &playback.body {
            #[cfg(not(target_arch = "wasm32"))]
            Content::Http(source) if !source.passthrough() => {
                Box::new(ahead::Reader(source.clone()))
            }
            #[cfg(target_arch = "wasm32")]
            Content::Http(source) => Box::new(source.reader()),
            #[cfg(feature = "torrent")]
            // A torrent's file names are its own: only an MP4 or MOV one is
            // read, so other files never wait on the scan's pieces.
            Content::Torrent { claim, file } => match claim.open_reader(*file).await {
                Ok(reader) if iso_bmff(&reader.file().path) => {
                    Box::new(torrent::TorrentBytes(reader))
                }
                _ => return Scan::default(),
            },
            #[cfg(not(target_arch = "wasm32"))]
            Content::File(local) if iso_bmff(&local.path.to_string_lossy()) => {
                Box::new(mq_media::FileRangeReader::new(&local.path))
            }
            #[allow(unreachable_patterns)]
            _ => return Scan::default(),
        };
        let cancel = playback.released.clone();
        let entries = mq_media::hev1_entries(reader.as_ref(), RELABEL_BUDGET, &cancel).await;
        let bare = entries.iter().any(|e| !e.parameter_sets);
        if bare {
            tracing::warn!("an hev1 video entry without parameter sets: no picture on Apple");
        }
        Scan {
            relabel: entries
                .iter()
                .filter(|e| e.parameter_sets)
                .map(|e| (e.fourcc_at, e.serve_as))
                .collect(),
            bare,
        }
    });
    found.await.clone()
}

/// Writes each relabel's type over the one at its offset, for the part
/// that falls in `chunk`, which starts at file offset `pos`: a range may
/// hold part of one.
#[cfg(not(target_arch = "wasm32"))]
fn relabel_chunk(chunk: &mut [u8], pos: u64, relabel: &[Relabelled]) {
    for &(at, kind) in relabel {
        for (i, &byte) in kind.iter().enumerate() {
            let slot = (at + i as u64)
                .checked_sub(pos)
                .and_then(|r| usize::try_from(r).ok())
                .and_then(|r| chunk.get_mut(r));
            if let Some(slot) = slot {
                *slot = byte;
            }
        }
    }
}

/// `bytes` from file offset `pos` as served: the same buffer when no
/// relabelled type falls in it.
#[cfg(not(target_arch = "wasm32"))]
fn relabelled(bytes: Bytes, pos: u64, relabel: &[Relabelled]) -> Bytes {
    let end = pos + bytes.len() as u64;
    if !relabel.iter().any(|&(at, _)| at < end && at + 4 > pos) {
        return bytes;
    }
    let mut owned = bytes.to_vec();
    relabel_chunk(&mut owned, pos, relabel);
    Bytes::from(owned)
}

/// The largest init section read whole to be relabelled; a larger one
/// streams unchanged.
#[cfg(not(target_arch = "wasm32"))]
const INIT_MAX: usize = 1 << 20;

/// An init section (`ftyp` and `moov`) with its `hev1` and `dvhe` entries
/// served as `hvc1` and `dvh1`, the files' rule (`relabels`) on bytes in
/// hand: only entries whose `hvcC` holds the parameter sets; anything else,
/// a range that starts inside the section included, comes back unchanged.
#[cfg(not(target_arch = "wasm32"))]
async fn relabel_init(body: Bytes, released: &CancellationToken) -> Bytes {
    let reader = InMemory(body.clone());
    let budget = mq_media::ProbeBudget {
        max_bytes: INIT_MAX as u64,
        max_time: Duration::from_secs(1),
    };
    let entries = mq_media::hev1_entries(&reader, budget, released).await;
    let relabel: Vec<Relabelled> = entries
        .iter()
        .filter(|e| e.parameter_sets)
        .map(|e| (e.fourcc_at, e.serve_as))
        .collect();
    if entries.iter().any(|e| !e.parameter_sets) {
        tracing::warn!("an hev1 init entry without parameter sets: no picture on Apple");
    }
    relabelled(body, 0, &relabel)
}

/// Bytes already read, as `mq_media` reads a file.
#[cfg(not(target_arch = "wasm32"))]
struct InMemory(Bytes);

#[cfg(not(target_arch = "wasm32"))]
impl mq_media::RangeReader for InMemory {
    fn len(&self) -> futures_util::future::BoxFuture<'_, Result<u64, mq_media::ProbeError>> {
        let len = self.0.len() as u64;
        Box::pin(async move { Ok(len) })
    }

    fn read_at(
        &self,
        offset: u64,
        len: u64,
    ) -> futures_util::future::BoxFuture<'_, Result<Bytes, mq_media::ProbeError>> {
        let start = (offset as usize).min(self.0.len());
        let end = start.saturating_add(len as usize).min(self.0.len());
        let bytes = self.0.slice(start..end);
        Box::pin(async move { Ok(bytes) })
    }
}

/// A child of a manifest playback, by the role that named it: a media
/// playlist or DASH manifest rewritten, media bytes with `Range`, or a small
/// key or time read whole. Every answer may be read by any page; the token
/// is the capability.
#[cfg(not(target_arch = "wasm32"))]
async fn serve_child(
    State(shared): State<Arc<Shared>>,
    Path((token, id, _name)): Path<(String, String, String)>,
    request: Request<Body>,
) -> Response {
    let Some(playback) = playback(&shared, &token) else {
        return cors(StatusCode::NOT_FOUND.into_response());
    };
    let Content::Hls(hls) = &playback.body else {
        return cors(StatusCode::NOT_FOUND.into_response());
    };
    let Some(id) = parse_id(&id).and_then(|id| u32::try_from(id).ok()) else {
        return cors(StatusCode::NOT_FOUND.into_response());
    };
    let found = match table_within(hls, &playback.released, MANIFEST_DEADLINE).await {
        Ok(mut table) => table.get(id),
        Err(status) => return cors(status.into_response()),
    };
    let Some((url, role)) = found else {
        return cors(StatusCode::NOT_FOUND.into_response());
    };
    let released = playback.released.clone();
    let out = match role {
        Role::Playlist | Role::Dash => {
            let query = request.uri().query();
            serve_playlist(&playback, hls, Some(id), url, query).await
        }
        Role::Media | Role::Init => {
            let range = range_of(&request);
            let head_only = request.method() == Method::HEAD;
            let init = role == Role::Init;
            let opts = hls.options();
            proxy(
                &hls.http,
                url.as_str(),
                opts,
                released,
                range,
                head_only,
                init,
            )
            .await
        }
        Role::Small => serve_small(hls, &url, &released).await,
    };
    cors(playback.note(out))
}

/// A media playlist of DASH served as HLS: the `n`th the last master named.
/// Asked before any master (a player that kept the URL), the master is made
/// first. A static MPD's playlists never change, so they are kept.
#[cfg(not(target_arch = "wasm32"))]
async fn serve_rendition(
    State(shared): State<Arc<Shared>>,
    Path((token, n, _name)): Path<(String, usize, String)>,
) -> Response {
    let Some(playback) = playback(&shared, &token) else {
        return cors(StatusCode::NOT_FOUND.into_response());
    };
    let Content::Hls(hls) = &playback.body else {
        return cors(StatusCode::NOT_FOUND.into_response());
    };
    if (hls.kind, hls.serve) != (Format::Dash, Format::Hls) {
        return cors(StatusCode::NOT_FOUND.into_response());
    }
    if lock(&hls.media).is_empty() {
        let master = serve_playlist(&playback, hls, None, hls.url.clone(), None).await;
        if !master.status().is_success() {
            return cors(playback.note(master));
        }
    }
    let Some(text) = lock(&hls.media).get(n).cloned() else {
        return cors(StatusCode::NOT_FOUND.into_response());
    };
    let headers = [
        (header::CONTENT_TYPE, "application/vnd.apple.mpegurl"),
        (header::CACHE_CONTROL, "no-store"),
    ];
    cors((headers, text).into_response())
}

/// A file under a DASH base or template directory: `tail` (the raw path,
/// never decoded) on the entry's origin and prefix, with `Range`.
#[cfg(not(target_arch = "wasm32"))]
async fn serve_template(
    State(shared): State<Arc<Shared>>,
    Path((token, id, _tail)): Path<(String, String, String)>,
    request: Request<Body>,
) -> Response {
    let Some(playback) = playback(&shared, &token) else {
        return cors(StatusCode::NOT_FOUND.into_response());
    };
    let Content::Hls(hls) = &playback.body else {
        return cors(StatusCode::NOT_FOUND.into_response());
    };
    let Some(id) = parse_id(&id).and_then(|id| u32::try_from(id).ok()) else {
        return cors(StatusCode::NOT_FOUND.into_response());
    };
    // `/t/{token}/{id}/` and then the tail, as the player sent it.
    let tail = request.uri().path().splitn(5, '/').nth(4).unwrap_or("");
    let found = match table_within(hls, &playback.released, MANIFEST_DEADLINE).await {
        Ok(mut table) => table.template(id),
        Err(status) => return cors(status.into_response()),
    };
    let url = found.and_then(|(origin, prefix, query)| {
        manifest::template_url(
            &origin,
            &prefix,
            query.as_deref(),
            tail,
            request.uri().query(),
        )
    });
    let Some(url) = url else {
        return cors(StatusCode::NOT_FOUND.into_response());
    };
    let range = range_of(&request);
    let head_only = request.method() == Method::HEAD;
    let released = playback.released.clone();
    let opts = hls.options();
    cors(
        playback.note(
            proxy(
                &hls.http,
                url.as_str(),
                opts,
                released,
                range,
                head_only,
                false,
            )
            .await,
        ),
    )
}

/// Lets any page read the answer (`<video crossorigin>` and Safari's HLS).
#[cfg(not(target_arch = "wasm32"))]
fn cors(mut response: Response) -> Response {
    allow_any_origin(response.headers_mut());
    response
}

/// `Access-Control-Allow-Origin: *`: the token in the path is the capability.
#[cfg(not(target_arch = "wasm32"))]
fn allow_any_origin(headers: &mut HeaderMap) {
    headers.insert(
        header::ACCESS_CONTROL_ALLOW_ORIGIN,
        HeaderValue::from_static("*"),
    );
}

/// The request's `Range` header.
#[cfg(not(target_arch = "wasm32"))]
fn range_of(request: &Request<Body>) -> Option<String> {
    let range = request.headers().get(header::RANGE)?;
    range.to_str().ok().map(str::to_owned)
}

/// The request's LL-HLS directives (`_HLS_msn`, `_HLS_part`, `_HLS_skip`),
/// the only part of a request's query passed on to a playlist's origin.
#[cfg(not(target_arch = "wasm32"))]
fn hls_directives(query: Option<&str>) -> Vec<(String, String)> {
    let Some(query) = query else {
        return Vec::new();
    };
    let mut parsed = Url::parse("http://q/").expect("a valid URL");
    parsed.set_query(Some(query));
    parsed
        .query_pairs()
        .filter(|(name, _)| name.starts_with("_HLS_"))
        .map(|(name, value)| (name.into_owned(), value.into_owned()))
        .collect()
}

/// A playlist fetched whole (at most `MANIFEST_MAX`), with `directives`
/// added to its query; and the final URL it came from, its base.
#[cfg(not(target_arch = "wasm32"))]
async fn fetch_playlist(
    hls: &Hls,
    url: &Url,
    directives: &[(String, String)],
    deadline: Duration,
) -> Result<(Bytes, Url), HttpError> {
    let mut url = url.clone();
    if !directives.is_empty() {
        let mut query = url.query_pairs_mut();
        for (name, value) in directives {
            query.append_pair(name, value);
        }
    }
    let opts = RequestOptions {
        timeout: deadline,
        max_bytes: manifest::MANIFEST_MAX,
        ..hls.options()
    };
    let response = hls.http.get(url.as_str(), &opts).await?;
    Ok((response.body, response.final_url))
}

/// The largest target duration a blocking reload's wait counts: three of
/// them, 90 s, is longer than an origin should hold a reload.
#[cfg(not(target_arch = "wasm32"))]
const TARGET_MAX: u64 = 30;

/// How long a playlist request may take: `MANIFEST_DEADLINE`, or for a
/// blocking reload three of its target durations, each at most
/// `TARGET_MAX`; an origin's huge value would overflow the deadline.
#[cfg(not(target_arch = "wasm32"))]
fn reload_deadline(target: Option<u64>) -> Duration {
    let wait = target.map_or(0, |target| target.min(TARGET_MAX) * 3);
    MANIFEST_DEADLINE.max(Duration::from_secs(wait))
}

/// A playlist (`id`: a child's, `None`: the main one) fetched fresh and
/// rewritten: never cached, as a live one changes with every reload. A
/// blocking reload (`_HLS_msn`) may wait three of its target durations.
#[cfg(not(target_arch = "wasm32"))]
async fn serve_playlist(
    playback: &Playback,
    hls: &Arc<Hls>,
    id: Option<u32>,
    url: Url,
    query: Option<&str>,
) -> Response {
    // The request's clock starts here: a wait for the table counts against
    // its deadline (a lookup never waits past `MANIFEST_DEADLINE`).
    let started = Instant::now();
    let directives = match hls.kind {
        Format::Hls => hls_directives(query),
        Format::Dash => Vec::new(),
    };
    let blocking = directives.iter().any(|(name, _)| name == "_HLS_msn");
    let target = if blocking {
        match table_within(hls, &playback.released, MANIFEST_DEADLINE).await {
            Ok(table) => table.target(id),
            Err(status) => return status.into_response(),
        }
    } else {
        None
    };
    let end = started + reload_deadline(target);
    let left = end.saturating_duration_since(Instant::now());
    let fetch = fetch_playlist(hls, &url, &directives, left);
    let (body, base) = match playback.released.run_until_cancelled(fetch).await {
        None => return StatusCode::NOT_FOUND.into_response(),
        Some(Ok(fetched)) => fetched,
        Some(Err(e)) => {
            tracing::warn!("playlist upstream failed: {}", e.kind());
            return faulted(StatusCode::BAD_GATEWAY, error_status(&e));
        }
    };
    let released = &playback.released;
    let rewritten = rewrite(hls, body, base, id, released, end).await;
    let rewritten = match rewritten {
        Ok(rewritten) => rewritten,
        Err(reason) => {
            tracing::warn!("playlist refused: {reason}");
            return StatusCode::BAD_GATEWAY.into_response();
        }
    };
    let content_type = match hls.serve {
        Format::Hls => "application/vnd.apple.mpegurl",
        Format::Dash => "application/dash+xml",
    };
    (
        [
            (header::CONTENT_TYPE, content_type),
            (header::CACHE_CONTROL, "no-store"),
        ],
        rewritten.text,
    )
        .into_response()
}

/// The playback's table, for a request that reads it: the wait for a
/// rewrite that holds it ends at `bound` (503) or at release (404).
#[cfg(not(target_arch = "wasm32"))]
async fn table_within<'a>(
    hls: &'a Hls,
    released: &CancellationToken,
    bound: Duration,
) -> Result<tokio::sync::MutexGuard<'a, manifest::Table>, StatusCode> {
    let table = mq_rt::timeout(bound, hls.table.lock());
    match released.run_until_cancelled(table).await {
        None => Err(StatusCode::NOT_FOUND),
        Some(Err(_)) => Err(StatusCode::SERVICE_UNAVAILABLE),
        Some(Ok(table)) => Ok(table),
    }
}

/// The table guard on its way to a rewrite's blocking work. The work takes
/// it when it starts; until then it stays here, and when the request gives
/// up (its deadline, release, or a dropped request) this takes it back, so
/// work still queued for a blocking thread never holds the table.
#[cfg(not(target_arch = "wasm32"))]
struct Handoff(Arc<Mutex<Option<tokio::sync::OwnedMutexGuard<manifest::Table>>>>);

#[cfg(not(target_arch = "wasm32"))]
impl Drop for Handoff {
    fn drop(&mut self) {
        lock(&self.0).take();
    }
}

/// Rewrites a fetched playlist (`id`: a child's, `None`: the main one) on a
/// blocking thread, holding the playback's table, and gives up at `end`, at
/// release, or when the request is dropped: the rewrite is CPU work no
/// `await` interrupts, so it checks for those itself and runs where it holds
/// no runtime worker.
#[cfg(not(target_arch = "wasm32"))]
async fn rewrite(
    hls: &Arc<Hls>,
    body: Bytes,
    base: Url,
    id: Option<u32>,
    released: &CancellationToken,
    end: Instant,
) -> Result<manifest::Rewritten, &'static str> {
    let deadline = mq_rt::Instant::from_std(end);
    let table = mq_rt::timeout_at(deadline, hls.table.clone().lock_owned());
    let table = match released.run_until_cancelled(table).await {
        None => return Err("released"),
        Some(Err(_)) => return Err("out of time"),
        Some(Ok(table)) => table,
    };
    let slot = Arc::new(Mutex::new(Some(table)));
    let _handoff = Handoff(slot.clone());
    // Cancelled when this future ends, however it ends: at the deadline
    // (`timeout_at` below returns), at release, or with the request dropped.
    let gone = CancellationToken::new();
    let _gone = gone.clone().drop_guard();
    let hls = hls.clone();
    let release = released.clone();
    let work = mq_rt::spawn_blocking(move || {
        let Some(mut table) = lock(&slot).take() else {
            return Err("out of time");
        };
        #[cfg(test)]
        if let Some(hook) = &hls.hook {
            hook();
        }
        let alive = || !release.is_cancelled() && !gone.is_cancelled();
        let mut children = Children {
            core: &hls.core,
            prefix: &hls.prefix,
            templates: &hls.templates,
            table: &mut table,
            alive: &alive,
        };
        let rewritten = match (hls.kind, hls.serve) {
            (Format::Hls, _) => manifest::rewrite_hls(&body, &base, id.is_some(), &mut children)?,
            (Format::Dash, Format::Dash) => manifest::rewrite_dash(&body, &base, &mut children)?,
            // The MPD is rewritten (and judged) first; HLS is made from that.
            (Format::Dash, Format::Hls) => {
                let mpd = manifest::rewrite_dash(&body, &base, &mut children)?;
                let converted = manifest::dash_to_hls(&mpd.text, &hls.renditions, &mut children)?;
                *lock(&hls.media) = converted.media;
                manifest::Rewritten {
                    text: converted.master,
                    target_duration: None,
                }
            }
        };
        if let Some(target) = rewritten.target_duration {
            table.set_target(id, target);
        }
        Ok(rewritten)
    });
    // Work still queued for a blocking thread cannot look at `released`:
    // release ends the wait here, and `_handoff` takes the table back.
    let work = mq_rt::timeout_at(deadline, work);
    match released.run_until_cancelled(work).await {
        None => Err("released"),
        Some(Ok(Ok(rewritten))) => rewritten,
        Some(Ok(Err(_))) => Err("the rewrite failed"),
        Some(Err(_)) => Err("out of time"),
    }
}

/// A playlist the dry run refused: the format and copy protection reasons
/// as they are, any other as unreadable.
#[cfg(not(target_arch = "wasm32"))]
fn refusal(reason: &str) -> OpenError {
    match reason {
        FORMAT_NOT_HERE => OpenError::format(),
        COPY_PROTECTED => OpenError::protected(),
        _ => OpenError::playlist(),
    }
}

/// A key, read whole: at most `SMALL_MAX`, else 502.
#[cfg(not(target_arch = "wasm32"))]
async fn serve_small(hls: &Hls, url: &Url, released: &CancellationToken) -> Response {
    let opts = RequestOptions {
        timeout: MANIFEST_DEADLINE,
        max_bytes: manifest::SMALL_MAX,
        ..hls.options()
    };
    let fetch = hls.http.get(url.as_str(), &opts);
    match released.run_until_cancelled(fetch).await {
        None => StatusCode::NOT_FOUND.into_response(),
        // Key bytes for a player, never a page: any page may read the
        // answer (`cors`), so it gets no type of the origin's choosing.
        Some(Ok(response)) => (
            [
                (header::CONTENT_TYPE, "application/octet-stream"),
                (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
            ],
            response.body,
        )
            .into_response(),
        Some(Err(e)) => {
            tracing::warn!("key upstream failed: {}", e.kind());
            StatusCode::BAD_GATEWAY.into_response()
        }
    }
}

/// A failed fetch at open: the attempt list's words, and why.
fn open_error(e: &HttpError) -> OpenError {
    match e {
        HttpError::Status { status, .. } => StatusCode::from_u16(*status)
            .map_or_else(|_| OpenError::unreachable("unreachable"), OpenError::status),
        HttpError::BlockedPrivate(_) => OpenError::private(),
        HttpError::Timeout(_) => OpenError::silent(),
        HttpError::TooLarge { .. } => OpenError::playlist(),
        _ => {
            tracing::info!("stream source unreachable: {}", e.reach());
            OpenError::unreachable(e.reach())
        }
    }
}

const UNREACHABLE: &str = "The source could not be reached";
const SILENT: &str = "The source did not answer in time";
#[cfg(not(target_arch = "wasm32"))]
const PAGE: &str = "The link sent a web page, not the video";
const PRIVATE: &str = "The source points to a private network address";

/// A source's error answer in plain words for the attempt list; the status
/// goes to the log only.
fn refused(status: StatusCode) -> String {
    tracing::info!("stream source refused: status {}", status.as_u16());
    status_words(status.as_u16()).into()
}

/// An HTTP status in the attempt list's words: what the stream server says
/// at open, and what a player's `failOver` with that status says. Never the
/// number itself (the owner's rule: the UI shows no status codes).
pub fn status_words(status: u16) -> &'static str {
    match status {
        404 | 410 => "The link no longer exists",
        401 | 403 => "The source refused access",
        429 => "The source is busy, try again soon",
        500..=599 => "The source had an error",
        _ => "The source answered with an error",
    }
}

/// A player's failure of a kind the core has no words for: its own words
/// are a system's (`MEDIA_ELEMENT_ERROR: ...`, an `NSError` description),
/// so they go to the log only.
const NOT_PLAYED: &str = "This source could not be played";

/// Why a player gave a source up, in the attempt list's words, from what its
/// `failOver` reports: `kind` (`http` with `status`, `network`, `timeout`,
/// `unreadable`, `decode`, `audio`, `other`) and the player's own `error`.
/// The stream server's sentences where it has one for the same cause. With
/// no kind (an older client), `other` or one not known here, one plain
/// sentence: the player's `error` and the status go to the log only.
pub fn failure_words(kind: Option<&str>, status: Option<u16>, error: &str) -> String {
    // Cut: the player writes it, at any length.
    let said: String = error.chars().take(200).collect();
    tracing::info!(?kind, ?status, "player gave a source up: {said}");
    match (kind, status) {
        (Some("http"), Some(status)) => status_words(status).into(),
        (Some("http"), None) => "The source answered with an error".into(),
        (Some("network"), _) => UNREACHABLE.into(),
        (Some("timeout"), _) => SILENT.into(),
        (Some("unreadable"), _) => "The file could not be read".into(),
        (Some("decode"), _) => "This device cannot decode the video".into(),
        (Some("audio"), _) => "The audio output failed".into(),
        _ => NOT_PLAYED.into(),
    }
}

/// `bytes=a-b`, `bytes=a-` or `bytes=-n` against `len`, as `[start, end)`.
/// `None` when unsatisfiable or not a single byte range.
#[cfg(not(target_arch = "wasm32"))]
fn parse_range(header: &str, len: u64) -> Option<(u64, u64)> {
    let spec = header.trim().strip_prefix("bytes=")?;
    let (a, b) = spec.split_once('-')?;
    let (start, end) = match (a.trim(), b.trim()) {
        ("", n) => (len.saturating_sub(n.parse().ok()?), len),
        (a, "") => (a.parse().ok()?, len),
        (a, b) => (
            a.parse().ok()?,
            b.parse::<u64>().ok()?.saturating_add(1).min(len),
        ),
    };
    (start < end && start < len).then_some((start, end))
}

/// Status and span for a request against `len`, with `Content-Range` and
/// `Content-Length` set. `None` is unsatisfiable: answer 416 with `out`.
#[cfg(not(target_arch = "wasm32"))]
fn range_headers(
    range: Option<&str>,
    len: u64,
    out: &mut HeaderMap,
) -> Option<(StatusCode, u64, u64)> {
    let (status, start, end) = match range {
        None => (StatusCode::OK, 0, len),
        Some(h) => match parse_range(h, len) {
            Some((start, end)) => {
                let value = format!("bytes {start}-{}/{len}", end - 1);
                if let Ok(v) = HeaderValue::from_str(&value) {
                    out.insert(header::CONTENT_RANGE, v);
                }
                (StatusCode::PARTIAL_CONTENT, start, end)
            }
            None => {
                if let Ok(v) = HeaderValue::from_str(&format!("bytes */{len}")) {
                    out.insert(header::CONTENT_RANGE, v);
                }
                return None;
            }
        },
    };
    out.insert(header::CONTENT_LENGTH, HeaderValue::from(end - start));
    Some((status, start, end))
}

/// An MP4 or MOV file by its name (in a torrent, or a download's).
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn iso_bmff(name: &str) -> bool {
    matches!(content_type(name), "video/mp4" | "video/quicktime")
}

/// A video file's type by its name's extension.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn content_type(name: &str) -> &'static str {
    let ext = name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase());
    match ext.as_deref() {
        Some("mkv") => "video/x-matroska",
        Some("mp4" | "m4v") => "video/mp4",
        Some("webm") => "video/webm",
        Some("avi") => "video/x-msvideo",
        Some("mov") => "video/quicktime",
        Some("ts" | "m2ts") => "video/mp2t",
        Some("mpg" | "mpeg") => "video/mpeg",
        Some("wmv") => "video/x-ms-wmv",
        Some("flv") => "video/x-flv",
        // A download's poster and still (plans/offline-downloads.md 4.11).
        Some("jpg" | "jpeg") => "image/jpeg",
        Some("png") => "image/png",
        Some("webp") => "image/webp",
        _ => "application/octet-stream",
    }
}

#[cfg(feature = "torrent")]
mod torrent {
    use super::*;

    /// Serves one file of the engine with Range support. Headers go out at
    /// once; the body follows as pieces are verified. HEAD opens no demand.
    /// A release before the answer goes out stops the setup too, so a
    /// released torrent is never selected, woken or given demand again.
    pub(crate) async fn serve(
        claim: &mq_engine::Claim,
        file: usize,
        range: Option<&str>,
        head_only: bool,
        released: CancellationToken,
        relabel: Relabel,
        waits: Arc<Mutex<Waits>>,
    ) -> Response {
        let answer = open(
            claim,
            file,
            range,
            head_only,
            released.clone(),
            relabel,
            waits,
        );
        released
            .run_until_cancelled(answer)
            .await
            .unwrap_or_else(|| StatusCode::NOT_FOUND.into_response())
    }

    async fn open(
        claim: &mq_engine::Claim,
        file: usize,
        range: Option<&str>,
        head_only: bool,
        released: CancellationToken,
        relabel: Relabel,
        waits: Arc<Mutex<Waits>>,
    ) -> Response {
        let reader = match claim.open_reader(file).await {
            Ok(r) => r,
            Err(e) => {
                tracing::warn!("torrent stream unavailable: {e}");
                return StatusCode::NOT_FOUND.into_response();
            }
        };
        let len = reader.len();
        let mut out = HeaderMap::new();
        out.insert(header::ACCEPT_RANGES, HeaderValue::from_static("bytes"));
        out.insert(
            header::CONTENT_TYPE,
            HeaderValue::from_static(content_type(&reader.file().path)),
        );
        let (status, start, end) = match range_headers(range, len, &mut out) {
            Some(span) => span,
            None => return (StatusCode::RANGE_NOT_SATISFIABLE, out).into_response(),
        };
        if head_only {
            return (status, out).into_response();
        }
        let body = match reader.range(start, Some(end)).await {
            Ok(body) => body,
            Err(e) => {
                tracing::warn!("torrent range failed: {e}");
                return StatusCode::SERVICE_UNAVAILABLE.into_response();
            }
        };
        // Release ends the body: a read waiting for pieces stops at once,
        // and the range's demand goes.
        let chunks = async move { chunks(body, start, relabel.await, waits) }.flatten_stream();
        (status, out, pumped(chunks, released)).into_response()
    }

    /// `body`'s reads from file offset `start`, `relabel` applied, each
    /// marked in `waits` while it lasts.
    pub(crate) fn chunks<R>(
        body: R,
        start: u64,
        relabel: Arc<[Relabelled]>,
        waits: Arc<Mutex<Waits>>,
    ) -> impl Stream<Item = std::io::Result<bytes::Bytes>> + Send + 'static
    where
        R: AsyncRead + Unpin + Send + 'static,
    {
        stream::unfold(Some((body, start)), move |state| {
            let (relabel, waits) = (relabel.clone(), waits.clone());
            async move {
                use tokio::io::AsyncReadExt;
                let (mut body, pos) = state?;
                let mut buf = vec![0u8; 64 * 1024];
                let mark = WaitMark::new(&waits);
                let read = body.read(&mut buf).await;
                drop(mark);
                match read {
                    Ok(0) => None,
                    Ok(n) => {
                        buf.truncate(n);
                        relabel_chunk(&mut buf, pos, &relabel);
                        Some((Ok(bytes::Bytes::from(buf)), Some((body, pos + n as u64))))
                    }
                    Err(e) => Some((Err(e), None)),
                }
            }
        })
    }

    /// A file of the engine for the container scan: reads wait for pieces.
    pub(crate) struct TorrentBytes(pub(crate) mq_engine::StreamReader);

    impl mq_media::RangeReader for TorrentBytes {
        fn len(&self) -> futures_util::future::BoxFuture<'_, Result<u64, mq_media::ProbeError>> {
            let len = self.0.len();
            Box::pin(async move { Ok(len) })
        }

        fn read_at(
            &self,
            offset: u64,
            len: u64,
        ) -> futures_util::future::BoxFuture<'_, Result<bytes::Bytes, mq_media::ProbeError>>
        {
            Box::pin(async move {
                use tokio::io::AsyncReadExt;
                let failed = |e: String| mq_media::ProbeError::Http(e);
                let mut range = self
                    .0
                    .range(offset, Some(offset.saturating_add(len)))
                    .await
                    .map_err(|e| failed(e.to_string()))?;
                let mut out = Vec::new();
                range
                    .read_to_end(&mut out)
                    .await
                    .map_err(|e| failed(e.to_string()))?;
                Ok(bytes::Bytes::from(out))
            })
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use crate::torrent_support as support;

        #[test]
        fn names_content_types() {
            assert_eq!(content_type("A/B.MKV"), "video/x-matroska");
            assert_eq!(content_type("x.iso"), "application/octet-stream");
        }

        /// A request that found its playback just before the lease went:
        /// its setup never runs, so the torrent is neither started nor
        /// given demand.
        #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
        async fn a_released_setup_never_starts_the_torrent() {
            let s = support::swarm(true).await;
            let t = s
                .leecher
                .add_magnet(&s.info_hash, &[], &[s.seeder_addr])
                .await
                .unwrap();
            let file = s.leecher.files(t).unwrap().len() - 1;
            let released = CancellationToken::new();
            released.cancel();
            let claim = s.leecher.claim(t, "default").unwrap();
            let response = serve(
                &claim,
                file,
                Some("bytes=0-"),
                false,
                released,
                Box::pin(async { Arc::from([]) }),
                Arc::default(),
            )
            .await;
            assert_eq!(response.status(), StatusCode::NOT_FOUND);
            let stats = s.leecher.stats(t).await.unwrap();
            assert_eq!((stats.readers, stats.pieces_total), (0, 0));
        }

        /// A release while a range's setup waits for the torrent's
        /// initialization ends the request at once and drops the range;
        /// initialization going on later brings no demand back.
        #[cfg(feature = "test-hooks")]
        #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
        async fn a_release_during_setup_ends_it() {
            let s = support::swarm(true).await;
            let t = s
                .leecher
                .add_magnet(&s.info_hash, &[], &[s.seeder_addr])
                .await
                .unwrap();
            let hint = mq_engine::FileHint::Name("movie.mkv".into());
            let file = s.leecher.select_file(t, "default", &hint).await.unwrap();
            let hold = mq_engine::test_hooks::hold_ranges(&s.leecher);
            let released = CancellationToken::new();
            let request = mq_rt::spawn({
                let claim = s.leecher.claim(t, "default").unwrap();
                let released = released.clone();
                async move {
                    let range = Some("bytes=0-");
                    let relabel: Relabel = Box::pin(async { Arc::from([]) });
                    serve(&claim, file, range, false, released, relabel)
                        .await
                        .status()
                }
            });
            let reached = mq_rt::timeout(Duration::from_secs(5), hold.reached()).await;
            assert!(reached.is_ok(), "the setup never reached the barrier");
            let readers = || async { s.leecher.stats(t).await.unwrap().readers };
            assert_eq!(readers().await, 1, "the range's demand is open");
            released.cancel();
            let ended = mq_rt::timeout(Duration::from_secs(1), request).await;
            let status = ended.expect("the setup outlived its release").unwrap();
            assert_eq!(status, StatusCode::NOT_FOUND);
            assert_eq!(readers().await, 0);
            hold.open();
            mq_rt::sleep(Duration::from_millis(300)).await;
            assert_eq!(readers().await, 0, "demand came back");
        }
    }
}

/// Serves a range from the playback's read-ahead cache, `relabel` applied.
#[cfg(not(target_arch = "wasm32"))]
async fn serve_http(
    source: Arc<ahead::Source>,
    range: Option<String>,
    head_only: bool,
    relabel: Relabel,
) -> Response {
    if source.passthrough() {
        return proxy_http(&source, range, head_only).await;
    }
    let first = range
        .as_deref()
        .and_then(|h| {
            h.trim()
                .strip_prefix("bytes=")?
                .split_once('-')?
                .0
                .trim()
                .parse()
                .ok()
        })
        .unwrap_or(0);
    let meta = match source.meta(first).await {
        Ok(meta) => meta,
        Err(ahead::Refusal::Passthrough) => {
            return proxy_http(&source, range, head_only).await;
        }
        Err(ahead::Refusal::Status(status, headers)) => {
            return faulted((status, headers), Some(status.as_u16()));
        }
        Err(ahead::Refusal::Blocked) => return StatusCode::BAD_GATEWAY.into_response(),
        Err(ahead::Refusal::Failed(_)) => return faulted(StatusCode::BAD_GATEWAY, None),
    };
    let mut out = meta.headers.clone();
    out.insert(header::ACCEPT_RANGES, HeaderValue::from_static("bytes"));
    allow_any_origin(&mut out);
    let (status, start, end) = match range_headers(range.as_deref(), meta.len, &mut out) {
        Some(span) => span,
        None => return (StatusCode::RANGE_NOT_SATISFIABLE, out).into_response(),
    };
    if head_only {
        return (status, out).into_response();
    }
    let body = async move {
        let relabel = relabel.await;
        stream::unfold(Some(start), move |pos| {
            let (source, relabel) = (source.clone(), relabel.clone());
            async move {
                let pos = pos.filter(|&p| p < end)?;
                match source.read(pos, end).await {
                    Ok(bytes) => {
                        let next = pos + bytes.len() as u64;
                        Some((Ok(relabelled(bytes, pos, &relabel)), Some(next)))
                    }
                    Err(e) => Some((Err(e), None)),
                }
            }
        })
    }
    .flatten_stream();
    (status, out, Body::from_stream(body)).into_response()
}

/// Plain proxy with Range passthrough, for origins that ignore ranges or
/// give no length.
#[cfg(not(target_arch = "wasm32"))]
async fn proxy_http(source: &ahead::Source, range: Option<String>, head_only: bool) -> Response {
    let released = source.released().clone();
    let (http, url) = (source.http(), source.url());
    proxy(
        http,
        url,
        source.options(),
        released,
        range,
        head_only,
        false,
    )
    .await
}

/// `url` through `http` with `Range` passed through, its body ending at
/// release. A redirect the client did not follow answers 502, and an error
/// status goes on with its `Content-Range` but without its body. HEAD makes
/// the same request and drops it after the headers. An `init` section of a
/// known length up to `INIT_MAX` is read whole and its `hev1` entries are
/// served as `hvc1` (`relabel_init`); any other body streams as it comes.
#[cfg(not(target_arch = "wasm32"))]
async fn proxy(
    http: &HttpClient,
    url: &str,
    opts: RequestOptions,
    released: CancellationToken,
    range: Option<String>,
    head_only: bool,
    init: bool,
) -> Response {
    let open = mq_rt::timeout(ahead::OPEN, http.stream(url, range, &opts));
    let mut upstream = match released.run_until_cancelled(open).await {
        None => return StatusCode::NOT_FOUND.into_response(),
        Some(Ok(Ok(response))) => response,
        Some(Ok(Err(e))) => {
            tracing::warn!("plain proxy upstream failed: {}", e.kind());
            return faulted(StatusCode::BAD_GATEWAY, error_status(&e));
        }
        Some(Err(_)) => {
            tracing::warn!("plain proxy upstream sent no answer in {:?}", ahead::OPEN);
            return faulted(StatusCode::BAD_GATEWAY, None);
        }
    };
    let status = StatusCode::from_u16(upstream.status).unwrap_or(StatusCode::BAD_GATEWAY);
    if status.is_redirection() {
        tracing::warn!("plain proxy upstream answered a redirect it could not follow");
        return StatusCode::BAD_GATEWAY.into_response();
    }
    if !status.is_success() {
        let mut out = HeaderMap::new();
        if let Some(value) = upstream.headers.get(header::CONTENT_RANGE) {
            out.insert(header::CONTENT_RANGE, value.clone());
        }
        return faulted((status, out), Some(status.as_u16()));
    }
    let mut out = HeaderMap::new();
    for name in PASSTHROUGH {
        if let Some(value) = upstream.headers.get(&name) {
            out.insert(name, value.clone());
        }
    }
    out.entry(header::ACCEPT_RANGES)
        .or_insert(HeaderValue::from_static("bytes"));
    allow_any_origin(&mut out);
    if head_only {
        return (status, out).into_response();
    }
    let len = upstream.headers.get(header::CONTENT_LENGTH);
    let len = len.and_then(|v| v.to_str().ok()?.parse::<usize>().ok());
    if init && len.is_some_and(|len| len <= INIT_MAX) {
        let mut body = Vec::new();
        let read = async {
            while let Some(chunk) = upstream.next_chunk().await {
                body.extend_from_slice(&chunk?);
                if body.len() > INIT_MAX {
                    return Err(HttpError::TooLarge { limit: INIT_MAX });
                }
            }
            Ok(())
        };
        return match released.run_until_cancelled(read).await {
            None => StatusCode::NOT_FOUND.into_response(),
            Some(Ok(())) => {
                let body = relabel_init(Bytes::from(body), &released).await;
                (status, out, body).into_response()
            }
            Some(Err(e)) => {
                tracing::warn!("init upstream failed: {}", e.kind());
                faulted(StatusCode::BAD_GATEWAY, error_status(&e))
            }
        };
    }
    let chunks = stream::unfold(upstream, |mut upstream| async move {
        let chunk = upstream.next_chunk().await?;
        Some((chunk.map_err(std::io::Error::other), upstream))
    });
    (status, out, pumped(chunks, released)).into_response()
}

/// A playback of a local file, for unit tests.
#[cfg(test)]
pub(crate) fn bare_playback() -> Arc<Playback> {
    Arc::new(Playback {
        body: Content::File(Arc::new(file::LocalFile {
            path: "v.mkv".into(),
            name: "v.mkv".into(),
            len: 1,
            held: None,
        })),
        released: CancellationToken::new(),
        subtitles: Mutex::default(),
        trouble: Mutex::default(),
        timing: AutoTiming::default(),
        #[cfg(not(target_arch = "wasm32"))]
        streamed: Default::default(),
        relabel: Default::default(),
        fault: Mutex::default(),
        waits: Arc::default(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The reference's starts inside `observed`, as streamed blocks give.
    fn streamed_partial(reference: &[u32], observed: &[(u32, u32)]) -> Partial {
        let starts = reference
            .iter()
            .copied()
            .filter(|&t| observed.iter().any(|&(a, b)| (a..b).contains(&t)))
            .collect();
        Partial {
            starts: Arc::new(starts),
            observed: Arc::new(observed.to_vec()),
            complete: false,
            source: PartialSource::Streamed,
            shadow: false,
        }
    }

    /// Code review r1: a commit holds its source past its limits only
    /// while its line is followed and shown. A withdraw lets go, and so
    /// does a line the viewer left, so the source can give up for the next
    /// line and audio can take over.
    #[tokio::test]
    async fn a_commit_holds_its_source_only_while_its_line_stands_and_shows() {
        const MIN: u32 = 60_000;
        let (mut t, mut x, mut reference) = (30_000u32, 3u32, Vec::new());
        while t < 60 * MIN {
            reference.push(t);
            x = x.wrapping_mul(1_103_515_245).wrapping_add(12_345);
            t += 2_000 + (x >> 8) % 4_000;
        }
        // 2.4 s early, and 40 s further early past a cut at 25 minutes.
        let starts = reference
            .iter()
            .map(|&t| t - 2_400)
            .filter_map(|t| match t {
                t if t < 25 * MIN => Some(t),
                t if t < 25 * MIN + 40_000 => None,
                t => Some(t - 40_000),
            })
            .collect();
        let line = Line {
            track: "a".into(),
            starts,
            spans: Vec::new(),
            spoken: Vec::new(),
            chosen_ms: 0,
        };
        let playback = bare_playback();
        let weak = Arc::downgrade(&playback);
        let early = [(0, 6 * MIN), (12 * MIN, 18 * MIN)];
        let (feed, partial) = tokio::sync::watch::channel(streamed_partial(&reference, &early));
        let (_chain, mut moves) = tokio::sync::watch::channel(Reference::Pending);
        let grow = async {
            while !playback.timing.watching() {
                tokio::task::yield_now().await;
            }
            *lock(&playback.timing.shown) = Some(Arc::new(|_| false));
            assert!(!playback.timing.watching(), "a line the viewer left");
            *lock(&playback.timing.shown) = None;
            assert!(playback.timing.watching(), "committed and shown");
            // The player plays on (a withdraw of a line that was shown
            // waits for a gap, which needs a playhead).
            playback
                .timing
                .playhead
                .send_replace(Some(Playhead::next(None, 5_000, true, None)));
            let later = [(0, 6 * MIN), (12 * MIN, 18 * MIN), (30 * MIN, 36 * MIN)];
            feed.send_replace(streamed_partial(&reference, &later));
        };
        let (followed, ()) = tokio::join!(observe(&weak, &line, partial, &mut moves), grow);
        assert!(matches!(followed, Followed::Done));
        assert!(!playback.timing.watching(), "withdrawn");
    }

    /// A dense dialogue file: a line every 2 to 6 s, 1.2 s long, the film's
    /// own lines shifted 1.95 s late (the web e2e's fixture). Under the
    /// file's own times and under the fix, the widest stretch with no cue
    /// is 2.85 s, so the strict 4 s gap never opens.
    fn dense() -> (Vec<u32>, Line) {
        let (mut t, mut x, mut reference) = (2_000u32, 7u32, Vec::new());
        while t < 1_790_000 {
            reference.push(t);
            x = x.wrapping_mul(1_103_515_245).wrapping_add(12_345);
            t += 2_000 + (x >> 8) % 4_000;
        }
        let starts: Vec<u32> = reference.iter().map(|&t| t + 1_950).collect();
        let spans = starts.iter().map(|&t| (t, t + 1_200)).collect();
        let line = Line {
            track: "late".into(),
            starts,
            spans,
            spoken: Vec::new(),
            chosen_ms: 0,
        };
        (reference, line)
    }

    /// What a test waits for a timing at most: far more than any of them takes.
    const WAIT: Duration = Duration::from_secs(60);

    /// The timings reported, each with the film position it came at.
    type Fixes = Vec<(i64, Option<Timing>)>;

    /// Follows `line` against `reference` while the player plays on from
    /// `from_ms` at one film second per second, until the first timing goes
    /// out or `wait` is over: the timings reported, each with the film position it came at, and the
    /// position at which the fix began to wait for its gap (none when it
    /// did not).
    async fn played_from(
        reference: Vec<u32>,
        line: Line,
        from_ms: i64,
        wait: Duration,
    ) -> (Fixes, Option<i64>) {
        let playback = bare_playback();
        let heard: Arc<Mutex<Fixes>> = Arc::default();
        let waiting: Arc<Mutex<Option<i64>>> = Arc::default();
        let clock = tokio::time::Instant::now();
        let now = move || from_ms + clock.elapsed().as_millis() as i64;
        let log = heard.clone();
        let first = Arc::new(tokio::sync::Notify::new());
        let told = first.clone();
        *lock(&playback.timing.report) = Some(Arc::new(move |_: &str, timing| {
            lock(&log).push((now(), timing));
            told.notify_one();
        }));
        let staged = waiting.clone();
        *lock(&playback.timing.stage) = Some(Arc::new(move |_: &str| {
            *lock(&staged) = Some(now());
        }));
        // One report: the rate is a player's usual 1 from then on.
        playback.timing.playhead.send_replace(Some(Playhead::next(
            None,
            from_ms as u64,
            true,
            None,
        )));
        let (_keep, watch) = tokio::sync::watch::channel(Reference::Ready(Arc::new(
            Anchor::new(reference).with_source("hash"),
        )));
        let weak = Arc::downgrade(&playback);
        tokio::select! {
            () = follow(&weak, watch, &line) => {}
            () = first.notified() => {}
            () = tokio::time::sleep(wait) => {}
        }
        let (fixes, began) = (lock(&heard).clone(), *lock(&waiting));
        (fixes, began)
    }

    /// Whether a cue of `spans` is drawn at `at` under a shift of `offset`.
    fn drawn_at(spans: &[(u32, u32)], at: i64, offset: i64) -> bool {
        spans
            .iter()
            .any(|&(a, b)| i64::from(a) + offset <= at && at < i64::from(b) + offset)
    }

    /// Review r5 (R5-1): dense dialogue never has the strict 4 s gap, and v1
    /// applied the fix at once, so after the patience of play (30 s, 5 s in
    /// these tests) without one the fix goes out at the first moment no cue
    /// is drawn, under the file's own times or the fix, never inside a cue.
    #[tokio::test]
    async fn dense_dialogue_gets_its_fix_after_the_patience_between_cues() {
        let patience = GAP_PATIENCE.as_millis() as i64;
        let (reference, line) = dense();
        let spans = line.spans.clone();
        let (heard, began) = played_from(reference, line, 10_000, WAIT).await;
        let began = began.expect("the fix waited for its gap");
        let [(at, Some(timing))] = heard[..] else {
            panic!("one fix: {heard:?}");
        };
        assert_eq!((timing.ratio, timing.offset_ms), (1.0, -1_950));
        assert!(at >= began + patience, "not before the patience: {at}");
        assert!(
            at <= began + patience + 4_000,
            "at the next moment between cues: {at} (waiting from {began})"
        );
        assert!(
            !drawn_at(&spans, at, 0),
            "not inside a cue as it is drawn now: {at}"
        );
        assert!(
            !drawn_at(&spans, at, -1_950),
            "nor inside one as it will be: {at}"
        );
    }

    /// Review r5 (R5-1): a line none of whose cues was drawn since it was
    /// chosen has nothing on screen to jump: a fix before its first cue, or
    /// for a subtitle picked in a stretch with no cue, applies at once.
    #[tokio::test]
    async fn a_line_with_no_cue_drawn_yet_gets_its_fix_at_once() {
        // The first cue is drawn from 3.95 s; the fix comes at 1 s.
        let (reference, line) = dense();
        let (heard, began) = played_from(reference, line, 1_000, WAIT).await;
        assert_eq!(heard.len(), 1, "{heard:?}");
        assert_eq!(began, None, "it did not wait for a gap");
        // Picked at 60 s, in a stretch with no cue under the file's own
        // times: chosen there, nothing is drawn after it.
        let (reference, mut line) = dense();
        let quiet = (50_000..70_000)
            .step_by(100)
            .find(|&at| !(at..at + 2_500).any(|t| drawn_at(&line.spans, t, 0)))
            .expect("a stretch of 2.5 s with no cue");
        line.chosen_ms = quiet;
        let (heard, began) = played_from(reference, line, quiet, WAIT).await;
        assert_eq!(heard.len(), 1, "{heard:?}");
        assert_eq!(began, None, "it did not wait for a gap");
    }

    /// Review r5 (R5-1): a line on screen still waits for the 4 s gap while
    /// there is one to come: the dialogue stops after the cue the player
    /// is in, and the fix goes out once the stretch with no cue is 4 s wide
    /// around the player, which is before the patience is over.
    #[tokio::test]
    async fn a_line_on_screen_still_waits_for_the_gap() {
        let (reference, mut line) = dense();
        let cue = line.spans.iter().find(|s| s.0 > 20_000).copied().unwrap();
        line.spans.retain(|s| s.0 <= cue.0);
        let spans = line.spans.clone();
        let from = i64::from(cue.0) + 500;
        let (heard, began) = played_from(reference, line, from, WAIT).await;
        let began = began.expect("the fix waited for its gap");
        let [(at, Some(_))] = heard[..] else {
            panic!("one fix: {heard:?}");
        };
        let patience = GAP_PATIENCE.as_millis() as i64;
        assert!(
            at >= i64::from(cue.1) + GAP_BEFORE_MS,
            "not inside the cue's margin: {at}"
        );
        assert!(
            at < began + patience,
            "before the patience: {at} (waiting from {began})"
        );
        for offset in [0, -1_950] {
            let near = |t: i64| drawn_at(&spans, t, offset);
            assert!(
                !(at - GAP_BEFORE_MS..at + GAP_AFTER_MS)
                    .step_by(50)
                    .any(near),
                "a cue within the gap's margins under {offset}: {at}"
            );
        }
    }

    /// A scorer run in flight while `apply` takes the op `during`: what
    /// `score_heard` gives back, and how many runs it took.
    async fn score_across(op: speech::Op) -> (Option<u32>, u32) {
        let playback = bare_playback();
        let weak = Arc::downgrade(&playback);
        playback.timing.audio.apply(&speech::Op::Reset {
            generation: 1,
            track: "en".into(),
        });
        let (started, running) = std::sync::mpsc::channel();
        let (go, gate) = std::sync::mpsc::channel::<()>();
        let (runs, gate) = (Arc::new(AtomicU64::new(0)), Arc::new(Mutex::new(gate)));
        let counted = runs.clone();
        let score = move |_: &audio::Heard, _: Option<f64>| {
            let run = counted.fetch_add(1, Ordering::Relaxed) as u32 + 1;
            if run == 1 {
                started.send(()).unwrap();
                lock(&gate).recv().unwrap();
            }
            run
        };
        let during = async {
            while running.try_recv().is_err() {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
            playback.timing.audio.apply(&op);
            go.send(()).unwrap();
        };
        let (scored, ()) = tokio::join!(score_heard(&weak, score), during);
        (scored, runs.load(Ordering::Relaxed) as u32)
    }

    /// Decision 11: a new `gen` while the scorer runs starts that run over
    /// on the new data at once, rather than at the next growth step; a new
    /// track cancels it.
    #[tokio::test]
    async fn a_new_gen_restarts_a_scorer_run_in_flight_and_a_new_track_cancels_it() {
        let new_gen = speech::Op::Reset {
            generation: 2,
            track: "en".into(),
        };
        assert_eq!(score_across(new_gen).await, (Some(2), 2), "restarted");
        let same = speech::Op::Reset {
            generation: 1,
            track: "en".into(),
        };
        assert_eq!(score_across(same).await, (Some(1), 1), "same epoch");
        let track = speech::Op::Reset {
            generation: 2,
            track: "de".into(),
        };
        assert_eq!(score_across(track).await, (None, 1), "cancelled");
    }

    /// One second of a film's audio from `at_ms`: `line` at each onset, a
    /// quiet tone earshot does not call speech between them.
    fn film_second(line: &[i16], onsets: &[u32], at_ms: u64) -> Vec<i16> {
        (0..16_000u64)
            .map(|j| {
                let n = at_ms * 16 + j;
                let i = onsets.partition_point(|&t| u64::from(t) * 16 <= n);
                let into = i
                    .checked_sub(1)
                    .map(|i| n - u64::from(onsets[i]) * 16)
                    .filter(|&k| k < line.len() as u64);
                match into {
                    Some(k) => line[k as usize],
                    None => ((n as f64 * 0.07).sin() * 300.0) as i16,
                }
            })
            .collect()
    }

    /// Decision 11: another audio track starts the line's evaluations over.
    /// A fix on the new track takes two evaluations of its own speech, even
    /// when its first one agrees with the last one heard on the old track.
    #[tokio::test]
    async fn a_new_audio_track_starts_the_lines_evaluations_over() {
        let line_pcm: Vec<i16> = std::fs::read(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/fixtures/spoken-line.pcm"
        ))
        .unwrap()
        .as_chunks::<2>()
        .0
        .iter()
        .map(|&b| i16::from_le_bytes(b))
        .collect();
        let (mut t, mut x, mut onsets) = (3_000u32, 11u32, Vec::new());
        while t < 1_790_000 {
            onsets.push(t);
            x = x.wrapping_mul(1_103_515_245).wrapping_add(12_345);
            t += 4_000 + (x >> 8) % 4_000;
        }
        let line = Line {
            track: "a".into(),
            starts: Vec::new(),
            spans: Vec::new(),
            spoken: onsets.iter().map(|&t| (t + 3_000, t + 5_000)).collect(),
            chosen_ms: 0,
        };
        let playback = bare_playback();
        let weak = Arc::downgrade(&playback);
        let fixes = Arc::new(AtomicU64::new(0));
        let counted = fixes.clone();
        *lock(&playback.timing.count) = Some(Arc::new(move |what: &str| {
            if what == "fixed (audio shadow)" {
                counted.fetch_add(1, Ordering::Relaxed);
            }
        }));
        let feed = |generation: u64, track: &str, seconds: std::ops::Range<u64>| {
            let track = track.to_owned();
            for k in seconds {
                playback.timing.audio.apply(&speech::Op::Chunk {
                    generation,
                    track: track.clone(),
                    at_ms: k * 1_000,
                    pcm: film_second(&line_pcm, &onsets, k * 1_000),
                });
            }
        };
        let partial = playback.timing.audio.tx.subscribe();
        let (_chain, mut moves) = tokio::sync::watch::channel(Reference::Pending);
        let fixed = |n| fixes.load(Ordering::Relaxed) == n;
        let reached = AtomicBool::new(false);
        let play = async {
            // The first track, a minute at a time, until it commits.
            let mut heard = 0;
            while !fixed(1) {
                assert!(heard < 1_140, "the first track never commits");
                feed(1, "en", heard..heard + 60);
                heard += 60;
                tokio::time::sleep(Duration::from_millis(300)).await;
            }
            // Another track, 90 s past it in one go: its first evaluation
            // has ten cues more than the old track's last.
            playback.timing.audio.apply(&speech::Op::Reset {
                generation: 2,
                track: "de".into(),
            });
            feed(2, "de", 0..heard + 90);
            tokio::time::sleep(Duration::from_secs(3)).await;
            assert!(fixed(1), "one evaluation of the new track commits nothing");
            feed(2, "de", heard + 90..heard + 180);
            for _ in 0..100 {
                if fixed(2) {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
            assert!(fixed(2), "its second evaluation commits");
            // Code review r2: back on the first track, a shadow fix there is
            // not counted again in this play.
            playback.timing.audio.apply(&speech::Op::Reset {
                generation: 3,
                track: "en".into(),
            });
            feed(3, "en", 0..heard + 180);
            tokio::time::sleep(Duration::from_secs(3)).await;
            feed(3, "en", heard + 180..heard + 270);
            tokio::time::sleep(Duration::from_secs(3)).await;
            assert!(fixed(2), "one shadow fix per track and play");
            // Decision 3: playing time after that commit ends the line,
            // which proves the commit was made. A report that comes while
            // a scorer run still holds the line is folded into the next one
            // (a watch keeps the latest), so the play goes on until it ends.
            reached.store(true, Ordering::Relaxed);
            for _ in 0..120 {
                play_for(&playback, 1).await;
            }
        };
        let watched = async {
            tokio::select! {
                followed = observe(&weak, &line, partial, &mut moves) => Some(followed),
                () = play => None,
            }
        };
        // Only a guard against a hang: the scorer runs of a debug build on a
        // loaded machine take minutes.
        let followed = tokio::time::timeout(Duration::from_secs(900), watched)
            .await
            .expect("the line is stuck");
        assert!(
            reached.load(Ordering::Relaxed),
            "the line ended before its commit"
        );
        assert!(
            matches!(followed, Some(Followed::Done)),
            "the post-commit watch ends"
        );
    }

    /// Progress reports of `minutes` of play, 5 s apart, each one seen by
    /// the line before the next.
    async fn play_for(playback: &Playback, minutes: u64) {
        let t0 = playback
            .timing
            .playhead
            .borrow()
            .map_or_else(mq_rt::Instant::now, |h| h.at);
        for k in 1..=minutes * 12 {
            let head = Playhead {
                pos_ms: k * 5_000,
                playing: true,
                at: t0 + Duration::from_secs(k * 5),
                rate: Some(1.0),
                stepped: None,
            };
            playback.timing.playhead.send_replace(Some(head));
            // The line runs on another worker: give it the moment to read
            // this report before the next replaces it.
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
    }

    /// A line on the audio source of a bare playback, with what it tells
    /// the app about listening and the verdicts it counts.
    struct Listening {
        playback: Arc<Playback>,
        heard: Arc<Mutex<Vec<bool>>>,
        counts: Arc<Mutex<Vec<String>>>,
    }

    fn listening() -> Listening {
        let playback = bare_playback();
        let heard = Arc::new(Mutex::new(Vec::new()));
        let told = heard.clone();
        *lock(&playback.timing.audio.listen) = Some(Arc::new(move |_: &str, on| {
            lock(&told).push(on);
        }));
        let counts = Arc::new(Mutex::new(Vec::new()));
        let counted = counts.clone();
        *lock(&playback.timing.count) = Some(Arc::new(move |what: &str| {
            lock(&counted).push(what.to_owned());
        }));
        Listening {
            playback,
            heard,
            counts,
        }
    }

    impl Listening {
        fn on(&self) -> Option<bool> {
            lock(&self.heard).last().copied()
        }

        fn tone(&self, generation: u64, track: &str, seconds: std::ops::Range<u64>) {
            for k in seconds {
                self.playback.timing.audio.apply(&speech::Op::Chunk {
                    generation,
                    track: track.into(),
                    at_ms: k * 1_000,
                    pcm: (0..16_000).map(|i| ((i % 40) - 20) * 300).collect(),
                });
            }
        }

        fn unavailable(&self, generation: u64, track: &str) {
            self.playback.timing.audio.apply(&speech::Op::Unavailable {
                generation,
                track: track.into(),
                why: speech::Unavailable::Passthrough,
            });
        }

        /// What an app does: speech goes out only while the line listens.
        fn app_tone(&self, generation: u64, track: &str, seconds: std::ops::Range<u64>) {
            if self.on() == Some(true) {
                self.tone(generation, track, seconds);
            }
        }

        fn app_unavailable(&self, generation: u64, track: &str) {
            if self.on() == Some(true) {
                self.unavailable(generation, track);
            }
        }

        /// Lets the line run until `done` holds, for at most 5 s.
        async fn until(&self, done: impl Fn(&Self) -> bool) {
            for _ in 0..500 {
                if done(self) {
                    return;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        }
    }

    fn audio_line() -> Line {
        Line {
            track: "u".into(),
            starts: Vec::new(),
            spans: Vec::new(),
            spoken: Vec::new(),
            chosen_ms: 0,
        }
    }

    /// Code review r2 (W2): `unavailable` stops only its own track and
    /// only from its own `gen`: a stale one changes nothing, and a later
    /// track that taps starts the source again (the line never stopped
    /// listening: `the_line_keeps_listening_through_tracks_that_cannot_tap`).
    #[tokio::test]
    async fn unavailable_stops_its_own_track_and_a_tapped_track_listens_again() {
        let l = listening();
        let weak = Arc::downgrade(&l.playback);
        let line = audio_line();
        let partial = l.playback.timing.audio.tx.subscribe();
        let (_chain, mut moves) = tokio::sync::watch::channel(Reference::Pending);
        let play = async {
            l.tone(2, "en", 0..3);
            l.until(|l| l.on() == Some(true)).await;
            l.unavailable(1, "en");
            tokio::time::sleep(Duration::from_millis(200)).await;
            assert_eq!(l.on(), Some(true), "a stale unavailable");
            l.unavailable(2, "en");
            tokio::time::sleep(Duration::from_millis(200)).await;
            assert_eq!(
                heard_state(&weak).map(|s| s.1),
                Some(true),
                "its own track stops"
            );
            assert_eq!(
                l.on(),
                Some(true),
                "the app is still asked, for the next track"
            );
            l.tone(3, "de", 0..3);
            tokio::time::sleep(Duration::from_millis(200)).await;
            assert_eq!(
                heard_state(&weak).map(|s| s.1),
                Some(false),
                "a track that taps starts it again"
            );
            assert_eq!(*lock(&l.heard), [true]);
        };
        tokio::select! {
            _ = observe(&weak, &line, partial, &mut moves) => panic!("the line stopped following"),
            () = play => {}
        }
    }

    /// Code review r3, as an app plays it: speech ops go
    /// out only while the core says `listen`. A track that cannot tap, or
    /// two in a row, keeps `listen` on, so the next track's chunks arrive
    /// and the line times that track.
    #[tokio::test]
    async fn the_line_keeps_listening_through_tracks_that_cannot_tap() {
        let l = listening();
        let weak = Arc::downgrade(&l.playback);
        let line = audio_line();
        let partial = l.playback.timing.audio.tx.subscribe();
        let (_chain, mut moves) = tokio::sync::watch::channel(Reference::Pending);
        let rest = || tokio::time::sleep(Duration::from_millis(200));
        let play = async {
            l.until(|l| l.on() == Some(true)).await;
            l.app_unavailable(1, "ac3");
            rest().await;
            l.app_unavailable(2, "dts");
            rest().await;
            assert_eq!(*lock(&l.heard), [true], "listen stays on");
            l.app_tone(3, "aac", 0..5);
            rest().await;
            assert_eq!(*lock(&l.heard), [true], "and the tapped track is heard");
            assert!(l.playback.timing.audio.tx.borrow().observed_ms() > 0);
        };
        tokio::select! {
            _ = observe(&weak, &line, partial, &mut moves) => panic!("the line stopped following"),
            () = play => {}
        }
    }

    /// Code review r4 (G4): a track that taps after more than ten playing
    /// minutes of one that could not starts its own clocks: its reset (before
    /// its first chunk, nothing observed yet) must not read as ten silent
    /// minutes and end the line.
    #[tokio::test]
    async fn a_track_that_taps_after_a_long_untapped_one_has_its_own_clock() {
        let l = listening();
        let weak = Arc::downgrade(&l.playback);
        let line = audio_line();
        let partial = l.playback.timing.audio.tx.subscribe();
        let (_chain, mut moves) = tokio::sync::watch::channel(Reference::Pending);
        let rest = || tokio::time::sleep(Duration::from_millis(200));
        let play = async {
            l.until(|l| l.on() == Some(true)).await;
            l.app_unavailable(1, "ac3");
            rest().await;
            play_for(&l.playback, 11).await;
            l.playback.timing.audio.apply(&speech::Op::Reset {
                generation: 2,
                track: "aac".into(),
            });
            rest().await;
            assert_eq!(*lock(&l.heard), [true], "listen stays on");
            l.app_tone(2, "aac", 0..12);
            rest().await;
            assert!(l.playback.timing.audio.tx.borrow().observed_ms() > 0);
        };
        let log = logged(async {
            tokio::select! {
                _ = observe(&weak, &line, partial, &mut moves) => panic!("the line stopped following"),
                () = play => {}
            }
        })
        .await;
        assert!(!log.contains("subtitle timing: unsure"), "{log}");
    }

    /// Code review r4 (G5): audio heard on a track that said it cannot tap
    /// overrides the older `unavailable` (an app may say it late, or for a
    /// track it then taps): the line hears it.
    #[tokio::test]
    async fn audio_on_a_stopped_track_starts_the_source_again() {
        let l = listening();
        let weak = Arc::downgrade(&l.playback);
        let line = audio_line();
        let partial = l.playback.timing.audio.tx.subscribe();
        let (_chain, mut moves) = tokio::sync::watch::channel(Reference::Pending);
        let rest = || tokio::time::sleep(Duration::from_millis(200));
        let play = async {
            l.until(|l| l.on() == Some(true)).await;
            l.app_unavailable(1, "aac");
            rest().await;
            assert_eq!(heard_state(&weak).map(|s| s.1), Some(true), "stopped");
            l.app_tone(1, "aac", 0..5);
            rest().await;
            assert_eq!(heard_state(&weak).map(|s| s.1), Some(false), "heard again");
            assert!(l.playback.timing.audio.tx.borrow().observed_ms() > 0);
            assert_eq!(*lock(&l.heard), [true]);
        };
        tokio::select! {
            _ = observe(&weak, &line, partial, &mut moves) => panic!("the line stopped following"),
            () = play => {}
        }
    }

    /// The log lines a `body` writes through `tracing`, on this thread.
    async fn logged(body: impl Future<Output = ()>) -> String {
        #[derive(Clone, Default)]
        struct Log(Arc<Mutex<Vec<u8>>>);
        impl std::io::Write for Log {
            fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
                lock(&self.0).extend_from_slice(b);
                Ok(b.len())
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }
        impl<'a> tracing_subscriber::fmt::MakeWriter<'a> for Log {
            type Writer = Log;
            fn make_writer(&'a self) -> Log {
                self.clone()
            }
        }
        let log = Log::default();
        let _set = tracing::subscriber::set_default(
            tracing_subscriber::fmt().with_writer(log.clone()).finish(),
        );
        body.await;
        String::from_utf8_lossy(&lock(&log.0)).into_owned()
    }

    /// Code review r3: ten playing minutes of all-zero
    /// chunks (a muted player) log `audio unavailable (muted)`; ten with no
    /// chunk at all stay `audio unavailable`.
    #[tokio::test]
    async fn a_muted_tap_says_muted() {
        for (muted, want) in [
            (true, "audio unavailable (muted)"),
            (false, "audio unavailable"),
        ] {
            let l = listening();
            let weak = Arc::downgrade(&l.playback);
            let line = audio_line();
            let partial = l.playback.timing.audio.tx.subscribe();
            let (_chain, mut moves) = tokio::sync::watch::channel(Reference::Pending);
            let play = async {
                if muted {
                    for k in 0..5 {
                        l.playback.timing.audio.apply(&speech::Op::Chunk {
                            generation: 1,
                            track: "en".into(),
                            at_ms: k * 1_000,
                            pcm: vec![0; 16_000],
                        });
                    }
                }
                l.until(|l| l.on() == Some(true)).await;
                play_for(&l.playback, 11).await;
                l.until(|l| l.on() == Some(false)).await;
            };
            let log = logged(async {
                tokio::select! {
                    _ = observe(&weak, &line, partial, &mut moves) => panic!("the line stopped following"),
                    () = play => {}
                }
            })
            .await;
            let said: Vec<&str> = log
                .lines()
                .filter(|l| l.contains("audio unavailable"))
                .collect();
            assert_eq!(said.len(), 1, "{log}");
            assert!(said[0].ends_with(want), "{want}: {log}");
        }
    }

    /// Code review r2 (W1), decision 3: 10 playing minutes with nothing
    /// observed (no chunk, or a muted player's zeros) is `audio
    /// unavailable`, and 40 playing minutes without a commit end
    /// acquisition; either way the app stops listening.
    #[tokio::test]
    async fn audio_gives_up_after_its_playing_time_limits() {
        for (heard, limit) in [(false, 10), (true, 40)] {
            let l = listening();
            let weak = Arc::downgrade(&l.playback);
            let line = audio_line();
            let partial = l.playback.timing.audio.tx.subscribe();
            let (_chain, mut moves) = tokio::sync::watch::channel(Reference::Pending);
            let play = async {
                if heard {
                    l.tone(1, "en", 0..30);
                }
                l.until(|l| l.on() == Some(true)).await;
                play_for(&l.playback, limit - 1).await;
                assert_eq!(l.on(), Some(true), "{limit} min: still listening");
                play_for(&l.playback, 2).await;
                l.until(|l| l.on() == Some(false)).await;
                assert_eq!(l.on(), Some(false), "{limit} min: stopped");
                assert_eq!(*lock(&l.counts), ["unsure (audio shadow)"]);
            };
            tokio::select! {
                _ = observe(&weak, &line, partial, &mut moves) => panic!("the line stopped following"),
                () = play => {}
            }
        }
    }

    /// Code review r2 (S2): the audio reference is sent again when the
    /// observed time falls, as a jump that erases an epoch makes it, and
    /// not only once it passes its old high again.
    #[test]
    fn the_audio_reference_follows_a_shrinking_timeline() {
        let l = listening();
        let rx = l.playback.timing.audio.tx.subscribe();
        l.tone(1, "en", 0..25);
        let observed = || rx.borrow().observed_ms();
        assert!(observed() >= 19_000, "{}", observed());
        // 3 s past where the gen's samples are: the epoch is unobserved.
        l.playback.timing.audio.apply(&speech::Op::Chunk {
            generation: 1,
            track: "en".into(),
            at_ms: 28_000,
            pcm: vec![300; 16_000],
        });
        assert_eq!(observed(), 0);
    }

    /// A 10 s skip the runtime still calls playing is a seek: no rate is
    /// taken from it, so the estimate never runs ahead into a gap the
    /// player is not in; the next steady step gives the rate back.
    #[test]
    fn a_short_skip_while_playing_is_never_taken_as_a_rate() {
        let t0 = mq_rt::Instant::now();
        let s = |n: u64| t0 + Duration::from_secs(n);
        let head = Playhead::next_at(None, 60_000, true, None, s(0));
        let head = Playhead::next_at(Some(head), 62_000, true, None, s(2));
        assert_eq!(head.estimate_at(s(3)), Some(63_000));
        let skipped = Playhead::next_at(Some(head), 74_000, true, None, s(4));
        assert_eq!(skipped.estimate_at(s(5)), None, "{skipped:?}");
        let steady = Playhead::next_at(Some(skipped), 76_000, true, None, s(6));
        assert_eq!(steady.estimate_at(s(7)), Some(77_000));
        // A change of speed costs one report, then holds.
        let faster = Playhead::next_at(Some(steady), 80_000, true, None, s(8));
        assert_eq!(faster.estimate_at(s(9)), None);
        let faster = Playhead::next_at(Some(faster), 84_000, true, None, s(10));
        assert_eq!(faster.estimate_at(s(11)), Some(86_000));
        // Paused, then resumed: a player's usual rate at once.
        let paused = Playhead::next_at(Some(faster), 84_000, false, None, s(12));
        assert_eq!(paused.estimate_at(s(13)), None);
        let resumed = Playhead::next_at(Some(paused), 84_000, true, None, s(20));
        assert_eq!(resumed.estimate_at(s(21)), Some(85_000));
    }

    /// Code review r2: a skip right after a skip gives no rate (a viewer
    /// pressing +10 s every 4 s is no 3.5x play); two steps in a row at one
    /// rate give it back.
    #[test]
    fn a_skip_after_a_skip_gives_no_rate() {
        let t0 = mq_rt::Instant::now();
        let s = |n: u64| t0 + Duration::from_secs(n);
        let head = Playhead::next_at(None, 60_000, true, None, s(0));
        let head = Playhead::next_at(Some(head), 62_000, true, None, s(2));
        let skipped = Playhead::next_at(Some(head), 74_000, true, None, s(4));
        let again = Playhead::next_at(Some(skipped), 88_000, true, None, s(8));
        assert_eq!(again.estimate_at(s(9)), None, "{again:?}");
        let third = Playhead::next_at(Some(again), 96_000, true, None, s(12));
        assert_eq!(third.estimate_at(s(13)), None, "2x after 3.5x");
        let agrees = Playhead::next_at(Some(third), 104_000, true, None, s(16));
        assert_eq!(agrees.estimate_at(s(17)), Some(106_000));
    }

    /// Code review r2: the rate the player reports is the playhead's rate,
    /// after a pause and at 4x, where 5 s reports step 20 s on.
    #[test]
    fn a_reported_rate_is_the_playheads_rate() {
        let t0 = mq_rt::Instant::now();
        let s = |n: u64| t0 + Duration::from_secs(n);
        let paused = Playhead::next_at(None, 60_000, false, Some(2.0), s(0));
        let resumed = Playhead::next_at(Some(paused), 60_000, true, Some(2.0), s(1));
        assert_eq!(resumed.estimate_at(s(3)), Some(64_000));
        let fast = Playhead::next_at(Some(resumed), 60_000, true, Some(4.0), s(4));
        let fast = Playhead::next_at(Some(fast), 80_000, true, Some(4.0), s(9));
        assert_eq!(fast.estimate_at(s(10)), Some(84_000));
        // A rate no player plays at says nothing.
        let odd = Playhead::next_at(None, 60_000, true, Some(40.0), s(0));
        assert_eq!(odd.estimate_at(s(1)), Some(61_000));
    }

    /// A file whose `hev1` type sits at offset 10, served in every split:
    /// each piece gets the part of `hvc1` that falls in it.
    #[test]
    fn a_relabel_lands_in_whatever_part_of_it_a_chunk_holds() {
        let file: Vec<u8> = [&[7u8; 10][..], b"hev1", &[9u8; 10]].concat();
        let mut want = file.clone();
        want[10..14].copy_from_slice(b"hvc1");
        let relabel = [(10u64, *b"hvc1")];
        for cut in 0..=file.len() {
            for second in cut..=file.len() {
                let mut served = Vec::new();
                for (from, to) in [(0, cut), (cut, second), (second, file.len())] {
                    let mut chunk = file[from..to].to_vec();
                    relabel_chunk(&mut chunk, from as u64, &relabel);
                    served.extend(chunk);
                }
                assert_eq!(served, want, "cuts at {cut} and {second}");
            }
        }
        let untouched = Bytes::from_static(b"abcdef");
        let same = relabelled(untouched.clone(), 100, &relabel);
        assert_eq!(
            same.as_ptr(),
            untouched.as_ptr(),
            "no copy without a relabel"
        );
        assert_eq!(
            &relabelled(Bytes::from_static(b"hev1"), 10, &relabel)[..],
            b"hvc1"
        );
        assert_eq!(
            &relabelled(Bytes::from_static(b"v1xx"), 12, &relabel)[..],
            b"c1xx"
        );
    }

    /// Plans/pace-at-ready.md v2: a player read pending `SLOW` starves the
    /// playback, and so does one that ended having waited that long, within
    /// `STARVED_FRESH`; a fast read does not, and an old slow one is let go.
    /// A read dropped mid-wait (the player gave the request up) stamps too.
    #[cfg(feature = "torrent")]
    #[test]
    fn a_player_read_that_waited_starves_the_playback() {
        let waits = Arc::new(Mutex::new(Waits::default()));
        let fast = WaitMark::new(&waits);
        assert!(!lock(&waits).starved());
        drop(fast);
        assert!(!lock(&waits).starved(), "a fast read");
        let mut held = WaitMark::new(&waits);
        held.began -= SLOW;
        lock(&waits).pending[0].1 -= SLOW;
        assert!(lock(&waits).starved(), "pending 5 s");
        drop(held);
        assert!(lock(&waits).pending.is_empty());
        assert!(lock(&waits).starved(), "ended after 5 s, dropped mid-wait");
        lock(&waits).ended.clear();
        // A trickle: three reads of 2 s each within the window.
        for _ in 0..3 {
            let mut short = WaitMark::new(&waits);
            short.began -= Duration::from_secs(2);
            drop(short);
        }
        assert!(lock(&waits).starved(), "6 s of short waits");
        for (at, _) in lock(&waits).ended.iter_mut() {
            *at -= STARVED_FRESH;
        }
        assert!(!lock(&waits).starved(), "old waits are let go");
        let mut one = WaitMark::new(&waits);
        one.began -= Duration::from_secs(2);
        drop(one);
        assert!(!lock(&waits).starved(), "one short wait");
    }

    /// A starved read answers `timeout`; the source's own fault, when fresh,
    /// comes first; an old fault leaves the starved answer.
    #[test]
    fn a_starved_read_is_a_timeout_after_the_source_s_own_fault() {
        let now = Instant::now();
        assert_eq!(fault_of(None, false), None);
        assert_eq!(fault_of(None, true), Some(("timeout", None)));
        let http = Some((now, SourceFault(Some(503))));
        assert_eq!(fault_of(http, true), Some(("http", Some(503))));
        let old = Some((now - FAULT_FRESH, SourceFault(None)));
        assert_eq!(fault_of(old, true), Some(("timeout", None)));
    }

    /// A torrent body read in pieces of any size: each read's file offset
    /// is where the last one ended.
    #[cfg(feature = "torrent")]
    #[tokio::test]
    async fn torrent_reads_relabel_at_their_own_offset() {
        use tokio::io::AsyncReadExt;
        let file: Vec<u8> = [&[1u8; 20][..], b"hev1", &[2u8; 20]].concat();
        let parts = [&file[..5], &file[5..22], &file[22..]];
        let body = std::io::Cursor::new(parts[0].to_vec())
            .chain(std::io::Cursor::new(parts[1].to_vec()))
            .chain(std::io::Cursor::new(parts[2].to_vec()));
        let start = 100;
        let relabel: Arc<[Relabelled]> = Arc::from([(start + 20, *b"hvc1")]);
        let chunks: Vec<_> = torrent::chunks(body, start, relabel, Arc::default())
            .collect()
            .await;
        assert_eq!(chunks.len(), 3, "one chunk per read");
        let served: Vec<u8> = chunks
            .into_iter()
            .flat_map(|c| c.unwrap().to_vec())
            .collect();
        assert_eq!(&served[20..24], b"hvc1");
        assert_eq!(served.len(), file.len());
    }

    #[test]
    fn a_blocking_reload_waits_at_most_90_s() {
        let s = Duration::from_secs;
        assert_eq!(reload_deadline(None), s(10));
        assert_eq!(reload_deadline(Some(2)), s(10));
        assert_eq!(reload_deadline(Some(6)), s(18));
        assert_eq!(reload_deadline(Some(u64::MAX)), s(90));
    }

    #[test]
    fn a_players_failure_is_said_as_the_server_says_it() {
        let word = |kind, status, error| failure_words(Some(kind), status, error);
        let raw = "MEDIA_ELEMENT_ERROR: Format error";
        let rows = [
            (word("http", Some(404), raw), "The link no longer exists"),
            (word("http", Some(403), raw), "The source refused access"),
            (word("http", Some(503), raw), "The source had an error"),
            (word("http", None, raw), "The source answered with an error"),
            (
                word("network", None, raw),
                "The source could not be reached",
            ),
            (
                word("timeout", None, raw),
                "The source did not answer in time",
            ),
            (word("unreadable", None, raw), "The file could not be read"),
            (
                word("decode", None, raw),
                "This device cannot decode the video",
            ),
            (word("audio", None, raw), "The audio output failed"),
            (word("other", None, raw), NOT_PLAYED),
            (word("someday", None, raw), NOT_PLAYED),
            (failure_words(None, Some(404), raw), NOT_PLAYED),
        ];
        for (got, want) in rows {
            assert_eq!(got, want);
        }
        // No line carries a status code or the player's own words (the
        // owner's rule): the log keeps both.
        for status in [400, 401, 403, 404, 410, 429, 451, 500, 503, 599] {
            let line = word("http", Some(status), raw);
            assert!(!line.contains(char::is_numeric), "{line}");
            let at_open = refused(StatusCode::from_u16(status).unwrap());
            assert!(!at_open.contains(char::is_numeric), "{at_open}");
        }
        // The same sentences the server gives at open.
        assert_eq!(refused(StatusCode::NOT_FOUND), word("http", Some(404), raw));
        assert_eq!(UNREACHABLE, word("network", None, raw));
        assert_eq!(SILENT, word("timeout", None, raw));
    }

    #[test]
    fn parses_single_byte_ranges() {
        assert_eq!(parse_range("bytes=0-", 100), Some((0, 100)));
        assert_eq!(parse_range("bytes=10-19", 100), Some((10, 20)));
        assert_eq!(parse_range("bytes=90-500", 100), Some((90, 100)));
        assert_eq!(parse_range("bytes=-10", 100), Some((90, 100)));
        assert_eq!(parse_range("bytes=100-", 100), None);
        assert_eq!(parse_range("bytes=20-10", 100), None);
        assert_eq!(parse_range("bytes=0-1,5-6", 100), None);
        // Past 4 GiB (a 4K remux), as on a 32-bit TV stick: offsets stay u64 end to end.
        let big = 9 * (1u64 << 30);
        assert_eq!(
            parse_range("bytes=5000000000-", big),
            Some((5_000_000_000, big))
        );
        assert_eq!(
            parse_range("bytes=5000000000-5000000099", big),
            Some((5_000_000_000, 5_000_000_100))
        );
        assert_eq!(
            parse_range("bytes=-4294967396", big),
            Some((big - 4_294_967_396, big))
        );
        assert_eq!(parse_range("items=0-1", 100), None);
    }

    #[tokio::test]
    async fn names_keep_their_extension() {
        let http = HttpClient::new(mq_http::ClientConfig::default()).unwrap();
        let server = StreamServer::start(http).await.unwrap();
        let upstream = Upstream::Http {
            url: "http://127.0.0.1:9/v.mkv".into(),
            headers: Vec::new(),
            addon_url: None,
        };
        let lease = server.register(upstream, "v.mkv");
        let slot = lease.subtitles();
        for lang in ["eng", "", "a/../b.srt", &"l".repeat(300)] {
            let url = slot.add("http://127.0.0.1:9/a.srt", lang, None).unwrap();
            assert!(url.ends_with(".vtt"), "{url}");
        }
        // A long segment name is cut in its stem.
        let segment = sanitize(&format!("{}.m4s", "s".repeat(300)));
        assert!(
            segment.ends_with(".m4s") && segment.len() == 120,
            "{segment}"
        );
        // A file is never named like a playlist.
        assert_eq!(file_name("x.m3u8"), "x.bin");
        assert_eq!(file_name("x.ism"), "x.bin");
        assert_eq!(file_name("Movie.2010.mkv"), "Movie.2010.mkv");
        assert_eq!(
            manifest_name("tt1727587.mkv", Format::Hls),
            "tt1727587.m3u8"
        );
        assert_eq!(
            manifest_name("tt1727587.mkv", Format::Dash),
            "tt1727587.mpd"
        );
        assert!(lease.url.ends_with("/v.mkv"));
    }
}

/// The rewrite's lifetime, proved with a hook that holds it on its blocking
/// thread rather than with timings.
#[cfg(test)]
mod rewrites {
    use super::*;
    use std::sync::mpsc;

    type Hook = Arc<dyn Fn() + Send + Sync>;

    fn hls(hook: Option<Hook>) -> Arc<Hls> {
        let core = "http://127.0.0.1:7777/".to_owned();
        Arc::new(Hls {
            url: base(),
            kind: Format::Hls,
            serve: Format::Hls,
            http: HttpClient::new(mq_http::ClientConfig::default()).unwrap(),
            headers: Vec::new(),
            prefix: format!("{core}c/token/"),
            templates: format!("{core}t/token/"),
            renditions: format!("{core}h/token/"),
            core,
            table: Arc::default(),
            media: Mutex::default(),
            hook,
        })
    }

    fn base() -> Url {
        Url::parse("https://cdn.example/v/live.m3u8").unwrap()
    }

    fn media(segments: usize) -> Bytes {
        let mut body = String::from("#EXTM3U\n#EXT-X-TARGETDURATION:4\n");
        for i in 0..segments {
            body.push_str(&format!("#EXTINF:4,\ns{i}.ts\n"));
        }
        Bytes::from(body)
    }

    /// A hook that says when the rewrite reached it, then holds it until the
    /// test lets go (or 5 s pass), and records which of the two it was.
    struct Held {
        entered: tokio::sync::oneshot::Receiver<()>,
        go: mpsc::Sender<()>,
        /// `Some(true)`: the test let go; `Some(false)`: 5 s passed.
        let_go: Arc<Mutex<Option<bool>>>,
    }

    fn held() -> (Hook, Held) {
        let (entered_tx, entered) = tokio::sync::oneshot::channel();
        let entered_tx = Mutex::new(Some(entered_tx));
        let (go, wait) = mpsc::channel::<()>();
        let wait = Mutex::new(wait);
        let let_go = Arc::new(Mutex::new(None));
        let record = let_go.clone();
        let hook = move || {
            if let Some(entered) = lock(&entered_tx).take() {
                let _ = entered.send(());
            }
            let ok = lock(&wait).recv_timeout(Duration::from_secs(5)).is_ok();
            *lock(&record) = Some(ok);
        };
        (
            Arc::new(hook),
            Held {
                entered,
                go,
                let_go,
            },
        )
    }

    fn far() -> Instant {
        Instant::now() + Duration::from_secs(60)
    }

    #[tokio::test]
    async fn a_rewrite_holds_no_runtime_worker() {
        let (hook, held) = held();
        let first = hls(Some(hook));
        let token = CancellationToken::new();
        let task = {
            let (first, token) = (first.clone(), token.clone());
            mq_rt::spawn(
                async move { rewrite(&first, media(10), base(), None, &token, far()).await },
            )
        };
        held.entered.await.unwrap();
        // The rewrite is held on its blocking thread, and this runtime's one
        // thread still runs work: another playback's rewrite completes.
        let other = hls(None);
        rewrite(&other, media(10), base(), None, &token, far())
            .await
            .unwrap();
        held.go.send(()).unwrap();
        task.await.unwrap().unwrap();
        assert_eq!(
            *lock(&held.let_go),
            Some(true),
            "the rewrite held the runtime thread"
        );
    }

    #[tokio::test]
    async fn a_rewrite_past_its_deadline_gives_up_and_stops() {
        let (hook, held) = held();
        let hls = hls(Some(hook));
        let token = CancellationToken::new();
        let end = Instant::now() + Duration::from_millis(100);
        let result = rewrite(&hls, media(10), base(), None, &token, end).await;
        // The request gave up at its deadline while the rewrite was held.
        assert_eq!(result.unwrap_err(), "out of time");
        assert_eq!(
            *lock(&held.let_go),
            None,
            "the request waited for the held rewrite"
        );
        held.go.send(()).unwrap();
        // Let go, the rewrite looks at its time before any work: it names
        // nothing and lets the table go.
        let table = mq_rt::timeout(Duration::from_secs(5), hls.table.lock())
            .await
            .expect("the table is free");
        assert_eq!(table.len(), 0, "the rewrite went on past its deadline");
    }

    #[tokio::test]
    async fn a_dropped_request_stops_its_rewrite() {
        let (hook, held) = held();
        let hls = hls(Some(hook));
        let token = CancellationToken::new();
        let task = {
            let (hls, token) = (hls.clone(), token.clone());
            mq_rt::spawn(async move { rewrite(&hls, media(10), base(), None, &token, far()).await })
        };
        held.entered.await.unwrap();
        task.abort();
        let _ = task.await;
        held.go.send(()).unwrap();
        let table = mq_rt::timeout(Duration::from_secs(5), hls.table.lock())
            .await
            .expect("the table is free");
        assert_eq!(table.len(), 0, "the rewrite went on after its request");
    }

    /// The only blocking thread is busy: a rewrite's work waits in the queue
    /// past its deadline, and the table it was given goes back.
    #[test]
    fn queued_rewrite_work_never_keeps_the_table() {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .max_blocking_threads(1)
            .build()
            .unwrap();
        runtime.block_on(async {
            let (busy, wait) = mpsc::channel::<()>();
            let occupied = mq_rt::spawn_blocking(move || {
                let _ = wait.recv_timeout(Duration::from_secs(10));
            });
            let hls = hls(None);
            let token = CancellationToken::new();
            let end = Instant::now() + Duration::from_millis(100);
            let result = rewrite(&hls, media(10), base(), None, &token, end).await;
            assert_eq!(result.unwrap_err(), "out of time");
            assert!(hls.table.try_lock().is_ok(), "queued work kept the table");
            busy.send(()).unwrap();
            occupied.await.unwrap();
        });
    }

    /// Release ends a rewrite's waits with the request still there: its wait
    /// for a table another rewrite holds, and its work queued behind the
    /// only blocking thread, both well before their 60 s deadline.
    #[test]
    fn release_ends_a_queued_rewrite() {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .max_blocking_threads(1)
            .build()
            .unwrap();
        runtime.block_on(async {
            let hls = hls(None);
            // Waiting for the table.
            let rewriting = hls.table.clone().lock_owned().await;
            let token = CancellationToken::new();
            let waiting = rewrite(&hls, media(10), base(), None, &token, far());
            let release = async {
                mq_rt::yield_now().await;
                token.cancel();
            };
            let (result, ()) = mq_rt::timeout(Duration::from_secs(5), async {
                tokio::join!(waiting, release)
            })
            .await
            .expect("release ended the wait for the table");
            assert_eq!(result.unwrap_err(), "released");
            drop(rewriting);
            // Queued behind a busy blocking thread, holding the table.
            let (busy, wait) = mpsc::channel::<()>();
            let occupied = mq_rt::spawn_blocking(move || {
                let _ = wait.recv_timeout(Duration::from_secs(10));
            });
            let token = CancellationToken::new();
            let queued = rewrite(&hls, media(10), base(), None, &token, far());
            let release = async {
                while hls.table.try_lock().is_ok() {
                    mq_rt::yield_now().await;
                }
                token.cancel();
            };
            let (result, ()) = mq_rt::timeout(Duration::from_secs(5), async {
                tokio::join!(queued, release)
            })
            .await
            .expect("release ended the queued work's wait");
            assert_eq!(result.unwrap_err(), "released");
            assert!(hls.table.try_lock().is_ok(), "queued work kept the table");
            busy.send(()).unwrap();
            occupied.await.unwrap();
            // Its work, run at last, finds the table taken back.
            let table = mq_rt::timeout(Duration::from_secs(5), hls.table.lock())
                .await
                .expect("the table is free");
            assert_eq!(table.len(), 0, "released work went on");
        });
    }

    #[tokio::test]
    async fn a_reader_waits_for_the_table_no_longer_than_its_bound() {
        let hls = hls(None);
        let _rewriting = hls.table.clone().lock_owned().await;
        let token = CancellationToken::new();
        let bounded = table_within(&hls, &token, Duration::from_millis(50));
        let gave_up = mq_rt::timeout(Duration::from_secs(5), bounded)
            .await
            .expect("the wait ended at its bound");
        assert_eq!(gave_up.err(), Some(StatusCode::SERVICE_UNAVAILABLE));
        token.cancel();
        let released = table_within(&hls, &token, Duration::from_secs(60));
        let gone = mq_rt::timeout(Duration::from_secs(5), released)
            .await
            .expect("the wait ended at release");
        assert_eq!(gone.err(), Some(StatusCode::NOT_FOUND));
    }
}
