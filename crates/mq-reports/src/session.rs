//! How a play went, on a `playback` report (plans/telemetry-v2-2026-12-13.md
//! 2.3): counters, buckets and a timeline of events. Every string is a word
//! from the closed lists below; a word outside them is dropped by `clean`,
//! here and again at the relay, so no title, name, link or number can ride
//! in one.

use serde::{Deserialize, Serialize};

/// Events a timeline keeps, oldest first.
pub const MAX_EVENTS: usize = 48;
/// Sources a chain keeps, in the order they were tried.
pub const MAX_CHAIN: usize = 8;
/// A timeline's offsets are whole seconds since the view opened, up to 6 h.
pub const MAX_T: u32 = 21_600;
const MAX_COUNT: u16 = 999;

/// The event names: the core's own (2.1) and the player's (2.2).
pub const EVENTS: &[&str] = &[
    "open",
    "try",
    "adopt",
    "firstPlay",
    "played",
    "stall",
    "stallEnd",
    "pause",
    "seek",
    "drop",
    "reopen",
    "reopened",
    "recovered",
    "unrecovered",
    "move",
    "failed",
    "retry",
    "close",
    "swarm",
    "http",
    "appState",
    "appPlaying",
    "appLoadError",
    "appFrames",
    "appFormat",
    "appAudioError",
    "appError",
    "appFirstFrame",
];

/// Every other word a session may carry: buckets, classes, failure kinds,
/// reasons, player states, codecs.
pub const WORDS: &[&str] = &[
    // played (minutes)
    "under1m",
    "m1to5",
    "m5to20",
    "m20to60",
    "over60m",
    // startup, stall and buffer spans, first frame (seconds)
    "under2s",
    "s2to5",
    "s5to15",
    "over15s",
    "s2to8",
    "s8to15",
    "s15to30",
    "over30s",
    "s2to10",
    "s10to30",
    // throughput and bitrate (Mbit/s)
    "under1",
    "m1to3",
    "m3to6",
    "m6to12",
    "over12",
    "unknown",
    // available memory (MB) and the last trim level
    "under256",
    "m256to512",
    "m512to1g",
    "over1g",
    "running",
    "moderate",
    "low",
    "critical",
    "background",
    "complete",
    // network
    "wifi",
    "ethernet",
    "cellular",
    "none",
    "other",
    // source classes and stores
    "http",
    "torrent",
    "debrid",
    "local",
    "addon",
    "realdebrid",
    "alldebrid",
    "premiumize",
    "debridlink",
    "torbox",
    "easydebrid",
    "offcloud",
    "pikpak",
    "putio",
    "easynews",
    "debrider",
    // outcomes of a chain link
    "played",
    "failed",
    "stalled",
    "reopened",
    "recovered",
    "unrecovered",
    "moved",
    "skipped",
    "closed",
    // failure kinds and reasons
    "timeout",
    "network",
    "stall",
    "decode",
    "notHere",
    "empty",
    "parse",
    "server",
    "cancelled",
    "picture",
    "audio",
    "unreadable",
    // seek direction
    "forward",
    "back",
    // swarm peers and rate
    "noPeers",
    "fewPeers",
    "somePeers",
    "manyPeers",
    "idle",
    "slow",
    "fast",
    // a torrent held by our own pause or space stop
    "held",
    // player states
    "idleState",
    "buffering",
    "ready",
    "ended",
    "playing",
    "paused",
    // the stream's bit depth and the decoder's kind
    "tenBit",
    "eightBit",
    "hardware",
    "software",
    // heights and codecs
    "sd",
    "h720",
    "h1080",
    "h1440",
    "h2160",
    "h264",
    "hevc",
    "av1",
    "vp9",
    "mpeg2",
    "aac",
    "ac3",
    "eac3",
    "dts",
    "truehd",
    "opus",
    "flac",
    "mp3",
];

/// Every failure word an attempt may carry: what a player says failed
/// (`failOver`'s kind), what the stream server says of a link that did not
/// open, and where a torrent's start died. A source or a player never
/// writes the word itself: the runtime maps anything else to `other`, the
/// relay drops it.
pub const FAILURES: &[&str] = &[
    // a player's own kinds
    "http",
    "network",
    "timeout",
    "unreadable",
    "decode",
    "picture",
    "audio",
    "stall",
    "ended",
    "other",
    // a link that did not open
    "open",
    "unreachable",
    "silent",
    "private",
    "playlist",
    "format",
    "protected",
    "disk",
    // why an http link got no answer (mq-http `REACH`; `refused` and
    // `silent` are listed elsewhere here)
    "dns",
    "tls",
    "reset",
    "downgrade",
    // a web page where the video should be
    "page",
    // a torrent whose start ended before its swarm was asked
    "engine",
    "refused",
    "claim",
    // a torrent whose start died
    "noDetails",
    "noPeers",
    "noUnchoke",
    "stalled",
    "held",
    "same",
];

/// The stores an attempt or a chain link may name: the debrid services the
/// parser knows (mq-relparse `SERVICE_IDS`). Anything else an addon wrote
/// into a stream's `service` is dropped.
pub const STORES: &[&str] = &[
    "realdebrid",
    "alldebrid",
    "premiumize",
    "debridlink",
    "torbox",
    "offcloud",
    "pikpak",
    "putio",
    "easynews",
    "easydebrid",
    "debrider",
];

/// One moment of a play: `t` seconds after the view opened, the event `e`,
/// and what it carries (`n` a count or index, `w` a word, `s` a status).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Event {
    pub t: u32,
    pub e: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub n: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub w: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub s: Option<u16>,
}

/// One source the play tried, in order.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Link {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub class: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub store: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outcome: Option<String>,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub reopens: u16,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Session {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub played: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub startup: Option<String>,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub stalls: u16,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stalled_for: Option<String>,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub reopens: u16,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub recovered: u16,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub moves: u16,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub upstream: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub needs: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub buffer: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub memory: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trim: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub network: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub chain: Vec<Link>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub timeline: Vec<Event>,
}

fn is_zero(n: &u16) -> bool {
    *n == 0
}

fn word(field: &mut Option<String>) {
    *field = field.take().filter(|w| WORDS.contains(&w.as_str()));
}

impl Session {
    /// Drops every word outside the lists and every event with an unknown
    /// name, caps the counters, keeps the last `MAX_EVENTS` events and the
    /// first `MAX_CHAIN` links.
    pub fn clean(&mut self) {
        for field in [
            &mut self.played,
            &mut self.startup,
            &mut self.stalled_for,
            &mut self.upstream,
            &mut self.needs,
            &mut self.buffer,
            &mut self.memory,
            &mut self.trim,
            &mut self.network,
        ] {
            word(field);
        }
        for n in [
            &mut self.stalls,
            &mut self.reopens,
            &mut self.recovered,
            &mut self.moves,
        ] {
            *n = (*n).min(MAX_COUNT);
        }
        self.chain.truncate(MAX_CHAIN);
        for link in &mut self.chain {
            for field in [&mut link.class, &mut link.store, &mut link.outcome] {
                word(field);
            }
            link.reopens = link.reopens.min(MAX_COUNT);
        }
        self.timeline.retain(|e| EVENTS.contains(&e.e.as_str()));
        let over = self.timeline.len().saturating_sub(MAX_EVENTS);
        self.timeline.drain(..over);
        for event in &mut self.timeline {
            event.t = event.t.min(MAX_T);
            event.n = event.n.map(|n| n.min(MAX_COUNT));
            word(&mut event.w);
        }
    }
}
