//! Playback: turns one picked version into a loopback URL the player opens,
//! falls over to the same release from another source when one fails, and
//! saves watch progress.
//!
//! The candidates are the picked Versions row followed by its failover chain
//! (the same release from other addons or services).

use super::play_session::{AppTelemetry, PlaySession, class_word};
use crate::Core;
use crate::live::{FRAME, snapshots};
use crate::segments::{self, Segment, Target};
use crate::turkcealtyazi::{self, NAME as BUILT_IN};
use crate::views::versions::{
    EmptyKind, FailedOn, NextVersion, PickHandle, link_host, version_label,
};
use eyeball::SharedObservable;
use futures_util::stream::FuturesUnordered;
use futures_util::{FutureExt, Stream, StreamExt};
use mq_addons::{AddonEvent, Deadlines, InstalledAddon};
use mq_debrid::{DebridError, ResolveRequest, Resolver, StoreId};
use mq_library::{Authorization, FINISHED_RATIO, LibraryItemRow, Policy, ProgressRow};
use mq_protocol::{ResourcePath, Source, decode_subtitles};
use mq_relparse::fit;
use mq_rt::JoinHandle;
use mq_rt::StdInstant as Instant;
use mq_server::{Format, Lease, OpenWhy, SubtitleSlot, SubtitleTrouble, Upstream};
use mq_streams::{DeviceCaps, ParsedStream};
use serde::Serialize;
use std::collections::{HashMap, HashSet};
use std::pin::Pin;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock, Weak};
use std::time::Duration;
use stremio_core::types::addon::ExtraValue;

/// Progress is written at most this often while playing.
const SAVE_EVERY: Duration = Duration::from_secs(5);
/// A source must answer its first byte within this to count as alive.
const PROBE_TIMEOUT: Duration = Duration::from_secs(8);
/// The subtitle hash reads two 64 KiB ranges; past this, ask without it.
const HASH_TIMEOUT: Duration = Duration::from_secs(4);
/// One step of a skip segment lookup (the release-matched source, or the gap
/// filler), queueing and mapping included.
const SEGMENTS_DEADLINE: Duration = Duration::from_secs(6);
/// A torrent's swarm must send its metadata within this...
#[cfg(feature = "torrent")]
const METADATA_TIMEOUT: Duration = Duration::from_secs(30);
/// ...and the head plus the container tail within this, before the player
/// gets the URL (players give up on a silent body after a few seconds).
#[cfg(feature = "torrent")]
const TORRENT_READY_TIMEOUT: Duration = Duration::from_secs(60);
/// ...but a swarm that sends almost nothing is cut early when another
/// candidate can play instead (plans/m13-stream-choice.md 7, dead swarms).
/// Measured: a healthy bare-hash swarm found and unchoked its peers for
/// most of its first 19 s (Android, bench/c27/android-bare-lto.jsonl), and
/// a Torrentio swarm with 22 listed seeders sent nothing for 150 s after
/// its metadata (the Apple walk).
#[cfg(any(test, feature = "torrent"))]
const STALL: Stall = Stall {
    first: Duration::from_secs(30),
    later: Duration::from_secs(15),
    floor: 256 << 10,
};
/// A capacity sample is read this long after its source started
/// (plans/m13-stream-choice.md 5).
const SAMPLE_AFTER: Duration = Duration::from_secs(30);

#[derive(Debug, Clone, PartialEq, Serialize)]
#[cfg_attr(
    feature = "ts",
    derive(ts_rs::TS),
    ts(export, export_to = "../../../apps/web/src/core/generated/")
)]
#[serde(rename_all = "camelCase")]
pub struct PlaybackSnapshot {
    pub phase: PlaybackPhase,
    /// Loopback URL for the player, once `ready`.
    pub url: Option<String>,
    /// The version that is playing: the picked key or one of its failovers.
    pub key: Option<String>,
    /// The source the view adopted last: one more each time it moves to a
    /// new source, never reused in the view's life (0 before the first).
    /// Two sources of one `key` (two installs listing the same link) differ
    /// here; `failOver` names it.
    #[cfg_attr(feature = "ts", ts(type = "number"))]
    pub attempt: u64,
    /// `url` is a manifest the core rewrote, not a file: HLS (its name ends
    /// in `.m3u8`) or DASH (`.mpd`).
    pub manifest: bool,
    pub filename: Option<String>,
    #[cfg_attr(feature = "ts", ts(type = "number | null"))]
    pub size_bytes: Option<u64>,
    /// Where to start, from saved progress. Goes null when the first
    /// reports of the file's length show it far off the title's runtime
    /// (another title): the player then goes to the file's start.
    #[cfg_attr(feature = "ts", ts(type = "number | null"))]
    pub resume_ms: Option<u64>,
    /// Sources that failed, in order, each with a plain reason.
    pub attempts: Vec<Attempt>,
    /// External subtitles: the stream's own, then each subtitles addon's, as
    /// they arrive.
    pub subtitles: Vec<SubtitleTrack>,
    /// Subtitles addons are still being asked.
    pub subtitles_pending: bool,
    /// Subtitle sources that gave nothing this time, each once, shown under
    /// the subtitle list (plans/m13-turkcealtyazi.md 4.2).
    pub subtitle_notes: Vec<SubtitleNote>,
    /// The track (its `url`) every app turns on at start, once, when the
    /// list has settled: the profile set subtitle languages and the audio
    /// is in none of them, or the user chose one for this title before.
    /// Null otherwise. The user's own pick, or Off, always wins: send
    /// `subtitleChosen` (plans/m13-subtitle-languages.md 6).
    pub auto_subtitle: Option<String>,
    /// The track (its `url`) the apps show as the second subtitle line
    /// (plans/dual-subtitles.md 3.2), until the viewer picks one in this
    /// play (`secondSubtitleChosen`): the profile's `secondSubtitle`
    /// language, the spoken one for `"audio"`, never the first line's
    /// language. A level, not a one-time start: it changes, or goes null,
    /// when the first line changes. Draw it only while a first line is on.
    pub auto_second_subtitle: Option<String>,
    /// The tag the core reads the audio in (the probe's default audio track,
    /// else the release name's first language, else the title's original
    /// language as TMDB names it), set with the start subtitle;
    /// null when not known: the picker's "Spoken language" row names it.
    pub spoken_language: Option<String>,
    /// Every track the start subtitle could turn on failed to read: each
    /// one that failed handed over to the next best (its language's next,
    /// then the next language, as `autoSubtitle` changes) and none was
    /// left. A neutral state with no source: the apps show
    /// `player.subtitlesFailed` from apps/shared/stream-choice-words.json.
    pub start_subtitle_failed: bool,
    /// The playing file has an audio track described for blind and
    /// low-vision viewers (its container flag or its name, read as the file
    /// opens): the player's AD mark (core backlog C35).
    pub audio_description: bool,
    /// The core is listening to the played audio to time the shown or the
    /// second subtitle line (plans/2026-12-11-subtitle-timing-v2.md
    /// decisions 11 and 13): the app sends `speech` chunks while it is
    /// true. Never set for a line with the viewer's own timing; false after
    /// the commit's observation ends. An older core never sends it.
    pub listen: bool,
    /// The audio languages every app starts the file in, most wanted first:
    /// the profile's audio languages when the user chose some, else the
    /// title's original language once TMDB names it. A player turns on the
    /// first of them the file has; with none of them in the file, or an
    /// empty list, its own pick (the device's language) stands.
    pub audio_languages: Vec<String>,
    /// The next released episode, for an Up Next card.
    pub next: Option<NextEpisode>,
    /// The playing stream's binge group; pass it as `bingeGroup` when opening
    /// Versions for the next episode so the same release line is picked.
    pub binge_group: Option<String>,
    /// Skip segments of the playing version, once its duration is reported.
    pub segments: Vec<Segment>,
    /// When to offer the Up Next card: the credits start from a source that
    /// matched the release; null keeps the app's own timing.
    #[cfg_attr(feature = "ts", ts(type = "number | null"))]
    pub next_at_ms: Option<u64>,
    /// Trakt's side: `on` scrobbles, `unmapped` (Trakt cannot name it),
    /// `off`, `thisDeviceOff` (the profile uses Trakt, this device is not
    /// signed in), `reconnect` (this device signed in, Trakt ended it).
    pub trakt: crate::trakt::TraktPlayback,
    /// The recommended version failed for a reason of its own (no picture
    /// on this device, a dead swarm, the wrong file) and the view moved on
    /// by itself to this one, the ranking's next pick, at most twice: "Trying
    /// the next version: {label}" while `phase` is `resolving`. Cleared once
    /// a source of it starts.
    pub trying: Option<OtherVersion>,
    /// A version picked by hand failed for a reason of its own: the failure
    /// card offers this one, the ranking's next pick (open `playback` with
    /// its key from the same Versions subscription).
    pub offer: Option<OtherVersion>,
    /// "Try again" taken in this view: one more each time it is accepted,
    /// so a retry that fails again at once still differs from the failure
    /// before it (code review 2026-10-20 r2 P3-6). Show "Trying again".
    pub retries: u32,
    /// How far the start is while `phase` is `resolving`: the loading
    /// screen's fill and its words (plans/player-polish.md 1.3). Null before
    /// the first source starts and from `ready` on.
    pub start: Option<StartProgress>,
    /// The version playing is not the one the start announced: the
    /// recommendation moved on (`trying`) and this one plays. The core's
    /// words, for the apps to show once from `ready`: "Playing 720p WEB:
    /// the 1080p Blu-ray did not start here", "... did not play on this
    /// device". Null otherwise.
    pub moved: Option<String>,
    /// The start has taken `CHOOSE_AFTER` (20 s): the loading screen shows
    /// the quiet "Choose another version" beside Back
    /// (plans/play-every-version.md 2e).
    pub choose_another: bool,
    /// The source that played is being opened again after it failed mid-play
    /// (plans/firetv-midplay-failure-2026-12-12.md 4.1): the same file, at
    /// `resume_ms`, from this `resolving` through its `ready`, until it has
    /// played 30 s again or another source plays. An app loads it quietly:
    /// its delays and lines stay, and no "different source" is said.
    pub reopened: bool,
    /// Why nothing played, once `phase` is `failed`: the zero-playable words
    /// for what happened (`empty.<kind>` in stream-choice-words.json):
    /// notStarted when the start's budget ran out; else nothingPlaysHere
    /// when every failure was the versions' own on this device, else
    /// unreachable.
    pub empty: Option<EmptyKind>,
    /// When a first play's start budget (90 s from its first attempt's add)
    /// ends, in epoch ms, while it runs: from the first attempt until a
    /// source played past its start (or the playback failed). Time the app
    /// spends after `ready` (another player engine opening the file) counts
    /// against it too (plans/apple-second-engine.md 2.3). Null otherwise.
    /// An app reads it only while it is still opening the source: a video
    /// that plays, or is paused, before its first 30 s is never failed by
    /// it.
    #[cfg_attr(feature = "ts", ts(type = "number | null"))]
    pub start_budget_ends_at: Option<u64>,
    /// The container of the file playing ("mkv", "mp4"), once `ready`: the
    /// opened file's name as the core parses it, else what an earlier play
    /// of this version opened, else the release's; null when unknown. Apple
    /// picks its player engine by it (plans/apple-second-engine.md 2.1).
    pub container: Option<String>,
    /// The playing release's audio formats in the core's names
    /// ("dts_hd_ma", "true_hd", "atmos"), once `ready`; empty when unknown.
    pub audio: Vec<String>,
    /// The second engine this version played on here before (`playedOn`),
    /// after the first refused it ("aether"): the app opens it there first.
    pub engine: Option<String>,
    /// The loading deck's card on screen (plans/loading-deck-build.md): set
    /// 8 s into a start, rotated by the core, null before, once the first
    /// frame plays, in a zap, during `reopened`, for a kids profile and with
    /// `deckWhileLoading` off. Apps draw it only while a start shows.
    pub deck: Option<mq_deck::DeckView>,
}

/// One start of the playback, from the first source it tries to `ready`
/// (plans/player-polish.md 1.3).
#[derive(Debug, Clone, PartialEq, Serialize)]
#[cfg_attr(
    feature = "ts",
    derive(ts_rs::TS),
    ts(export, export_to = "../../../apps/web/src/core/generated/")
)]
#[serde(rename_all = "camelCase")]
pub struct StartProgress {
    pub stage: StartStage,
    /// Peers connected to a torrent.
    pub peers: u32,
    /// What a torrent's swarm sent of the start the player needs, and all
    /// of it.
    #[cfg_attr(feature = "ts", ts(type = "number"))]
    pub have_bytes: u64,
    #[cfg_attr(feature = "ts", ts(type = "number"))]
    pub need_bytes: u64,
    #[cfg_attr(feature = "ts", ts(type = "number"))]
    pub bytes_per_s: u64,
    /// The source of the version it is on, from 1, of `sources`.
    pub source: u32,
    pub sources: u32,
    /// 0 to 1: never back within one start (a move to the next source goes
    /// on from where the last one got), never 1 before `ready`.
    pub progress: f32,
    /// The core's words once a stage takes long: "Getting the file's
    /// details", "Finding peers, 3 so far", "Buffering, 4.1 of 8.4 MB, 2.1 MB/s"
    /// (live, as soon as the swarm has sent a byte of the start);
    /// "Trying source 2 of 3" as a next source starts. Null otherwise.
    pub caption: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[cfg_attr(
    feature = "ts",
    derive(ts_rs::TS),
    ts(export, export_to = "../../../apps/web/src/core/generated/")
)]
#[serde(rename_all = "camelCase")]
pub enum StartStage {
    /// A torrent's details (its files) are asked of the swarm.
    Details,
    /// A torrent's peers are being found; a link is being opened.
    Connecting,
    /// The swarm sends the start of the video.
    Buffering,
    /// What is in is read through the core's server for the first time
    /// (the player gets the URL next).
    Opening,
}

/// A version the playback moved on to, or offers instead.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[cfg_attr(
    feature = "ts",
    derive(ts_rs::TS),
    ts(export, export_to = "../../../apps/web/src/core/generated/")
)]
#[serde(rename_all = "camelCase")]
pub struct OtherVersion {
    pub key: String,
    /// "1080p WEB", "4K Remux": the row's quality and source.
    pub label: String,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[cfg_attr(
    feature = "ts",
    derive(ts_rs::TS),
    ts(export, export_to = "../../../apps/web/src/core/generated/")
)]
#[serde(rename_all = "camelCase")]
pub struct NextEpisode {
    pub video_id: String,
    pub title: String,
    pub season: u32,
    pub episode: u32,
    pub thumbnail: Option<String>,
}

/// A release's source family, as subtitles share timing (`fit::Family`):
/// the apps name it "WEB", "BluRay", "DVD", "Screener", "Cam", "Telesync".
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[cfg_attr(
    feature = "ts",
    derive(ts_rs::TS),
    ts(export, export_to = "../../../apps/web/src/core/generated/")
)]
#[serde(rename_all = "camelCase")]
pub enum SourceFamily {
    Web,
    Disc,
    Dvd,
    Screener,
    Cam,
    Telesync,
}

impl From<fit::Family> for SourceFamily {
    fn from(family: fit::Family) -> Self {
        match family {
            fit::Family::Web => Self::Web,
            fit::Family::Disc => Self::Disc,
            fit::Family::Dvd => Self::Dvd,
            fit::Family::Screener => Self::Screener,
            fit::Family::Cam => Self::Cam,
            fit::Family::Telesync => Self::Telesync,
        }
    }
}

/// The automatic timing of a subtitle track: its times map onto the playing
/// file's at `t * ratio + offsetMs` (plans/2026-12-08-subtitle-auto-timing.md).
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
#[cfg_attr(
    feature = "ts",
    derive(ts_rs::TS),
    ts(export, export_to = "../../../apps/web/src/core/generated/")
)]
#[serde(rename_all = "camelCase")]
pub struct SubtitleTiming {
    pub ratio: f64,
    pub offset_ms: i32,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[cfg_attr(
    feature = "ts",
    derive(ts_rs::TS),
    ts(export, export_to = "../../../apps/web/src/core/generated/")
)]
#[serde(rename_all = "camelCase")]
pub struct SubtitleTrack {
    pub url: String,
    /// As the addon gives it, usually ISO 639-2 ("eng"), sometimes an
    /// OpenSubtitles special ("pob").
    pub lang: String,
    /// The language as one tag for every spelling of it: ISO 639-1 where
    /// there is one, with its region or script ("en", "pt-BR", "zh-Hant",
    /// "es-419"); tracks of one tag sit together in `subtitles`.
    pub language: String,
    /// The language's English name ("Portuguese (Brazil)"): the heading
    /// of its group.
    pub language_name: String,
    /// The language's own name ("Português (Brasil)", "Türkçe"); the
    /// English name when the core knows no other.
    pub native_name: String,
    /// What tells this track from the others of its language: what its
    /// release text says, the group, then source and resolution ("CAKES,
    /// WEB 1080p", "PSA, WEBRip 1080p 10 bit"); the text itself when it
    /// names none of them; else its source. Numbered when two would read
    /// the same.
    pub name: String,
    pub label: Option<String>,
    /// Addon name.
    pub source: String,
    pub forced: bool,
    /// The addon says so, or the release text marks it ("-hi", ".HI.",
    /// "SDH").
    pub hearing_impaired: bool,
    /// The track names the playing release's group: show "Same release
    /// group" for it.
    pub fits: bool,
    /// OpenSubtitles says it was made for this very file (its hash): show
    /// "Matches this file".
    pub hash_match: bool,
    /// The track names a release of the playing file's source family (a
    /// WEB-DL's for a WEBRip): show "Same source, {family}" unless it is a
    /// hash match. Null when either family is not known, or they differ.
    pub same_source: Option<SourceFamily>,
    /// The frame rate it was made for, set only when one of it and the
    /// playing file's is PAL (25) and the other is not: show "Made for 25
    /// fps".
    pub made_for_fps: Option<f32>,
    /// The delay the track is drawn with, in ms (positive shows the text
    /// later): the one the viewer last set for this track on this version
    /// and video, else its automatic `timing`'s, else 0. The stepper starts
    /// there.
    pub delay_ms: i32,
    /// The ratio its times are drawn with, `t * ratio + delayMs`: the
    /// remembered one, else the automatic `timing`'s, else 1.
    pub ratio: f64,
    /// How the playing file's own subtitles time this track, when it needs
    /// a change: what Reset returns to. Null when it fits, was not checked
    /// or had no clear answer.
    pub timing: Option<SubtitleTiming>,
    /// The release text the addon names for the track (its label, file
    /// name or release name), for a detail line; null when it names none.
    pub release: Option<String>,
    /// What names the file across plays (its URL here is per play): the
    /// addon id and the file's id, else the addon's URL for it.
    #[serde(skip)]
    #[cfg_attr(feature = "ts", ts(skip))]
    origin: String,
    /// `name` before numbering.
    #[serde(skip)]
    #[cfg_attr(feature = "ts", ts(skip))]
    base: String,
    /// What the track says of its release, for the release match.
    #[serde(skip)]
    #[cfg_attr(feature = "ts", ts(skip))]
    made: Made,
}

impl SubtitleTrack {
    /// A track in `lang` from `source`, its language read, its name what its
    /// release text says (`short_name`), else the source, until `reorder`
    /// tells duplicates apart.
    fn new(
        url: String,
        lang: &str,
        label: Option<String>,
        source: &str,
        release: Option<String>,
    ) -> Self {
        let language = crate::languages::language(lang);
        // A label that only names the language says nothing more.
        let release = release.map(|r| r.trim().to_owned()).filter(|r| {
            !r.is_empty()
                && !r.eq_ignore_ascii_case(&language.name)
                && !r.eq_ignore_ascii_case(lang)
        });
        let (marked, plain) = release
            .as_deref()
            .map_or((false, String::new()), |r| hearing_marks(r, &language.tag));
        // Parsed once, for the name and the release match.
        let parsed = release
            .as_ref()
            .map(|_| mq_relparse::parse(&plain))
            .unwrap_or_default();
        // A text that names no release says nothing a viewer can tell
        // tracks apart by: the language, numbered by `reorder`. Never the
        // source (no addon names).
        let base = match &release {
            Some(text) => short_name(&parsed).unwrap_or_else(|| text.clone()),
            None => language.name.clone(),
        };
        Self {
            url,
            lang: lang.to_owned(),
            language: language.tag,
            name: base.clone(),
            base,
            language_name: language.name,
            native_name: language.native,
            label,
            source: source.to_owned(),
            forced: false,
            hearing_impaired: marked,
            fits: false,
            hash_match: false,
            same_source: None,
            made_for_fps: None,
            delay_ms: 0,
            ratio: 1.0,
            timing: None,
            origin: String::new(),
            made: Made {
                family: fit::family(parsed.quality),
                cut: parsed.cut,
                text: plain,
                ..Made::default()
            },
            release,
        }
    }

    /// What the track says of its release, for `fit::misses`.
    fn made(&self) -> fit::Made<'_> {
        self.made.get(self.forced, self.hearing_impaired)
    }
}

/// What tells one release from another in a subtitle menu: its group, then
/// source and resolution and a bit depth over 8 ("CAKES, WEB 1080p", "PSA,
/// WEBRip 1080p 10 bit"); `None` when the text names none of them.
fn short_name(r: &mq_relparse::ParsedRelease) -> Option<String> {
    use mq_relparse::{Quality as Q, Resolution as R};
    let source = match r.quality {
        Q::WebDl => "WEB",
        Q::WebRip => "WEBRip",
        Q::BluRay => "BluRay",
        Q::Remux => "Remux",
        Q::Hdtv => "HDTV",
        Q::Dvd => "DVD",
        Q::Screener => "SCR",
        Q::Telesync => "TS",
        Q::Cam => "CAM",
        Q::Unknown => "",
    };
    let height = (r.resolution != R::Unknown).then(|| format!("{}p", r.resolution.height()));
    let bits = r.bit_depth.filter(|b| *b > 8).map(|b| format!("{b} bit"));
    let what: Vec<String> = std::iter::once(source.to_owned())
        .filter(|s| !s.is_empty())
        .chain(height)
        .chain(bits)
        .collect();
    match (release_group(r), what.join(" ")) {
        (None, what) if what.is_empty() => None,
        (None, what) => Some(what),
        (Some(group), what) if what.is_empty() => Some(group.to_owned()),
        (Some(group), what) => Some(format!("{group}, {what}")),
    }
}

/// The release's group, when its name reads as a release (a source or a
/// resolution beside the group) and the "group" is no language: neither
/// "Sintel (2010) - English" nor "The.Amazing.Spider-Man" names one (review
/// P3-3).
fn release_group(r: &mq_relparse::ParsedRelease) -> Option<&str> {
    use mq_relparse::{Quality, Resolution};
    let named = r.quality != Quality::Unknown || r.resolution != Resolution::Unknown;
    r.group
        .as_deref()
        // A copy number ("-cze(1)" reads as group "1") names no group.
        .filter(|g| named && !crate::languages::is_known(g) && g.chars().any(char::is_alphabetic))
}

/// Whether a release text marks its file for the hard of hearing ("SDH", or
/// "hi" or "HI" after a dash or a dot, or in brackets, with no language
/// beside it: "EN-HI" and ".HI.TA" are Hindi), and the text without those
/// marks, so the parser never takes "hi" for the group. A title word "Hi"
/// is no mark. The track's own language before a lowercase ".hi" is the
/// sidecar naming for the hard of hearing ("Movie.en.hi"), no Hindi: `own`
/// is that language's tag.
fn hearing_marks(text: &str, own: &str) -> (bool, String) {
    let (mut found, mut kept, mut last) = (false, String::new(), 0);
    let mut previous: Option<&str> = None;
    let mut chars = text.char_indices().peekable();
    while let Some((start, c)) = chars.next() {
        if !c.is_alphanumeric() {
            continue;
        }
        let mut end = start + c.len_utf8();
        while let Some(&(at, c)) = chars.peek().filter(|(_, c)| c.is_alphanumeric()) {
            end = at + c.len_utf8();
            chars.next();
        }
        let (word, before) = (&text[start..end], text[..start].chars().next_back());
        let after = text[end..].chars().next();
        // A language beside it makes "HI" Hindi ("EN-HI", ".HI.TA"), but
        // not the track's own one before a sidecar's ".hi".
        let sidecar = word == "hi" && before == Some('.');
        let language = |w: Option<&str>| {
            w.is_some_and(|w| {
                let own_one = crate::languages::primary(&crate::languages::language(w).tag)
                    == crate::languages::primary(own);
                w.len() <= 3 && crate::languages::is_known(w) && !(sidecar && own_one)
            })
        };
        let next = text[end..]
            .split(|c: char| !c.is_alphanumeric())
            .find(|w| !w.is_empty());
        let bracketed = matches!(before, Some('[' | '(')) && matches!(after, Some(']' | ')'));
        let hi = (word == "hi" || word == "HI")
            && (bracketed
                || (matches!(before, Some('-' | '.')) && !language(previous) && !language(next)));
        let mark = word.eq_ignore_ascii_case("sdh") || hi;
        previous = Some(word);
        if mark {
            found = true;
            // The mark goes with the separator before it, and in brackets
            // with the closing one.
            let cut = before.map_or(start, |b| start - b.len_utf8());
            kept.push_str(&text[last..cut.max(last)]);
            last = end + after.filter(|_| bracketed).map_or(0, char::len_utf8);
        }
    }
    kept.push_str(&text[last.min(text.len())..]);
    (found, kept.trim().to_owned())
}

/// What a subtitle says of the release it was made for (`fit::Made`),
/// owned by its track.
#[derive(Debug, Clone, Default, PartialEq)]
struct Made {
    text: String,
    family: Option<fit::Family>,
    cut: Option<mq_relparse::Cut>,
    fps: Option<f32>,
    hash: bool,
}

impl Made {
    fn of(made: fit::Made) -> Self {
        Self {
            text: made.text.to_owned(),
            family: made.family,
            cut: made.cut,
            fps: made.fps,
            hash: made.hash,
        }
    }

    /// With the track's own forced and hearing marks: the one place each
    /// source sets them.
    fn get(&self, forced: bool, hearing: bool) -> fit::Made<'_> {
        fit::Made {
            text: &self.text,
            family: self.family,
            cut: self.cut,
            fps: self.fps,
            hash: self.hash,
            forced,
            hearing,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(
    feature = "ts",
    derive(ts_rs::TS),
    ts(export, export_to = "../../../apps/web/src/core/generated/")
)]
#[serde(rename_all = "camelCase")]
pub struct SubtitleNote {
    /// As `SubtitleTrack::source`: the addon name.
    pub source: String,
    pub problem: SubtitleProblem,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[cfg_attr(
    feature = "ts",
    derive(ts_rs::TS),
    ts(export, export_to = "../../../apps/web/src/core/generated/")
)]
#[serde(rename_all = "camelCase")]
pub enum SubtitleProblem {
    /// The source did not answer; its tracks stay and may load later.
    Unreachable,
    /// The source turns requests away for a few minutes.
    Blocked,
    /// The source's pages changed and cannot be read until an update.
    Changed,
    /// A file of the source could not be read; its track left the list.
    TrackFailed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[cfg_attr(
    feature = "ts",
    derive(ts_rs::TS),
    ts(export, export_to = "../../../apps/web/src/core/generated/")
)]
#[serde(rename_all = "camelCase")]
pub enum PlaybackPhase {
    Resolving,
    Ready,
    Failed,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[cfg_attr(
    feature = "ts",
    derive(ts_rs::TS),
    ts(export, export_to = "../../../apps/web/src/core/generated/")
)]
#[serde(rename_all = "camelCase")]
pub struct Attempt {
    pub key: String,
    pub via: String,
    pub error: String,
}

/// What is being watched, for progress and Continue Watching.
#[derive(Debug, Clone, Default)]
pub struct PlayTarget {
    pub kind: String,
    pub item_id: String,
    pub video_id: String,
    pub name: Option<String>,
    pub poster: Option<String>,
    pub season: Option<u32>,
    pub episode: Option<u32>,
}

struct State {
    snapshot: PlaybackSnapshot,
    /// How this play goes, for its reports (plans/telemetry-v2-2026-12-13.md).
    play: PlaySession,
    /// The last session's duration of this video, and the meta runtime of
    /// the picked row's view: a torrent's rate until the player reports one
    /// (plans/streaming-window.md 2.2).
    known_duration_ms: Option<u64>,
    runtime_s: Option<u32>,
    /// The saved position the view opened with, as against one a stall
    /// carried over.
    saved_resume_ms: Option<u64>,
    candidates: Vec<ParsedStream>,
    next: usize,
    /// A source of the version failed for a reason of the version's own,
    /// in the words of `moved`: `NOT_HERE` when it did not play here (its
    /// decode or audio, no picture, a container never opened, the wrong
    /// file), else `NOT_STARTED` (a swarm that did not start). None for any
    /// other failure: `move_on` says which of its words fits.
    version_failed: Option<&'static str>,
    /// Moves to another version, at most `MAX_MOVES` until a source plays
    /// `PLAYED_PAST_START` or "Try again".
    moves: u8,
    /// Hosts (`link_host`) that gave no connection, silence, 429 or 5xx, for
    /// as long as `moves` counts.
    down_hosts: HashSet<String>,
    /// The last failed source when nothing answered it: the network is asked
    /// before the version moves on.
    unanswered: Option<ParsedStream>,
    /// How the service resolving this attempt's link failed, or a reopen that
    /// did not open in time.
    link_fault: Option<Fault>,
    /// Every source key of every chain this view started (the pick's and
    /// each version it moved on to), and how many times it moved on by
    /// itself.
    tried: Vec<String>,
    hops: u8,
    /// What the failing version did not play on here (a decode or an
    /// audio failure), which the next version should not share.
    failed_on: Option<FailedOn>,
    /// Why the announced version was left, once the recommendation moved
    /// on: "did not start here", "did not play on this device".
    left_because: Option<&'static str>,
    /// The pick's own chain, for "Try again" to start afresh.
    first: Vec<ParsedStream>,
    /// A first play's start: its first attempt's add (the budget's origin,
    /// `START_BUDGET`) and the attempts begun in it. Cleared once a source
    /// played past its start or is left after it played, and for a "Try
    /// again" run (its own budget).
    start_at: Option<mq_rt::Instant>,
    tries: u32,
    /// When the loading screen began: `choose_another` after `CHOOSE_AFTER`.
    loading_since: mq_rt::Instant,
    /// What the failures of this start say, for `empty`.
    failed_as: Option<EmptyKind>,
    /// The failed sources as an error report names them: classes, never a
    /// title or a link (plans/error-reports.md 2, `playback`).
    report_attempts: Vec<mq_reports::Attempt>,
    /// The playing source played `PLAYED_PAST_START`, counted from the
    /// first position reported after it started: a decode error after that
    /// is not the version's.
    progressed: bool,
    /// The last position reported for the playing source, and how long it
    /// has played since its first report (forward steps only: a seek or
    /// a resume point is not playback, code review 2026-10-20 r2 P3-1).
    reported_ms: Option<u64>,
    played_ms: u64,
    /// Where the player last said it is and when, by a report or by a stall
    /// (`State::stalls_at`).
    playhead: Option<(u64, Instant)>,
    /// The rate the player last said it plays at (film ms per wall ms).
    rate: Option<f64>,
    /// When a "Try again" run gives up, however many sources are left
    /// (code review 2026-10-20 r3 P3-11); none once a source plays.
    retry_until: Option<mq_rt::Instant>,
    /// The playing source's token: its URL and its subtitles' URLs live as
    /// long as it is kept here.
    lease: Option<Lease>,
    /// Held while the playing source streams from the network and plays:
    /// downloads wait meanwhile (plans/offline-downloads.md 4.4). A pause
    /// lets go of it and a play takes it again (code review r1 P2-6).
    streaming: Option<crate::downloads::Streaming>,
    /// The playing source streams from the network (with its torrent's
    /// hash, if a torrent): what `streaming` is taken again for.
    network: Option<Option<String>>,
    /// Held while the playing source is a download's own version: its
    /// files stay until the play ends, whatever deletes it meanwhile.
    in_use: Option<crate::downloads::InUse>,
    /// The download's own file was opened in this run (once: the same
    /// version's next sources are its online ones), and whether the source
    /// playing now is it (code review r1 m4).
    local_tried: bool,
    local_open: bool,
    /// Bumped under this lock by every new resolve and every failover; a
    /// resolve task adopts a lease, and publishes tracks, only while its own
    /// number is the newest.
    run: u64,
    /// The view is gone: no lease is ever adopted again.
    closed: bool,
    /// The Versions pick this playback came from: a failure is reported
    /// to it (plans/m13-stream-choice.md 3.9).
    pick: Option<crate::views::versions::PickHandle>,
    /// "Try again" was asked: each torrent gets the full start deadline,
    /// never cut early as a dead swarm.
    patient: bool,
    /// Dead swarms waiting for proof the connection works (a peer or a
    /// source reached in this chain), so an outage marks none of them.
    dead: Dead,
    /// The HTTP capacity sample was taken (once per view: at 30 s, or when
    /// the view closes first, as a short trailer's does).
    sampled: bool,
    /// The loading deck's context (`deck_for`): the app's form and whether
    /// its own autoplay opened this start (plans/loading-deck-build.md 5).
    deck_form: mq_deck::DeckForm,
    auto_next: bool,
    /// The deck's rotation (`deck`), and a number `end_deck` bumps, so a
    /// task that lost the race to it never shows a card again.
    deck_task: Option<JoinHandle<()>>,
    deck_run: u64,
    /// A frame played on in this view: no later source starts a deck, even
    /// before `progressed` (a failover is a mid-play wait, not a start).
    deck_done: bool,
    /// A zap play (plans/zap.md 1.2): where it started, and whether it is
    /// still held (no progress, Trakt or stream memory) until it has played
    /// `zap::HOLD_MS`, counted across sources (`adopt` never resets it).
    zap_at: Option<u64>,
    zap_held: bool,
    zap_played_ms: u64,
    /// What a held zap would have written: the stream it plays, and
    /// Trakt's state, written and shown when the hold lifts.
    held_stream: Option<(ParsedStream, Option<(usize, u64)>)>,
    trakt_kept: Option<crate::trakt::TraktPlayback>,
    last: Option<(u64, u64)>,
    saved_at: Option<Instant>,
    dirty: bool,
    /// Bumped whenever the playing source changes, so a skip lookup for an
    /// earlier source never lands on this one.
    source: u64,
    /// The source and duration the current skip lookup is for.
    lookup: Option<(u64, u64)>,
    /// The running skip lookup; started and replaced under the state lock,
    /// so an older report can never abort a newer lookup.
    segments_task: Option<JoinHandle<()>>,
    /// The audio languages the pick was ranked with (`Pick::languages`):
    /// the profile's, else the device's, then English. Empty without a pick.
    languages: Vec<String>,
    /// The device's language (`Pick::device_language`): the start
    /// subtitle's language when the profile has none set.
    device_language: Option<String>,
    /// Each subtitle track's place, by URL: its source's position in the
    /// installed list (the stream's own first), then its rank there. Off
    /// the wire; `subtitles` is sorted by it within a language, after the
    /// release match.
    order: HashMap<String, (usize, usize)>,
    /// What the playing release says of itself, for the subtitles' release
    /// match: its name's, and the frame rate once the probe read it.
    playing: OwnedPlaying,
    /// The viewer picked a subtitle, or Off, in this view: `autoSubtitle`
    /// stays null from then on.
    subtitle_picked: bool,
    /// This source's start subtitle is decided: a slower source's tracks
    /// still list, but never change it.
    start_settled: bool,
    /// What the start subtitle was decided with, to pick the next best
    /// when its file cannot be read.
    start_wants: Option<StartWants>,
    /// The start subtitles that failed in this source's play: the next one
    /// is picked from the rest. An unreachable one stays listed (it may
    /// load when picked again), so the list alone cannot tell.
    start_tried: HashSet<String>,
    /// The first line the viewer picked, its language; None for Off, for a
    /// language the core does not know, or before any pick (then
    /// `autoSubtitle`'s track is the first line).
    first_picked: Option<String>,
    /// This source's second line is decided early (a track in its language
    /// listed) or at the end: a slower source never changes it.
    second_settled: bool,
    /// The viewer picked a second line, or Off, in this view:
    /// `autoSecondSubtitle` stays null from then on.
    second_picked: bool,
    /// The subtitle delays the title remembers for the playing version and
    /// video, newest first, at most two (one per subtitle line).
    delay: Vec<Kept>,
    /// The tracks (`url`) the viewer put on the first and second line.
    chosen: [Option<String>; 2],
    /// Per track (`url`), how often the viewer set its timing in this play
    /// (`subtitleDelay`, Reset included).
    edits: HashMap<String, u64>,
    /// A late automatic timing waiting for a gap, per track: the line it
    /// was on and its edits when it was decided (decision 5's recheck).
    staged: HashMap<String, Stamp>,
    /// The tracks (`url`) the audio source follows now (`on_listen`): the
    /// snapshot's `listen` is any of them on a line with no timing of the
    /// viewer's (decision 13).
    listened: HashSet<String>,
    /// The newest `speech` op's `gen` and audio track, and the highest
    /// `gen` the source before a failover was sent: the app starts a new
    /// `gen` for the new source, so an op at or below it is the old one's.
    speech_gen: Option<u64>,
    audio_track: Option<String>,
    speech_floor: Option<u64>,
    /// The start's progress when the source starting now began, and when
    /// it began (`start`).
    start_base: f32,
    source_since: mq_rt::Instant,
    /// Torrents of this view that did not start (no details in time, a
    /// stall, the deadline), by lowercase info hash: another source of one
    /// is skipped at once. "Try again" clears it.
    #[cfg(feature = "torrent")]
    failed_hashes: Vec<String>,
    /// The next torrent candidates' details, fetched while the current one
    /// waits (plans/research/start-latency.md 4.1).
    #[cfg(feature = "torrent")]
    ahead: Vec<Ahead>,
    /// Cancelled when the view closes: each fetch ahead then removes the
    /// torrent it added unless a start took it.
    #[cfg(feature = "torrent")]
    closing: tokio_util::sync::CancellationToken,
    /// Every torrent this view started, from the moment `add_magnet`
    /// answered: a policy closure pauses them all, a lease adopted or not.
    #[cfg(feature = "torrent")]
    torrents: Vec<mq_engine::TorrentHandle>,
    /// The torrent file playing, and its length: the player's duration
    /// gives the engine its exact rate (`report_duration`).
    #[cfg(feature = "torrent")]
    rate_of: Option<(mq_engine::TorrentHandle, usize, u64)>,
    /// Where the torrent attempt that just failed died, as the report's word
    /// (`stage_word`, `noDetails`); taken by the report of that attempt.
    #[cfg(feature = "torrent")]
    open_stage: Option<&'static str>,
    /// The playing torrent's claim, and the one a reopen holds through its
    /// back-off: the swarm stays loaded, peers and all, until the reopen's
    /// own lease claims it again (review r1).
    #[cfg(feature = "torrent")]
    claim: Option<mq_engine::Claim>,
    #[cfg(feature = "torrent")]
    held: Option<mq_engine::Claim>,
    /// The player's last reported pause, sent to the engine on a change.
    paused: bool,
    /// The last report moved on by a step of playback (not a seek, not a
    /// pause): a stall from there may move to the next version.
    advancing: bool,
    /// The current stall (bumped at each start and end of one), and
    /// whether this play already moved on for one (at most once).
    stall: u64,
    stall_moved: bool,
    /// The generation the stall now on began with: a repeated
    /// `stalled(true)` while it lasts keeps its clock.
    stall_on: Option<u64>,
    /// The position the stall now on began at: only a report past it
    /// plays on.
    stall_at: u64,
    /// The playing source's steady stalls: the progress (`played_ms`) each
    /// began at and how long it lasted (plans/stream-ranking.md 10).
    stutter: Vec<(u64, Duration)>,
    /// The steady stall on: its progress and the instant it began.
    stall_from: Option<(u64, Instant)>,
    /// The button's report went for the steady stall on (`watch_stall`):
    /// its end or a close at its frame is not a second one
    /// (plans/player-reports-picker.md R7, once per stall).
    stall_told: bool,
    /// The release a Resume plays (the title's remembered one, with a
    /// resume point): a stall never moves it.
    resume_key: Option<String>,
    /// The source that played and failed mid-play, being opened again
    /// before any other (plans/firetv-midplay-failure-2026-12-12.md 4.1).
    recover: Option<Recover>,
    /// Reopens in this view, all sources: at most `REOPENS`, so a source
    /// that keeps dropping cannot hold the view for ever.
    reopens: u8,
    /// The source that last played past its start in this view: "Try
    /// again" starts with it.
    last_played: Option<ParsedStream>,
    /// The debrid link the playing source streams from: forgotten by the
    /// resolver when the source is reopened, so the store gives a new one.
    debrid_link: Option<String>,
}

/// A source being opened again after it failed mid-play.
#[derive(Clone, Copy, Debug)]
struct Recover {
    /// Its candidate: a key names a version, not one of its sources.
    idx: usize,
    /// Its reopens so far.
    tries: u8,
    /// The back-off the resolve sleeps before it opens it.
    wait: Option<Duration>,
    /// It was adopted again, and how long it has played since, forward
    /// steps of playback only: `PLAYED_PAST_START` of it is played on.
    adopted: bool,
    played: u64,
    /// What dropped it first, for the outcome's report, and whether a stall
    /// did: spent, a stall leaves the version as `move_stalled` does.
    kind: &'static str,
    from_stall: bool,
}

pub struct PlaybackView {
    core: Core,
    target: Arc<PlayTarget>,
    /// The playlist formats the player plays (its caps).
    plays: Arc<[Format]>,
    snapshot: SharedObservable<PlaybackSnapshot>,
    state: Arc<Mutex<State>>,
    /// The resolve task and its run.
    task: Arc<TaskSlot>,
    /// The Trakt session; dropped after the last save, which sends the stop.
    trakt: Option<crate::trakt::Scrobble>,
    /// A kids policy refused the target: the view does no work.
    denied: bool,
    /// Counted as a play while it is open (Home's Continue Watching waits
    /// for its end, `watch_continue`).
    _playing: crate::core::Playing,
}

impl State {
    fn new(candidates: Vec<ParsedStream>, resume_ms: Option<u64>) -> Self {
        Self {
            play: PlaySession::default(),
            known_duration_ms: None,
            runtime_s: None,
            saved_resume_ms: resume_ms,
            snapshot: PlaybackSnapshot {
                phase: PlaybackPhase::Resolving,
                url: None,
                key: None,
                attempt: 0,
                manifest: false,
                filename: None,
                size_bytes: None,
                resume_ms,
                attempts: Vec::new(),
                subtitles: Vec::new(),
                subtitles_pending: false,
                subtitle_notes: Vec::new(),
                auto_subtitle: None,
                auto_second_subtitle: None,
                spoken_language: None,
                start_subtitle_failed: false,
                audio_description: false,
                listen: false,
                audio_languages: Vec::new(),
                next: None,
                binge_group: None,
                segments: Vec::new(),
                next_at_ms: None,
                trakt: crate::trakt::TraktPlayback::Off,
                trying: None,
                offer: None,
                retries: 0,
                start: None,
                moved: None,
                choose_another: false,
                reopened: false,
                empty: None,
                start_budget_ends_at: None,
                container: None,
                audio: Vec::new(),
                engine: None,
                deck: None,
            },
            tried: candidates.iter().map(|c| c.key.clone()).collect(),
            first: candidates.clone(),
            start_at: None,
            tries: 0,
            loading_since: mq_rt::Instant::now(),
            failed_as: None,
            report_attempts: Vec::new(),
            candidates,
            next: 0,
            version_failed: None,
            moves: 0,
            down_hosts: HashSet::new(),
            unanswered: None,
            link_fault: None,
            hops: 0,
            failed_on: None,
            left_because: None,
            progressed: false,
            reported_ms: None,
            played_ms: 0,
            playhead: None,
            rate: None,
            retry_until: None,
            lease: None,
            streaming: None,
            network: None,
            in_use: None,
            local_tried: false,
            local_open: false,
            run: 0,
            closed: false,
            pick: None,
            patient: false,
            dead: Dead::default(),
            sampled: false,
            last: None,
            saved_at: None,
            dirty: false,
            deck_form: mq_deck::DeckForm::Tv,
            auto_next: false,
            deck_task: None,
            deck_run: 0,
            deck_done: false,
            zap_at: None,
            zap_held: false,
            zap_played_ms: 0,
            held_stream: None,
            trakt_kept: None,
            source: 0,
            lookup: None,
            segments_task: None,
            order: HashMap::new(),
            playing: OwnedPlaying::default(),
            subtitle_picked: false,
            start_settled: false,
            start_wants: None,
            start_tried: HashSet::new(),
            first_picked: None,
            second_settled: false,
            second_picked: false,
            delay: Vec::new(),
            chosen: [None, None],
            edits: HashMap::new(),
            staged: HashMap::new(),
            listened: HashSet::new(),
            speech_gen: None,
            audio_track: None,
            speech_floor: None,
            start_base: 0.0,
            source_since: mq_rt::Instant::now(),
            languages: Vec::new(),
            device_language: None,
            #[cfg(feature = "torrent")]
            failed_hashes: Vec::new(),
            #[cfg(feature = "torrent")]
            ahead: Vec::new(),
            #[cfg(feature = "torrent")]
            closing: tokio_util::sync::CancellationToken::new(),
            #[cfg(feature = "torrent")]
            torrents: Vec::new(),
            #[cfg(feature = "torrent")]
            rate_of: None,
            #[cfg(feature = "torrent")]
            open_stage: None,
            #[cfg(feature = "torrent")]
            claim: None,
            #[cfg(feature = "torrent")]
            held: None,
            paused: false,
            advancing: false,
            stall: 0,
            stall_moved: false,
            stall_on: None,
            stall_at: 0,
            stutter: Vec::new(),
            stall_from: None,
            stall_told: false,
            resume_key: None,
            recover: None,
            reopens: 0,
            last_played: None,
            debrid_link: None,
        }
    }

    /// A steady stall begins `now`: how long it may last before it counts
    /// as one `STALL_MOVE` stall. That is `STALL_MOVE` less the steady
    /// stalls that began within the last `STUTTER_WINDOW` of playback
    /// progress, so a stutter loop counts as one long stall
    /// (plans/stream-ranking.md 10). Progress, not wall time: a loop spends
    /// about half its wall time stalled, so a wall-clock window never fills.
    fn stall_begins(&mut self, now: Instant) -> Duration {
        self.stall_from = Some((self.played_ms, now));
        self.stall_told = false;
        STALL_MOVE.saturating_sub(self.held())
    }

    /// The steady stall on, if any, ended `now`; whether the version still
    /// stutters: two or more held stalls make `STALL_MOVE` (one long stall
    /// that ended is over). A stall counts for at most `STALL_MOVE`: a
    /// pause inside one is wall time, not loading.
    fn stall_ends(&mut self, now: Instant) -> bool {
        if let Some((at, began)) = self.stall_from.take() {
            let raw = now.saturating_duration_since(began);
            if self.stall_report_due(raw) {
                report_drop(
                    captured(self),
                    Some("stall"),
                    self.playing(),
                    None,
                    self.played_ms,
                    Some(raw),
                    "",
                );
            }
            let lasted = raw.min(STALL_MOVE);
            self.stutter.push((at, lasted));
        }
        self.held() >= STALL_MOVE && self.stutter.len() > 1
    }

    /// Whether the steady stall on, `raw` long, is a report when it ends or
    /// the view closes: long enough, not a pause's wall time, and not
    /// already reported at the button.
    fn stall_report_due(&self, raw: Duration) -> bool {
        stall_is_reportable(raw, self.paused) && !self.stall_told
    }

    /// What a stall that has lasted `own` reports: the whole episode, the
    /// steady stalls held beside it plus this one (a stutter's last stall
    /// waits only what the held ones left of `STALL_MOVE`, and the viewer
    /// sat through all of them), at least `STALL_REPORT`.
    fn episode(&mut self, own: Duration) -> Duration {
        (self.held() + own).max(STALL_REPORT)
    }

    /// The version a move would go to now; none once `MAX_MOVES` are spent.
    fn next_version(&self) -> Option<NextVersion> {
        let pick = self.pick.as_ref().filter(|_| self.moves < MAX_MOVES)?;
        pick.next_version_off(&self.tried, self.failed_on.as_ref(), &self.down_hosts)
    }

    /// The start is over: a later move begins one of its own.
    fn end_budget(&mut self) {
        self.start_at = None;
        self.tries = 0;
        self.snapshot.start_budget_ends_at = None;
    }

    /// The player stopped for data at `position_ms`; whether the play was
    /// going on until then (a stall right after a seek or a pause was not).
    /// The apps report only after 5 s of unbroken play, so in a stutter of
    /// shorter bursts only the stalls say how far it played.
    fn stalls_at(&mut self, position_ms: u64) -> bool {
        let now = Instant::now();
        let Some((before, at)) = self.playhead.replace((position_ms, now)) else {
            return false;
        };
        // A reopen goes on from here, not from a report before the stutter.
        if self.reported_ms.is_some() {
            self.reported_ms = Some(position_ms);
        }
        let near = position_ms
            .checked_sub(before)
            .filter(|&step| step <= PLAYED_STEP.as_millis() as u64);
        let steady = self.advancing && near.is_some();
        let wall = now.saturating_duration_since(at);
        match near {
            Some(0) => {}
            Some(step) if steps_on(step, wall, self.rate.or(Some(1.0))) => {
                self.advancing = true;
                self.plays(step);
            }
            _ => self.advancing = false,
        }
        steady
    }

    /// The playing source played `step` ms further.
    fn plays(&mut self, step: u64) {
        self.played_ms += step;
        if self.zap_held {
            self.zap_played_ms += step;
        }
        let ready = self.snapshot.phase == PlaybackPhase::Ready;
        if let Some(r) = self.recover.as_mut().filter(|r| r.adopted && ready) {
            r.played += step;
        }
    }

    /// The source playing now: the candidate the last start took.
    fn playing(&self) -> Option<&ParsedStream> {
        self.next
            .checked_sub(1)
            .and_then(|i| self.candidates.get(i))
    }

    /// The steady stalls that began within the last `STUTTER_WINDOW` of
    /// playback progress, summed; older ones are let go.
    fn held(&mut self) -> Duration {
        let played = self.played_ms;
        let window = STUTTER_WINDOW.as_millis() as u64;
        self.stutter
            .retain(|&(at, _)| played.saturating_sub(at) <= window);
        self.stutter.iter().map(|&(_, lasted)| lasted).sum()
    }
}

/// A playback's `probe`: the source's failure, or `None` when it served.
pub type Probe = futures_util::future::BoxFuture<'static, Option<mq_server::Fault>>;

impl PlaybackView {
    /// `open_for` a player that plays HLS.
    pub fn open(core: &Core, candidates: Vec<ParsedStream>, target: PlayTarget) -> Self {
        Self::open_for(core, candidates, target, &[Format::Hls])
    }

    /// Opens the candidates in turn for a player that plays the playlist
    /// formats `plays` names (`VersionsView::plays`): a playlist it cannot
    /// play fails over like any source that does not open. Under a kids
    /// policy a target off the list, or a video not of its title, opens
    /// denied: no work, an empty snapshot, and `denied()` says so.
    pub fn open_for(
        core: &Core,
        candidates: Vec<ParsedStream>,
        target: PlayTarget,
        plays: &[Format],
    ) -> Self {
        Self::open_with(core, candidates, None, target, plays, None)
    }

    /// `open` as a zap starting at `zap_at`, with no Versions pick
    /// (`open_zap` is the apps' way in).
    pub fn open_zap_at(
        core: &Core,
        candidates: Vec<ParsedStream>,
        target: PlayTarget,
        zap_at: u64,
    ) -> Self {
        Self::open_with(core, candidates, None, target, &[Format::Hls], Some(zap_at))
    }

    fn open_with(
        core: &Core,
        candidates: Vec<ParsedStream>,
        pick: Option<crate::views::versions::PickHandle>,
        target: PlayTarget,
        plays: &[Format],
        zap_at: Option<u64>,
    ) -> Self {
        let denied = core.policy().kids()
            && !matches!(
                core.library().authorize(
                    core.profile(),
                    &target.kind,
                    &target.item_id,
                    Some(&target.video_id),
                ),
                Ok(Authorization::Authorized { .. })
            );
        if denied {
            let state = State::new(Vec::new(), None);
            return Self {
                core: core.clone(),
                snapshot: SharedObservable::new(state.snapshot.clone()),
                state: Arc::new(Mutex::new(state)),
                target: Arc::new(target),
                plays: plays.into(),
                task: Arc::default(),
                trakt: None,
                denied: true,
                _playing: core.playing(),
            };
        }
        let progress = core
            .library()
            .progress(core.profile(), &target.video_id)
            .ok()
            .flatten();
        // A zap starts where it was dealt, whatever was saved (plans/zap.md 1.2).
        let resume_ms = zap_at.or_else(|| resume_point(progress));
        let mut state = State::new(candidates, resume_ms);
        state.zap_at = zap_at;
        state.zap_held = zap_at.is_some();
        // The last session's length: a torrent's rate before the player
        // reports this one's (plans/streaming-window.md 2.2).
        state.known_duration_ms = progress.map(|(_, dur)| dur as u64).filter(|&d| d > 0);
        state.pick = pick;
        state.resume_key = resume_ms.filter(|_| zap_at.is_none()).and_then(|_| {
            stream_memory(core, &target)?["key"]
                .as_str()
                .map(str::to_owned)
        });
        state.snapshot.audio_languages = chosen_audio(core);
        let snapshot = SharedObservable::new(state.snapshot.clone());
        let shared = Arc::new(Mutex::new(state));
        #[cfg(feature = "torrent")]
        core.prepare_lane()
            .watch(Arc::downgrade(&shared), play_point);
        if lock(&shared).snapshot.audio_languages.is_empty() {
            spawn_original(core, &target, &shared, &snapshot);
        }
        let report = {
            let (shared, snapshot) = (Arc::downgrade(&shared), snapshot.clone());
            move |trakt| {
                if let Some(state) = shared.upgrade() {
                    let mut s = lock(&state);
                    // A held zap shows Trakt off and keeps the real state.
                    if s.zap_held {
                        s.trakt_kept = Some(trakt);
                        return;
                    }
                    s.snapshot.trakt = trakt;
                    snapshot.set(s.snapshot.clone());
                }
            }
        };
        let session = crate::trakt::ScrobbleTarget {
            kind: target.kind.clone(),
            item_id: target.item_id.clone(),
            video_id: target.video_id.clone(),
            name: target.name.clone().unwrap_or_default(),
        };
        let trakt = core.trakt_scrobble(session, Box::new(report));
        let view = Self {
            core: core.clone(),
            target: Arc::new(target),
            plays: plays.into(),
            snapshot,
            state: shared,
            task: Arc::default(),
            trakt,
            denied: false,
            _playing: core.playing(),
        };
        view.spawn_resolve();
        view
    }

    /// `open_for` the row the user picked in Versions: a source of it that
    /// fails is reported back to the pick.
    pub fn open_picked(
        core: &Core,
        pick: crate::views::versions::Pick,
        target: PlayTarget,
        plays: &[Format],
    ) -> Self {
        Self::open_zap(core, pick, target, plays, None)
    }

    /// `open_picked` as a zap when `zap_at` is set (plans/zap.md 1.2): it
    /// starts there, and writes no progress, Trakt or stream memory, and
    /// offers no next episode, until it has played `zap::HOLD_MS`.
    pub fn open_zap(
        core: &Core,
        pick: crate::views::versions::Pick,
        target: PlayTarget,
        plays: &[Format],
        zap_at: Option<u64>,
    ) -> Self {
        let view = Self::open_with(
            core,
            pick.candidates,
            Some(pick.handle),
            target,
            plays,
            zap_at,
        );
        let mut s = lock(&view.state);
        s.languages = pick.languages;
        s.device_language = pick.device_language;
        s.runtime_s = pick.runtime_s;
        drop(s);
        view
    }

    /// "Try again" once every source failed: the pick's own sources again
    /// from the first, patiently (no early cut), so a swarm that is only
    /// slow to start gets its chance, within one 3 minute budget for the
    /// whole run: each wait is cut to what is left, and when it is spent the
    /// run ends with the attempt "Tried again for 3 minutes" (via
    /// "Marquee"). Ignored unless the playback failed.
    pub fn retry(&self) {
        {
            let mut s = lock(&self.state);
            if s.snapshot.phase != PlaybackPhase::Failed || s.closed {
                return;
            }
            // A fresh start of the pick itself, after any moves on (code
            // review 2026-10-20 P1-1), each torrent with the full deadline.
            // The source that played goes first: what failed may have been
            // the moment (plans/firetv-midplay-failure-2026-12-12.md 4.1).
            // Only when it is one of the pick's own: another version's source
            // would carry its failures over to this version's chain.
            let last = s.last_played.clone().filter(|l| s.first.contains(l));
            let mut chain: Vec<ParsedStream> = last.iter().cloned().collect();
            let rest: Vec<ParsedStream> = (s.first.iter())
                .filter(|c| last.as_ref() != Some(*c))
                .cloned()
                .collect();
            chain.extend(rest);
            s.tried = chain.iter().map(|c| c.key.clone()).collect();
            s.candidates = chain;
            s.play.note("retry", None, None, None);
            s.recover = None;
            s.reopens = 0;
            s.snapshot.reopened = false;
            s.local_tried = false;
            s.retry_until = Some(mq_rt::Instant::now() + RETRY_BUDGET);
            s.start_at = None;
            s.tries = 0;
            s.failed_as = None;
            s.snapshot.empty = None;
            s.hops = 0;
            s.moves = 0;
            s.progressed = false;
            s.down_hosts.clear();
            s.unanswered = None;
            s.next = 0;
            s.version_failed = None;
            s.failed_on = None;
            s.left_because = None;
            s.snapshot.moved = None;
            s.patient = true;
            #[cfg(feature = "torrent")]
            s.failed_hashes.clear();
            // It starts where the play reached, not where the view opened
            // (Pixel walk 2026-11-09 L27: Sintel failed at 1:05 and Try
            // again went back to 0:13): every app starts the first source
            // after a failure at `resume_ms`.
            if let Some(at) = played_to(&s) {
                s.snapshot.resume_ms = Some(at);
            }
            s.snapshot.phase = PlaybackPhase::Resolving;
            s.snapshot.attempts.clear();
            s.snapshot.trying = None;
            s.snapshot.offer = None;
            s.snapshot.retries += 1;
            self.snapshot.set(s.snapshot.clone());
        }
        self.spawn_resolve();
    }

    /// The app's second player engine (`engine`, "aether") played the
    /// version playing after the first refused it: its next play here goes
    /// there first (`engine` in the snapshot). Kept per version and target
    /// on this device, never synced. Ignored before `ready` and for another
    /// version than `key`, as `report_duration` is.
    pub fn played_on(&self, key: &str, engine: &str) -> Result<(), String> {
        if engine != "aether" {
            return Err(format!("unknown engine: {engine}"));
        }
        let mut s = lock(&self.state);
        if s.snapshot.phase != PlaybackPhase::Ready || s.snapshot.key.as_deref() != Some(key) {
            return Ok(());
        }
        let played_for = (self.target.season, self.target.episode);
        let now = mq_library::hlc::now_ms();
        crate::speed::record_engine(self.core.library(), key, played_for, engine, now);
        s.snapshot.engine = Some(engine.to_owned());
        self.snapshot.set(s.snapshot.clone());
        Ok(())
    }

    /// The loading deck's context, given right after the open: the app's
    /// form (its trims and reading times) and whether the app's own
    /// autoplay opened this start (only the episode card then).
    pub fn deck_for(&self, form: mq_deck::DeckForm, auto_next: bool) {
        let mut s = lock(&self.state);
        s.deck_form = form;
        s.auto_next = auto_next;
    }

    /// Tests: whether a swarm that falls short would be cut at its first
    /// window now.
    #[doc(hidden)]
    pub fn may_cut_early(&self) -> bool {
        may_cut_early(&lock(&self.state))
    }

    /// Tests: how a "Try again" run would judge a torrent's start now: an
    /// early cut, the deadline and the cap.
    #[doc(hidden)]
    #[cfg(feature = "torrent")]
    pub fn start_rule(&self) -> (bool, bool, Duration, Duration) {
        let r = start_rule(&lock(&self.state));
        (r.windows, r.elsewhere, r.deadline, r.cap)
    }

    /// A kids policy refused the target at open.
    pub fn denied(&self) -> bool {
        self.denied
    }

    /// The kind and item id it plays, which a kids session's watcher
    /// checks against the list (plans/m11-kids.md 8).
    pub fn target(&self) -> (&str, &str) {
        (&self.target.kind, &self.target.item_id)
    }

    /// The title left the kids profile's list (plans/m11-kids.md 4.4, 8):
    /// the resolve stops (the subtitle hash reader with it), the position is
    /// saved, the lease drops (its URLs end and bodies being served stop),
    /// no lease is adopted again, and every torrent the view started is
    /// held for this profile with the `generation` the denial was read at
    /// (paused at once unless another profile is playing it). A failover
    /// after this does nothing.
    pub async fn stop_forbidden(&self, generation: u64) {
        if let Some((_, task)) = lock(&self.task).take() {
            task.abort();
        }
        self.save();
        let started = {
            let mut s = lock(&self.state);
            if let Some(task) = s.segments_task.take() {
                task.abort();
            }
            // A resolve still running reads this under the same lock: it
            // adopts no lease and starts no torrent after this.
            s.closed = true;
            #[cfg(feature = "torrent")]
            s.closing.cancel();
            release_all(&mut s);
            self.snapshot.set(s.snapshot.clone());
            #[cfg(feature = "torrent")]
            let started = std::mem::take(&mut s.torrents);
            #[cfg(not(feature = "torrent"))]
            let started: Vec<()> = Vec::new();
            started
        };
        #[cfg(feature = "torrent")]
        if !started.is_empty()
            && let Ok(engine) = self.core.torrent_engine().await
        {
            for torrent in started {
                if let Err(e) = engine
                    .pause_now(torrent, self.core.profile(), generation)
                    .await
                {
                    tracing::warn!("pausing a forbidden torrent: {e}");
                }
            }
        }
        #[cfg(not(feature = "torrent"))]
        let _ = (started, generation);
    }

    pub fn snapshot(&self) -> PlaybackSnapshot {
        self.snapshot.get()
    }

    pub fn subscribe(
        &self,
    ) -> (
        PlaybackSnapshot,
        Pin<Box<dyn Stream<Item = Vec<PlaybackSnapshot>> + Send>>,
    ) {
        (
            self.snapshot.get(),
            snapshots(self.snapshot.subscribe(), FRAME),
        )
    }

    /// The player could not open or keep playing the source `failed` (the
    /// snapshot's `attempt`; `None` means the current one): drop it and move
    /// to the next candidate. A late report about a source already given up
    /// on is ignored, so it never drops the one playing now, even when both
    /// have one `key`.
    ///
    /// `kind`, `status` and `error` are what the player reports; the attempt
    /// list gets the core's words for them (`mq_server::failure_words`).
    /// `probe` (plans/webos.md 3.4): how the playing source answers one
    /// byte now, for a player that cannot say why it failed. `None` when
    /// `attempt` is not the playing one (another source plays now).
    pub fn probe(&self, attempt: Option<u64>) -> Option<Probe> {
        let s = lock(&self.state);
        if attempt.is_some_and(|a| a != s.snapshot.attempt) {
            return None;
        }
        s.lease.as_ref().map(Lease::probe)
    }

    /// What the app's player saw (`telemetry` on its progress, stall and
    /// failure commands): taken in for the attempt playing now, before the
    /// command itself, so a failure's report carries it.
    pub fn app_telemetry(&self, telemetry: &serde_json::Value) {
        let Ok(telemetry) = serde_json::from_value::<AppTelemetry>(telemetry.clone()) else {
            return;
        };
        let mut s = lock(&self.state);
        if telemetry.attempt == Some(s.snapshot.attempt) && !s.closed {
            s.play.app(telemetry);
        }
    }

    pub fn fail_over(
        &self,
        failed: Option<u64>,
        kind: Option<&str>,
        status: Option<u16>,
        error: &str,
    ) {
        // A player calls a segment or file the source failed a format or
        // decode error (Chrome's own HLS, AVPlayer): the stream server saw
        // the source fail, so that is what failed, never the device.
        let fault = matches!(
            kind,
            None | Some("decode" | "picture" | "unreadable" | "other")
        )
        .then(|| lock(&self.state).lease.as_ref()?.source_failure())
        .flatten();
        let (kind, status) = fault.map_or((kind, status), |(k, s)| (Some(k), s));
        let player_said = error;
        let error = mq_server::failure_words(kind, status, error);
        let error = error.as_str();
        // A download's own file that fails goes on to the same version
        // online, also when the addons answered only after it was picked
        // (plans/offline-downloads.md 4.12.3). Read outside the playback's
        // lock, as the pick's view is.
        let online = {
            let s = lock(&self.state);
            match (s.local_open, s.snapshot.key.clone(), s.pick.clone()) {
                (true, Some(key), Some(pick)) => Some((key, pick)),
                _ => None,
            }
        }
        .map(|(key, pick)| pick.online(&key))
        .unwrap_or_default();
        // A torrent the player starved on, remembered as slow outside the lock.
        #[cfg(feature = "torrent")]
        let starved: Option<String>;
        let (failed, pick, kept, local) = {
            let mut s = lock(&self.state);
            let other = failed.is_some_and(|failed| failed != s.snapshot.attempt);
            // A stopped view opens no other source (a debrid one would
            // reach the account for a title off the list).
            if s.snapshot.phase != PlaybackPhase::Ready || other || s.closed {
                return;
            }
            let word = kind
                .filter(|k| mq_reports::WORDS.contains(k))
                .unwrap_or("other");
            s.play.note("drop", None, Some(word), status);
            // A source that played and failed for a passing reason is opened
            // again, the same one at the same position, before anything is
            // listed or remembered against it
            // (plans/firetv-midplay-failure-2026-12-12.md 4.1).
            if let Some(idx) = s.next.checked_sub(1)
                && passing(kind, status, s.debrid_link.is_some())
                && may_reopen(&s, idx)
            {
                let link = s.debrid_link.clone();
                let stream = s.candidates.get(idx).cloned();
                let played_ms = s.played_ms;
                #[cfg(feature = "torrent")]
                let torrent = s.rate_of.map(|(t, ..)| t);
                #[cfg(not(feature = "torrent"))]
                let torrent = ();
                s.run += 1;
                begin_reopen(&mut s, idx, true, static_kind(kind));
                let session = captured(&mut s);
                self.snapshot.set(s.snapshot.clone());
                drop(s);
                if let (Some(link), Some(resolver)) = (link, self.core.debrid()) {
                    resolver.forget(&link);
                }
                report_swarm_drop(
                    &self.core,
                    torrent,
                    (kind, stream, status, played_ms),
                    session,
                    None,
                    player_said,
                );
                self.spawn_resolve();
                return;
            }
            // Its reopens are spent, or this failure is not the moment's:
            // the rules below take it as they take any source that played.
            let spent = end_reopen(&mut s, false);
            // The running task's work for this source ends here.
            s.run += 1;
            let local = s.local_open;
            let progressed = s.progressed;
            // What follows, this version's or another's, goes on from here.
            // A drop near the end too: only a new play begins anew there.
            if s.played_ms > 0
                && let Some((at, _)) = (s.last).filter(|&(_, dur)| !off_runtime(s.runtime_s, dur))
            {
                s.snapshot.resume_ms = Some(at);
            }
            // It played, however briefly: what follows is a start of its own.
            // One that never played stays within the first start's budget.
            if s.played_ms > 0 {
                s.end_budget();
            }
            // The source that failed, before a starved swarm moves the
            // cursor past its other sources (review r1).
            let failed = s
                .next
                .checked_sub(1)
                .and_then(|i| s.candidates.get(i))
                .cloned();
            #[cfg(feature = "torrent")]
            {
                starved = swarm_starved(&mut s, kind.map(|k| (k, status)));
            }
            // A starved swarm says nothing of a link or the network.
            #[cfg(feature = "torrent")]
            let swarm = starved.is_some();
            #[cfg(not(feature = "torrent"))]
            let swarm = false;
            if let Some(stream) = &failed {
                let fault = drop_fault(kind, status).filter(|_| !local && !swarm);
                source_fault(&mut s, stream, fault);
            }
            release_all(&mut s);
            if local && s.next >= s.candidates.len() {
                s.candidates.extend(online);
            }
            if let Some(stream) = &failed {
                s.snapshot.attempts.push(attempt(stream, error));
                s.play.source_left("failed");
                if s.report_attempts.len() < 5 {
                    s.report_attempts.push(report_attempt(stream, kind, status));
                }
            }
            leave_stalled(&self.core, &mut s, spent);
            // The player could not decode it before it ever played (Apple
            // reports a frame that never came this way): the version's own
            // failure, and this device remembers it. A decode error after
            // good playback is not the version's (code review 2026-10-20
            // P2-2).
            let decode = kind == Some("decode") && !s.progressed;
            // A decoder that cannot play a file on this device is ours to
            // fix, and so is a source that dropped after it had played: one
            // report each (plans/player-reports-picker.md R1). A failure
            // before it played is in the `failed()` report when every source
            // fails.
            if (kind == Some("decode") || progressed)
                && let Some(stream) = &failed
            {
                let captured = captured(&mut s);
                report_drop(
                    captured,
                    kind,
                    Some(stream),
                    status,
                    s.played_ms,
                    None,
                    player_said,
                );
            }
            // An audio output that failed on the version's own bitstream (a
            // format this device passes through, E-AC-3 to a receiver that
            // will not take it) before the source played at all is the
            // version's for this playback: the next version takes another
            // audio codec, and nothing is kept. Decoded audio failing, or an
            // output failing once playing (a route change), is the moment's.
            let caps = s.pick.as_ref().map(|p| &p.caps);
            let passed = failed.as_ref().zip(caps).is_some_and(|(st, caps)| {
                st.release
                    .audio
                    .iter()
                    .any(|a| caps.passthrough.contains(a))
            });
            let audio = kind == Some("audio") && s.reported_ms.is_none() && passed;
            let mut follows = false;
            // A download's own file: its online copy is tried next, never
            // skipped as the version's (code review r2 N4).
            if (decode || audio) && !local {
                s.version_failed = Some(NOT_HERE);
                s.failed_on = failed.as_ref().map(|st| {
                    let release = st.release.clone();
                    if decode {
                        FailedOn::Decode(release)
                    } else {
                        FailedOn::Audio(release)
                    }
                });
                // The version's other sources carry the same file, codecs
                // and all: when another version follows, it starts at once.
                follows = s.pick.as_ref().is_some_and(PickHandle::recommended)
                    && s.next_version().is_some();
                if follows {
                    s.next = s.candidates.len();
                }
            }
            note_failure(&mut s);
            s.snapshot.phase = PlaybackPhase::Resolving;
            s.snapshot.key = None;
            s.snapshot.moved = None;
            s.snapshot.subtitles_pending = false;
            clear_segments(&mut s);
            self.snapshot.set(s.snapshot.clone());
            // A decode failure is kept against the failed source, and against
            // every source of the version when they are skipped for the next
            // version (the same file). Another source that is tried and plays
            // must not read as one that did not.
            let kept: Vec<String> = match &failed {
                // The download's own file failing is that file's fault, not
                // the version's: nothing is learned (code review r2 N4).
                _ if local => Vec::new(),
                Some(_) if decode && follows => {
                    s.candidates.iter().map(|c| c.key.clone()).collect()
                }
                Some(stream) if decode => vec![stream.key.clone()],
                _ => Vec::new(),
            };
            (failed, s.pick.clone(), kept, local && !progressed)
        };
        // The download's own file did not play at all: it reads "Try again",
        // and the player goes on to the same version online (plans/offline-
        // downloads.md 4.8, code review r1 m4). After good playback a
        // hiccup leaves the file as it is (code review r2 N2).
        if local && matches!(kind, Some("unreadable" | "decode")) {
            self.core.downloads().bad_file(
                &self.target.item_id,
                &self.target.video_id,
                kind == Some("unreadable"),
            );
        }
        // Written and reported outside the playback's lock.
        #[cfg(feature = "torrent")]
        if let Some(hash) = &starved {
            crate::speed::record_slow(self.core.library(), hash, mq_library::hlc::now_ms());
        }
        if let Some(stream) = &failed {
            let now = mq_library::hlc::now_ms();
            for key in &kept {
                crate::speed::record_did_not_play(self.core.library(), key, now);
            }
            if let Some(pick) = &pick {
                pick.failed(&stream.key);
            }
        }
        self.spawn_resolve();
    }

    /// The user picked a subtitle track (`url`), or turned subtitles off
    /// (`None`): nothing is turned on for them again in this playback
    /// (`autoSubtitle` clears), and the title remembers the choice, the
    /// track's language or Off, for its next plays. A track's language also
    /// goes first in the profile's subtitle languages, so the next titles
    /// start with it; Off stays the title's own. A track inside the video
    /// file comes as its `language` code with no `url`, and counts as a
    /// core track of that language; a code the core does not know (`und`)
    /// only clears `autoSubtitle`. A kids profile's preferences stay as the
    /// owner left them (plans/m11-kids.md): its picks are its titles' own.
    pub fn subtitle_chosen(&self, url: Option<&str>, language: Option<&str>) {
        use crate::languages::{is_known, primary};
        let mut s = lock(&self.state);
        let choice = match (url, language) {
            (Some(url), _) => s
                .snapshot
                .subtitles
                .iter()
                .find(|t| t.url == url)
                .map(|t| t.language.clone()),
            (None, Some(code)) => {
                Some(crate::languages::language(code).tag).filter(|tag| is_known(primary(tag)))
            }
            (None, None) => Some(OFF.to_owned()),
        };
        s.subtitle_picked = true;
        s.chosen[0] = url.map(str::to_owned);
        s.first_picked = choice.clone().filter(|c| c != OFF);
        let failed = std::mem::take(&mut s.snapshot.start_subtitle_failed);
        let first = s.snapshot.auto_subtitle.take().is_some() || failed;
        // The first line changed: the second follows it (never one language twice).
        if decide_second(&mut s) | first | relisten(&mut s) {
            self.snapshot.set(s.snapshot.clone());
        }
        let binge_group = s.snapshot.binge_group.clone();
        drop(s);
        let Some(choice) = choice else {
            return;
        };
        if choice != OFF
            && !self.core.policy().kids()
            && let Some(next) = picked_first(&self.core.prefs().subtitle_languages, &choice)
        {
            let patch = serde_json::json!({ "subtitleLanguages": next });
            if let Err(e) = self.core.set_prefs(&patch) {
                tracing::warn!("subtitle language not kept: {e}");
            }
        }
        self.remember(binge_group, |memory| memory["subtitle"] = choice.into());
    }

    /// The viewer picked the core's track `url` as the second subtitle line,
    /// or turned it off (`None`), plans/dual-subtitles.md 3.1:
    /// `autoSecondSubtitle` clears and stays null for this play. The
    /// profile's `secondSubtitle` becomes `"audio"` when `spoken` (the
    /// Spoken language row), else the track's language; Off clears it. A
    /// kids profile's preferences stay as the owner left them: its pick
    /// lasts this play.
    pub fn second_subtitle_chosen(&self, url: Option<&str>, spoken: bool) {
        use crate::languages::{is_known, primary};
        let mut s = lock(&self.state);
        // A URL that is none of the core's tracks changes nothing.
        let language = match url {
            Some(url) => match s.snapshot.subtitles.iter().find(|t| t.url == url) {
                Some(t) => Some(t.language.clone()),
                None => return,
            },
            None => None,
        };
        s.second_picked = true;
        s.chosen[1] = url.map(str::to_owned);
        if s.snapshot.auto_second_subtitle.take().is_some() | relisten(&mut s) {
            self.snapshot.set(s.snapshot.clone());
        }
        drop(s);
        let wanted = match language {
            None => None,
            Some(_) if spoken => Some(AUDIO.to_owned()),
            // A language the core does not know (`und`) is kept for this play only.
            Some(tag) if !is_known(primary(&tag)) => return,
            Some(tag) => Some(tag),
        };
        if self.core.policy().kids() || self.core.prefs().second_subtitle == wanted {
            return;
        }
        if let Err(e) = self
            .core
            .set_prefs(&serde_json::json!({ "secondSubtitle": wanted }))
        {
            tracing::warn!("second subtitle line not kept: {e}");
        }
    }

    /// The viewer settled the timing of the core's track `url` at `ms` (the
    /// stepper's value, within a minute either way) and `ratio` (the
    /// track's current one when `None`): the title remembers it for the
    /// playing version and video and that track, at most two tracks (one
    /// per line), and the track starts there on the next play. The track's
    /// automatic timing (`(0, 1)` without one) forgets it.
    pub fn subtitle_delay(&self, url: &str, ms: i64, ratio: Option<f64>) {
        let ms = ms.clamp(-MAX_DELAY_MS, MAX_DELAY_MS) as i32;
        let mut s = lock(&self.state);
        let Some((origin, current, automatic, has_timing)) = s
            .snapshot
            .subtitles
            .iter()
            .find(|t| t.url == url)
            .map(|t| (t.origin.clone(), t.ratio, automatic(t), t.timing.is_some()))
        else {
            return;
        };
        *s.edits.entry(url.to_owned()).or_default() += 1;
        let Some(key) = s.snapshot.key.clone() else {
            return;
        };
        let ratio = ratio.map_or(current, mq_server::known_ratio);
        // An exact entry stays exact until this play's automatic timing
        // comes: before it, (1, 0) is only a placeholder and a press keeps
        // the ratio the viewer chose.
        let was_exact = s.delay.iter().any(|k| k.origin == origin && k.exact);
        // The track's own entry goes; another pair puts it first, the older
        // of the other two out. Another track's own pair (the app sends the
        // active one's on close) forgets nothing.
        let mut delay: Vec<Kept> = s
            .delay
            .iter()
            .filter(|k| k.origin != origin)
            .cloned()
            .collect();
        if (ratio, ms) != automatic || (was_exact && !has_timing) {
            // Before the automatic timing came, the ratio is not yet one
            // the viewer saw: the entry keeps its offset and takes the
            // automatic ratio when it comes, as an older core's does,
            // unless it replaces an exact one.
            let kept = Kept {
                origin: origin.clone(),
                ratio,
                offset_ms: ms,
                exact: has_timing || was_exact,
            };
            delay.insert(0, kept);
            delay.truncate(2);
        }
        // The same values again (the close resends them): no write, no sync.
        if delay == s.delay {
            return;
        }
        s.delay = delay.clone();
        for t in &mut s.snapshot.subtitles {
            (t.ratio, t.delay_ms) = applied(&delay, t);
        }
        relisten(&mut s);
        self.snapshot.set(s.snapshot.clone());
        let binge_group = s.snapshot.binge_group.clone();
        drop(s);
        let video_id = self.target.video_id.clone();
        self.remember(binge_group, |memory| {
            let Some(memory) = memory.as_object_mut() else {
                return;
            };
            // Both keys from the list: an entry for another version or
            // video goes, as the list holds this play's only.
            for (at, name) in [DELAY, DELAY_BEFORE].into_iter().enumerate() {
                match delay.get(at) {
                    Some(kept) => {
                        let mut entry = serde_json::json!({
                            "key": key, "videoId": video_id, "origin": kept.origin,
                            "ratio": kept.ratio, "offsetMs": kept.offset_ms,
                        });
                        if kept.exact {
                            entry["exact"] = true.into();
                        }
                        memory.insert(name.into(), entry);
                    }
                    None => {
                        memory.remove(name);
                    }
                }
            }
        });
    }

    /// Rewrites the title's stream memory with `change`.
    fn remember(&self, binge_group: Option<String>, change: impl FnOnce(&mut serde_json::Value)) {
        // ponytail: a held zap's subtitle choice holds for this play only and is not kept for the title
        // (plans/zap.md 1.2); kept and written at the lift if anyone misses it.
        if lock(&self.state).zap_held {
            return;
        }
        let library = self.core.library();
        let mut memory: serde_json::Value = library
            .stream_memory(self.core.profile(), &self.target.item_id)
            .ok()
            .flatten()
            .and_then(|m| serde_json::from_str(&m).ok())
            .filter(serde_json::Value::is_object)
            .unwrap_or_else(|| serde_json::json!({}));
        change(&mut memory);
        if let Err(e) = library.set_stream_memory(
            self.core.profile(),
            &self.target.item_id,
            binge_group.as_deref(),
            &memory.to_string(),
            self.core.clock(),
        ) {
            tracing::warn!("subtitle memory not written: {e}");
        }
    }

    /// A `speech` op, for the audio reference of the source playing
    /// (decision 11): earshot runs on the chunk inline. An app that cannot
    /// tap is logged as `audio unavailable` and stops the audio source.
    pub fn speech(&self, op: &mq_server::speech::Op) {
        let slot = {
            let mut s = lock(&self.state);
            admit_speech(&mut s, op)
                .then(|| s.lease.as_ref().map(|l| l.subtitles()))
                .flatten()
        };
        if let Some(slot) = slot {
            slot.speech(op);
        }
    }

    /// The player knows the duration of the version `key`: look its skip
    /// segments up. Reports for another version, durations under a minute or
    /// over six hours, and repeats within 2 percent are ignored; a larger
    /// correction looks up again.
    pub fn report_duration(&self, key: &str, duration_ms: u64) {
        if !(60_000..=6 * 3_600_000).contains(&duration_ms) {
            return;
        }
        let t = &self.target;
        let Some(target) = Target::from_ids(&t.kind, &t.item_id, &t.video_id) else {
            return;
        };
        let mut s = lock(&self.state);
        {
            if s.snapshot.phase != PlaybackPhase::Ready || s.snapshot.key.as_deref() != Some(key) {
                return;
            }
            if let Some((source, known)) = s.lookup
                && source == s.source
                && known.abs_diff(duration_ms) * 50 <= known
            {
                return;
            }
        }
        #[cfg(feature = "torrent")]
        if let Some((torrent, file, len)) = s.rate_of {
            let core = self.core.clone();
            let metered = core.network() == crate::speed::Network::Cellular;
            mq_rt::spawn(async move {
                if let Ok(engine) = core.torrent_engine().await {
                    let rate = len * 1000 / duration_ms;
                    let _ = engine.set_rate(torrent, file, rate, metered).await;
                }
            });
        }
        let lookup = (s.source, duration_ms);
        s.lookup = Some(lookup);
        if !s.snapshot.segments.is_empty() || s.snapshot.next_at_ms.is_some() {
            s.snapshot.segments.clear();
            s.snapshot.next_at_ms = None;
            self.snapshot.set(s.snapshot.clone());
        }
        // Spawning does not block, so it happens under the lock.
        let task = mq_rt::spawn(find_segments(
            self.core.clone(),
            self.state.clone(),
            self.snapshot.clone(),
            target,
            lookup,
        ));
        if let Some(old) = s.segments_task.replace(task) {
            old.abort();
        }
    }

    /// The rate the player plays at, film ms per wall ms (`progress`'s
    /// `rate`): what a step between reports should cover, and the subtitle
    /// playhead's rate. A rate no player plays at is not taken.
    pub fn report_rate(&self, rate: f64) {
        if rate.is_finite() && rate > 0.0 {
            lock(&self.state).rate = Some(rate);
        }
    }

    /// Player position report, `paused` when the player is paused. Saved at
    /// most every few seconds; the last report is always saved when the
    /// view closes. Trakt gets start and pause from it.
    pub fn report_progress(&self, position_ms: u64, duration_ms: u64, paused: bool) {
        // No progress row for a title off the kids list.
        if self.denied {
            return;
        }
        // A file far off the title's runtime is another title (a plugin's
        // link to the wrong film, QA r1 Q5 row 23): it plays on, but its
        // position is not this title's progress, here or on Trakt.
        let (off, held) = {
            let s = lock(&self.state);
            (off_runtime(s.runtime_s, duration_ms), s.zap_held)
        };
        // Nor is a held zap's (plans/zap.md 1.2).
        if let Some(trakt) = self.trakt.as_ref().filter(|_| !off && !held) {
            trakt.progress(position_ms, duration_ms, paused);
        }
        // A torrent that plays past the start keeps up again: written outside
        // the lock, once (plans/swarm-speed.md v2).
        let mut kept_up: Option<String> = None;
        // A zap's stream memory, written outside the lock as its hold lifts.
        let mut released: Option<(ParsedStream, Option<(usize, u64)>)> = None;
        let due = {
            let mut s = lock(&self.state);
            // The first report is where the source starts, not play.
            let before = s.playhead.filter(|_| s.reported_ms.is_some());
            let step = before
                .and_then(|(before, _)| position_ms.checked_sub(before))
                .filter(|&step| step > 0 && step <= PLAYED_STEP.as_millis() as u64);
            if let Some(step) = step {
                s.played_ms += step;
                if s.zap_held {
                    s.zap_played_ms += step;
                    if s.zap_played_ms >= crate::zap::HOLD_MS {
                        s.zap_held = false;
                        released = s.held_stream.take();
                        if let Some(trakt) = s.trakt_kept.take() {
                            s.snapshot.trakt = trakt;
                            self.snapshot.set(s.snapshot.clone());
                        }
                    }
                }
            }
            // A report at the frozen frame of a stall still on is not playing
            // on, though it is past the report before the stall (QA r5 Q5
            // row 17: the web's 5 s report after a stall ended its watcher).
            let frozen = s.stall_on == Some(s.stall) && position_ms <= s.stall_at;
            let now = Instant::now();
            let on = before
                .filter(|&(before, _)| position_ms > before)
                .is_some_and(|(before, at)| {
                    steps_on(
                        position_ms - before,
                        now.saturating_duration_since(at),
                        s.rate,
                    )
                });
            s.advancing = on && !paused && !frozen;
            s.playhead = Some((position_ms, now));
            // A paused network play holds no download; playing on holds
            // them again.
            if let Some(torrent) = &s.network {
                if paused {
                    s.streaming = None;
                } else if s.streaming.is_none() {
                    s.streaming = Some(self.core.downloads().streaming(torrent.as_deref()));
                }
            }
            // Playing on ends a stall whose `stalled(false)` never came: its
            // watcher stands down, and a later stall counts as new.
            if s.advancing && s.stall_on == Some(s.stall) {
                s.stall += 1;
                s.stall_on = None;
            }
            if s.advancing {
                let stutters = s.stall_ends(Instant::now());
                // No "Choose another version" over a video that plays,
                // unless it stutters: then the button stays until a minute
                // of playback holds less than `STALL_MOVE` of stalls.
                if s.snapshot.choose_another
                    && !stutters
                    && s.snapshot.phase == PlaybackPhase::Ready
                {
                    s.snapshot.choose_another = false;
                    self.snapshot.set(s.snapshot.clone());
                }
            }
            // The first frame plays on: the deck fades with the loading layer.
            if s.snapshot.phase == PlaybackPhase::Ready && s.advancing {
                s.deck_done = true;
                if end_deck(&mut s) {
                    self.snapshot.set(s.snapshot.clone());
                }
            }
            if s.snapshot.phase == PlaybackPhase::Ready && s.advancing {
                let played = s.played_ms;
                // Playing on ends a stall the player never said was over.
                s.play.stall(false);
                s.play.plays();
                s.play.played(played);
                s.play.duration(duration_ms);
                s.play.mark();
            }
            s.reported_ms = Some(position_ms);
            // A growing reference's late change waits for a gap between
            // lines where the player is (plans/2026-12-11-subtitle-timing-v2.md
            // decision 5).
            if let Some(lease) = &s.lease {
                lease
                    .subtitles()
                    .report_playhead(position_ms, s.advancing, s.rate);
            }
            // Only while it plays: an app may still report a source that
            // failed, and what is tried after it has not played.
            if s.snapshot.phase == PlaybackPhase::Ready
                && s.played_ms >= PLAYED_PAST_START.as_millis() as u64
            {
                if !s.progressed {
                    kept_up = s.network.clone().flatten();
                    // "Try again" starts with it.
                    s.last_played = s.playing().cloned();
                }
                s.progressed = true;
                s.end_budget();
                s.failed_as = None;
                s.moves = 0;
                s.down_hosts.clear();
            }
            // A reopened source that played on: its reopens are over, and
            // the next drop has every try again.
            let ready = s.snapshot.phase == PlaybackPhase::Ready;
            let advancing = s.advancing;
            if let Some(r) = s
                .recover
                .as_mut()
                .filter(|r| r.adopted && ready && advancing)
            {
                r.played += step.unwrap_or(0);
            }
            let past = PLAYED_PAST_START.as_millis() as u64;
            let played_on = s.recover.is_some_and(|r| r.adopted && r.played >= past);
            if played_on {
                end_reopen(&mut s, true);
                self.snapshot.set(s.snapshot.clone());
            }
            s.last = Some((position_ms, duration_ms));
            s.dirty = !off && !s.zap_held;
            // Nor where it starts (QA r2 Q5 row 10): the saved position is
            // gone once its length is known, and the apps go to its start. A
            // position a stall carried over to the next version stays.
            // A zap dealt past three quarters of a file shorter than its
            // guessed runtime starts it from 0 too (plans/zap.md 1.2).
            let late = s
                .zap_at
                .is_some_and(|at| crate::zap::too_late(at, duration_ms));
            if (off || late)
                && !s.progressed
                && s.snapshot.resume_ms.is_some()
                && s.snapshot.resume_ms == s.saved_resume_ms
            {
                s.snapshot.resume_ms = None;
                self.snapshot.set(s.snapshot.clone());
            }
            let changed = s.paused != paused;
            s.paused = paused;
            #[cfg(feature = "torrent")]
            if changed {
                // A paused window keeps filling its readahead
                // (plans/streaming-window.md 2.3).
                if let Some((torrent, ..)) = s.rate_of {
                    let core = self.core.clone();
                    mq_rt::spawn(async move {
                        if let Ok(engine) = core.torrent_engine().await {
                            let _ = engine.set_paused(torrent, paused).await;
                        }
                    });
                }
            }
            #[cfg(not(feature = "torrent"))]
            let _ = changed;
            s.saved_at.is_none_or(|t| t.elapsed() >= SAVE_EVERY)
        };
        if let Some((stream, played)) = &released {
            remember_stream(&self.core, &self.target, stream, *played);
        }
        if let Some(hash) = &kept_up {
            crate::speed::forget_slow(self.core.library(), hash);
        }
        if due {
            self.save();
        }
    }

    /// The player waits for data (`on`), or plays again, at `position_ms`
    /// (plans/play-every-version.md 2e). A stall that lasts `STALL_MOVE`
    /// moves to the ranking's next version, the position carried over, when
    /// it did not follow a seek or a pause, the version is the
    /// recommendation and not the Resume release, this play has not moved
    /// for a stall yet, and the network is reachable (a lost one waits).
    /// Otherwise "Choose another version" shows over the stalled frame.
    /// Only transitions count: a repeated `stalled(true)` while the same
    /// stall lasts keeps its clock. A stutter counts as one stall: a
    /// steady stall's `STALL_MOVE` is shortened by the steady stalls of the
    /// last minute of playback (`State::stall_begins`).
    pub fn stalled(&self, on: bool, position_ms: u64) {
        let mut s = lock(&self.state);
        if on {
            hold_playhead(&s, position_ms);
        }
        if on && s.stall_on == Some(s.stall) {
            return;
        }
        let stutters = s.stall_ends(Instant::now());
        s.stall += 1;
        let ready = s.snapshot.phase == PlaybackPhase::Ready && !s.closed;
        s.play.stall(on && ready);
        // The bytes keep their marks through a stall (no stale baseline).
        s.play.mark();
        if !on || s.snapshot.phase != PlaybackPhase::Ready || s.closed {
            // A stutter's button stays between its stalls (no flicker).
            if s.snapshot.choose_another && s.snapshot.phase == PlaybackPhase::Ready && !stutters {
                s.snapshot.choose_another = false;
                self.snapshot.set(s.snapshot.clone());
            }
            return;
        }
        // A stall right after a seek or a pause waits for data it had no
        // reason to have (bench EW-3: 17.2 s after a seek).
        let steady = s.stalls_at(position_ms);
        s.stall_on = Some(s.stall);
        s.stall_at = position_ms;
        // A new stall: nothing of it is reported yet (a non-steady one too).
        s.stall_told = false;
        // A stall after a seek or a pause is not part of a stutter either.
        let wait = if steady {
            s.stall_begins(Instant::now())
        } else {
            STALL_MOVE
        };
        let stall = Stalled {
            generation: s.stall,
            at: position_ms,
            steady,
            wait,
        };
        drop(s);
        let mover = Mover {
            core: self.core.clone(),
            target: self.target.clone(),
            plays: self.plays.clone(),
            state: Arc::downgrade(&self.state),
            snapshot: self.snapshot.clone(),
            task: self.task.clone(),
        };
        mq_rt::spawn(watch_stall(mover, stall));
    }

    fn save(&self) {
        let (position_ms, duration_ms, first) = {
            let mut s = lock(&self.state);
            let Some((pos, dur)) = s.last.filter(|_| s.dirty) else {
                return;
            };
            let first = s.saved_at.is_none();
            s.dirty = false;
            s.saved_at = Some(Instant::now());
            (pos, dur, first)
        };
        let saved = save_progress(
            &self.core,
            &self.target,
            position_ms,
            duration_ms,
            first,
            self.trakt.as_ref(),
        );
        if let Err(e) = saved {
            tracing::warn!("progress save failed: {e}");
        }
    }

    fn spawn_resolve(&self) {
        spawn_resolve(
            &self.core,
            &self.target,
            &self.plays,
            &self.state,
            &self.snapshot,
            &self.task,
        );
    }
}

/// The view's resolve task and its run.
type TaskSlot = Mutex<Option<(u64, JoinHandle<()>)>>;

/// The profile's audio languages as tags, most wanted first: a choice the
/// user made, which every start follows.
fn chosen_audio(core: &Core) -> Vec<String> {
    let mut tags: Vec<String> = Vec::new();
    for code in &core.prefs().streams.languages {
        let tag = crate::languages::language(code).tag;
        if !tags.contains(&tag) {
            tags.push(tag);
        }
    }
    tags
}

/// With no audio languages chosen, the title's original language becomes
/// `audioLanguages` once TMDB names it (kept from the title page, so
/// usually at once).
fn spawn_original(
    core: &Core,
    target: &PlayTarget,
    state: &Arc<Mutex<State>>,
    snapshot: &SharedObservable<PlaybackSnapshot>,
) {
    let (core, kind, item) = (core.clone(), target.kind.clone(), target.item_id.clone());
    let (state, snapshot) = (Arc::downgrade(state), snapshot.clone());
    mq_rt::spawn(async move {
        let original = core.original_language(&item, &kind).await;
        if let (Some(original), Some(state)) = (original, state.upgrade()) {
            let mut s = lock(&state);
            s.snapshot.audio_languages = vec![original];
            snapshot.set(s.snapshot.clone());
        }
    });
}

/// A new resolve run of the view, installed as its task.
fn spawn_resolve(
    core: &Core,
    target: &Arc<PlayTarget>,
    plays: &Arc<[Format]>,
    state: &Arc<Mutex<State>>,
    snapshot: &SharedObservable<PlaybackSnapshot>,
    slot: &TaskSlot,
) {
    let run = {
        let mut s = lock(state);
        s.run += 1;
        s.run
    };
    let task = mq_rt::spawn(resolve_next(
        core.clone(),
        target.clone(),
        plays.clone(),
        state.clone(),
        snapshot.clone(),
        run,
    ));
    install(slot, run, task);
}

/// A playing source's stall must last this long before it moves on, or
/// before "Choose another version" shows over the frame (2e).
const STALL_MOVE: Duration = Duration::from_secs(30);
/// A stall this long is an error report: a viewer saw the picture stop
/// (plans/player-reports-picker.md R6).
const STALL_REPORT: Duration = Duration::from_secs(8);
/// The steady stalls that began within this much playback progress count
/// toward `STALL_MOVE` together (plans/stream-ranking.md 10).
const STUTTER_WINDOW: Duration = Duration::from_secs(60);
/// The network is reachable when a peer of the playing torrent is
/// connected, or a source answers within this.
const REACH: Duration = Duration::from_secs(5);
/// Moves to another version before the card (`State::moves`).
const MAX_MOVES: u8 = 10;
/// Why a version was left mid-play, in the words of `moved`.
const STALLED: &str = "stopped loading here";
/// Reopens of one source that played, before the next source plays
/// (plans/firetv-midplay-failure-2026-12-12.md 4.1): a Wi-Fi dip of three
/// minutes on the owner's Fire TV ended a film 27 min in, and the swarm sent
/// again two minutes later.
const REOPEN_TRIES: u8 = 4;
/// The wait before each reopen of a source.
const REOPEN_BACKOFF: [Duration; REOPEN_TRIES as usize] = [
    Duration::from_secs(2),
    Duration::from_secs(5),
    Duration::from_secs(10),
    Duration::from_secs(20),
];
/// Reopens in one view, every source counted.
const REOPENS: u8 = 8;

/// A passing failure's kind as the closed word it is.
fn static_kind(kind: Option<&str>) -> &'static str {
    match kind {
        Some("timeout") => "timeout",
        Some("network") => "network",
        Some("stall") => "stall",
        Some("http") => "http",
        _ => "other",
    }
}

/// Whether a failure of a source that played may be the moment's: the
/// network, a timeout, a stall, or an HTTP answer that can pass (no status,
/// 403, 408, 429, 5xx). A debrid link takes any status: opening it again
/// asks the store for a fresh link. A plain link's 404 or 410 is the
/// link's.
fn passing(kind: Option<&str>, status: Option<u16>, debrid: bool) -> bool {
    match kind {
        Some("timeout" | "network" | "stall") => true,
        Some("http") => debrid || status.is_none_or(|s| matches!(s, 403 | 408 | 429 | 500..=599)),
        _ => false,
    }
}

/// Whether the candidate `idx`, which just failed for a passing reason, is
/// opened again: it played past its start in this view or is the one being
/// reopened, it is not a download's own file, and tries are left.
fn may_reopen(s: &State, idx: usize) -> bool {
    let tries = s.recover.filter(|r| r.idx == idx).map(|r| r.tries);
    !s.local_open
        && (s.progressed || tries.is_some())
        && tries.unwrap_or(0) < REOPEN_TRIES
        && s.reopens < REOPENS
}

/// The candidate `idx` is opened again, at the position it reached, after
/// its back-off when `back_off`: nothing is listed or remembered against it
/// (no attempt line, no slow or dead swarm, no failure to the pick). The
/// caller bumps `run` first, publishes, and starts the resolve.
fn begin_reopen(s: &mut State, idx: usize, back_off: bool, kind: &'static str) {
    #[cfg(feature = "torrent")]
    let held = s.claim.take().or_else(|| s.held.take());
    release_all(s);
    #[cfg(feature = "torrent")]
    {
        s.held = held;
    }
    let was = s.recover.filter(|r| r.idx == idx);
    let tries = was.map_or(0, |r| r.tries);
    s.recover = Some(Recover {
        idx,
        tries: tries + 1,
        wait: back_off.then(|| REOPEN_BACKOFF[usize::from(tries).min(REOPEN_BACKOFF.len() - 1)]),
        adopted: false,
        played: 0,
        kind: was.map_or(kind, |r| r.kind),
        // Any full stall in the reopens leaves the version once they are spent.
        from_stall: kind == "stall" || was.is_some_and(|r| r.from_stall),
    });
    s.reopens += 1;
    s.play.reopen(tries + 1);
    s.next = idx;
    if let Some(at) = s.reported_ms {
        s.snapshot.resume_ms = Some(at);
    }
    s.snapshot.reopened = true;
    end_deck(s);
    s.snapshot.phase = PlaybackPhase::Resolving;
    s.snapshot.key = None;
    s.snapshot.moved = None;
    s.snapshot.subtitles_pending = false;
    s.snapshot.choose_another = false;
    // The same file: its skip segments and Up Next stay (review r9).
}

/// The reopens of a source are over, played on or spent: one report says
/// which, with what dropped it first (plans/firetv-midplay-failure-2026-12-12.md
/// 4.4). Spent after a stall, the version is left as `move_stalled` leaves
/// it: the caller lists the source first. The reopens that ended.
fn end_reopen(s: &mut State, played_on: bool) -> Option<Recover> {
    let ended = s.recover.take()?;
    #[cfg(feature = "torrent")]
    {
        s.held = None;
    }
    s.snapshot.reopened = false;
    s.play.reopen_ended(played_on);
    let (kind, words) = if played_on {
        ("recovered", "same source played on after a reopen")
    } else {
        ("unrecovered", "same source failed every reopen")
    };
    let mut report = mq_reports::Report::new(mq_reports::Kind::Playback, mq_library::hlc::now_ms());
    report.context = Some(mq_reports::Context {
        failure_kind: Some(kind.into()),
        ..Default::default()
    });
    report.message = Some(words.into());
    report.attempts = (s.playing())
        .map(|p| report_attempt(p, Some(ended.kind), None))
        .into_iter()
        .collect();
    let (session, generation) = captured(s);
    report.session = Some(Box::new(session));
    crate::reports::push_captured(report, generation);
    Some(ended)
}

/// Spent reopens that a stall began: the version is left for the next, as
/// `move_stalled` leaves it (its other sources carry the same swarm), once
/// in this play, and its swarm, which stopped with the network up, is
/// remembered as stalled for a day (`remember_dead`, outside the lock).
fn leave_stalled(core: &Core, s: &mut State, ended: Option<Recover>) {
    let Some(r) = ended.filter(|r| r.from_stall) else {
        return;
    };
    s.stall_moved = true;
    s.play.source_left("stalled");
    s.version_failed = Some(STALLED);
    s.next = s.candidates.len();
    if let Some(Source::Torrent { info_hash, .. }) = s.candidates.get(r.idx).map(|c| &c.source) {
        let (core, hash) = (core.clone(), info_hash.clone());
        mq_rt::spawn(async move { remember_dead(&core, vec![hash]) });
    }
}

/// The debrid link a source streams from, which the resolver may hold:
/// a torrent or a client-resolve source served over HTTP with no install.
fn debrid_link(stream: &ParsedStream, upstream: &Upstream) -> Option<String> {
    match (upstream, &stream.source) {
        (
            Upstream::Http {
                url,
                addon_url: None,
                ..
            },
            Source::Torrent { .. } | Source::ClientResolve(_),
        ) => Some(url.clone()),
        _ => None,
    }
}

/// A reopen's own limit, whatever source it is: its open past this counts
/// as a try that failed.
const REOPEN_OPEN: Duration = Duration::from_secs(60);

/// One stall: its generation (`State::stall`), the position it began at,
/// whether it came during steady playback, and how long it may last.
#[derive(Clone, Copy)]
struct Stalled {
    generation: u64,
    at: u64,
    steady: bool,
    wait: Duration,
}

/// What a stall's watcher needs of the view to move it on.
struct Mover {
    core: Core,
    target: Arc<PlayTarget>,
    plays: Arc<[Format]>,
    state: std::sync::Weak<Mutex<State>>,
    snapshot: SharedObservable<PlaybackSnapshot>,
    task: Arc<TaskSlot>,
}

/// After its `wait` (`STALL_MOVE`, less a stutter's), a stall still on
/// moves to the next version when it may (`PlaybackView::stalled`) and the
/// network is reachable; while the network is lost it asks again every
/// `REACH`. A stall that may not move shows "Choose another version"
/// instead.
async fn watch_stall(m: Mover, stall: Stalled) {
    mq_rt::sleep(stall.wait).await;
    loop {
        let Some(state) = m.state.upgrade() else {
            return;
        };
        let (stream, torrent) = {
            let mut s = lock(&state);
            if s.stall != stall.generation || s.closed || s.snapshot.phase != PlaybackPhase::Ready {
                return;
            }
            let playing = s
                .next
                .checked_sub(1)
                .and_then(|i| s.candidates.get(i))
                .cloned();
            let moves = stall.steady
                && !s.stall_moved
                && playing
                    .as_ref()
                    .is_some_and(|p| s.resume_key.as_ref() != Some(&p.key))
                && s.pick.as_ref().is_some_and(PickHandle::recommended)
                && s.next_version().is_some();
            let Some(stream) = playing.clone().filter(|_| moves) else {
                if !s.snapshot.choose_another {
                    s.snapshot.choose_another = true;
                    // The viewer sits at a frozen frame with a button: one
                    // report for this stall (plans/player-reports-picker.md R7).
                    s.stall_told = true;
                    let lasted = s.episode(stall.wait);
                    report_drop(
                        captured(&mut s),
                        Some("stall"),
                        playing.as_ref(),
                        None,
                        s.played_ms,
                        Some(lasted),
                        "",
                    );
                    m.snapshot.set(s.snapshot.clone());
                }
                return;
            };
            #[cfg(feature = "torrent")]
            let torrent = s.rate_of.map(|(t, ..)| t);
            #[cfg(not(feature = "torrent"))]
            let torrent = ();
            (stream, torrent)
        };
        if reachable(&m.core, &stream, torrent).await {
            if !reopen_stalled(&m, &state, stall) {
                move_stalled(&m, &state, stall);
            }
            return;
        }
        // A lost network waits; the viewer may choose meanwhile.
        {
            let mut s = lock(&state);
            if s.stall == stall.generation && !s.snapshot.choose_another {
                s.snapshot.choose_another = true;
                s.stall_told = true;
                let lasted = s.episode(stall.wait);
                report_drop(
                    captured(&mut s),
                    Some("stall"),
                    Some(&stream),
                    None,
                    s.played_ms,
                    Some(lasted),
                    "",
                );
                m.snapshot.set(s.snapshot.clone());
            }
        }
        drop(state);
        mq_rt::sleep(REACH).await;
    }
}

/// The network works: a peer of the playing torrent is connected, or the
/// source, one of its HTTP trackers or its addon answers within `REACH`
/// (any status is an answer).
async fn reachable(
    core: &Core,
    stream: &ParsedStream,
    #[cfg(feature = "torrent")] torrent: Option<mq_engine::TorrentHandle>,
    #[cfg(not(feature = "torrent"))] _torrent: (),
) -> bool {
    #[cfg(feature = "torrent")]
    if let Some(torrent) = torrent
        && let Ok(engine) = core.torrent_engine().await
        && engine.stats(torrent).await.is_ok_and(|s| s.peers > 0)
    {
        return true;
    }
    let mut urls: Vec<String> = Vec::new();
    match &stream.source {
        Source::Http { url } => urls.push(url.to_string()),
        Source::Torrent { trackers, .. } => urls.extend(
            trackers
                .iter()
                .map(|t| t.trim_start_matches("tracker:"))
                .filter(|t| t.starts_with("http"))
                .map(str::to_owned),
        ),
        _ => {}
    }
    // A built-in source (`mq-builtin:`) or a plugin (`mq-plugin:`) has no
    // link to ask, and its file is asked as its playback asks it, held to
    // its hosts.
    let builtin = (stream.addon_url.as_ref())
        .filter(|u| matches!(u.scheme(), "mq-builtin" | crate::plugins::LINK_SCHEME));
    let http = match builtin {
        Some(link) => mq_server::upstream_http(core.http(), Some(link)),
        None => {
            urls.extend(stream.addon_url.as_ref().map(ToString::to_string));
            core.http().clone()
        }
    };
    let opts = mq_http::RequestOptions {
        timeout: REACH,
        allow_private: true,
        ..Default::default()
    };
    for url in urls.iter().take(3) {
        let asked = mq_rt::timeout(REACH, http.get_range(url, 0, 1, &opts)).await;
        if let Ok(
            Ok(_) | Err(mq_http::HttpError::Status { .. } | mq_http::HttpError::TooLarge { .. }),
        ) = asked
        {
            return true;
        }
    }
    false
}

/// A torrent whose player read waited on the swarm: `Lease::starved`, which
/// `fail_over` reads as `timeout`, or the player's own `timeout` (its reads
/// come from this device's stream server, so only the swarm is slow). The
/// swarm's, never the version's (plans/pace-at-ready.md v2). Before it played, as one that did not start;
/// once it played, as a stall the player gave up on: the next version from
/// where it stood, as `move_stalled` does. Either way the same swarm is
/// skipped. Its hash, to be remembered as slow outside the view's lock.
#[cfg(feature = "torrent")]
fn swarm_starved(s: &mut State, failure: Option<(&str, Option<u16>)>) -> Option<String> {
    if failure != Some(("timeout", None)) {
        return None;
    }
    let Some(Some(hash)) = s.network.clone() else {
        return None;
    };
    if s.progressed {
        s.version_failed = Some(STALLED);
        s.next = s.candidates.len();
        if let Some(at) = s.reported_ms {
            s.snapshot.resume_ms = Some(at);
        }
    } else {
        failed_to_start(s);
    }
    s.failed_hashes.push(torrent_id(&hash));
    Some(hash)
}

/// A full stall (not a stutter) of a source that played, with the network
/// up: the same source is opened again first, at the stall's position,
/// with no back-off, since it waited `STALL_MOVE` already
/// (plans/firetv-midplay-failure-2026-12-12.md 4.1). Whether it was; when
/// not, the version moves on as before.
fn reopen_stalled(m: &Mover, state: &Arc<Mutex<State>>, stall: Stalled) -> bool {
    if stall.wait != STALL_MOVE {
        return false;
    }
    let (stream, played_ms, lasted, torrent, link, session, told) = {
        let mut s = lock(state);
        if s.stall != stall.generation || s.closed || s.snapshot.phase != PlaybackPhase::Ready {
            return false;
        }
        let Some(idx) = s.next.checked_sub(1).filter(|&idx| may_reopen(&s, idx)) else {
            return false;
        };
        let lasted = s
            .stall_from
            .take()
            .map_or(stall.wait, |(_, began)| began.elapsed())
            .max(STALL_REPORT);
        let stream = s.candidates.get(idx).cloned();
        let played_ms = s.played_ms;
        #[cfg(feature = "torrent")]
        let torrent = s.rate_of.map(|(t, ..)| t);
        #[cfg(not(feature = "torrent"))]
        let torrent = ();
        let link = s.debrid_link.clone();
        s.run += 1;
        begin_reopen(&mut s, idx, false, "stall");
        s.snapshot.resume_ms = Some(stall.at);
        m.snapshot.set(s.snapshot.clone());
        let session = captured(&mut s);
        (
            stream,
            played_ms,
            lasted,
            torrent,
            link,
            session,
            s.stall_told,
        )
    };
    // The link that stalled is not given again from the cache (review r5).
    if let (Some(link), Some(resolver)) = (link, m.core.debrid()) {
        resolver.forget(&link);
    }
    // Not when the lost network's button reported this stall already.
    if !told {
        report_swarm_drop(
            &m.core,
            torrent,
            (Some("stall"), stream, None, played_ms),
            session,
            Some(lasted),
            "",
        );
    }
    spawn_resolve(&m.core, &m.target, &m.plays, state, &m.snapshot, &m.task);
    true
}

/// The stalled version is left for the ranking's next one, at the stall's
/// position, once in this play.
fn move_stalled(m: &Mover, state: &Arc<Mutex<State>>, stall: Stalled) {
    let (stalled, pick) = {
        let mut s = lock(state);
        if s.stall != stall.generation || s.closed || s.snapshot.phase != PlaybackPhase::Ready {
            return;
        }
        s.stall_moved = true;
        // It played, if less than `PLAYED_PAST_START` in a stutter: the next
        // version is not cut by what the first one's start has used up.
        s.end_budget();
        s.play.source_left("stalled");
        // The stall that moved the version on is over for the stutter count
        // too; it is reported here, once.
        let own = s
            .stall_from
            .take()
            .map_or(stall.wait, |(_, began)| began.elapsed());
        let lasted = s.episode(own);
        // Not when the lost network's button reported it already.
        if !s.stall_told {
            report_drop(
                captured(&mut s),
                Some("stall"),
                s.playing(),
                None,
                s.played_ms,
                Some(lasted),
                "",
            );
        }
        // A reopened source that stalls again leaves its version: its
        // reopens end here (review r1 1).
        end_reopen(&mut s, false);
        s.run += 1;
        release_all(&mut s);
        let stalled = s
            .next
            .checked_sub(1)
            .and_then(|i| s.candidates.get(i))
            .cloned();
        if let Some(stream) = &stalled {
            s.snapshot
                .attempts
                .push(attempt(stream, "The video stopped loading"));
        }
        s.version_failed = Some(STALLED);
        // The version's other sources carry the same swarm or link: the
        // next version follows at once.
        s.next = s.candidates.len();
        s.snapshot.resume_ms = Some(stall.at);
        s.snapshot.phase = PlaybackPhase::Resolving;
        s.snapshot.key = None;
        s.snapshot.moved = None;
        s.snapshot.subtitles_pending = false;
        s.snapshot.choose_another = false;
        clear_segments(&mut s);
        m.snapshot.set(s.snapshot.clone());
        (stalled, s.pick.clone())
    };
    // Not offered first again: a swarm that stopped sending with the
    // network up is remembered as stalled here for a day (its line says
    // so), and the open Versions view lets its frozen pick go. A stutter's
    // swarm is slow, not dead: it is not remembered.
    if let Some(stream) = &stalled {
        if let Source::Torrent { info_hash, .. } = &stream.source
            && stall.wait == STALL_MOVE
        {
            remember_dead(&m.core, vec![info_hash.clone()]);
        }
        if let Some(pick) = &pick {
            pick.failed(&stream.key);
        }
    }
    spawn_resolve(&m.core, &m.target, &m.plays, state, &m.snapshot, &m.task);
}

/// Keeps `task` as the view's resolve task unless a newer run's task is
/// already there: two callers racing between spawning and installing never
/// leave the older task running in place of the newer.
fn install(slot: &TaskSlot, run: u64, task: JoinHandle<()>) {
    let mut slot = lock(slot);
    if slot.as_ref().is_some_and(|(newer, _)| *newer > run) {
        task.abort();
    } else if let Some((_, old)) = slot.replace((run, task)) {
        old.abort();
    }
}

impl Drop for PlaybackView {
    fn drop(&mut self) {
        if let Some((_, task)) = lock(&self.task).take() {
            task.abort();
        }
        if let Some(task) = lock(&self.state).segments_task.take() {
            task.abort();
        }
        end_deck(&mut lock(&self.state));
        self.save();
        // A task still running after the abort can never adopt a lease now.
        let sample = {
            let mut s = lock(&self.state);
            let sample = take_http_sample(&mut s);
            // Left at a frozen frame: the stall they sat through is a report.
            if let Some((_, began)) = s.stall_from.take()
                && s.stall_report_due(began.elapsed())
                && !s.closed
            {
                report_drop(
                    captured(&mut s),
                    Some("stall"),
                    s.playing(),
                    None,
                    s.played_ms,
                    Some(began.elapsed()),
                    "",
                );
            }
            s.closed = true;
            #[cfg(feature = "torrent")]
            s.closing.cancel();
            release_all(&mut s);
            sample
        };
        if let Some(sample) = sample {
            record_http_sample(&self.core, sample);
        }
    }
}

/// The deck ends: its card goes and its task stops. Whether a card showed.
fn end_deck(s: &mut State) -> bool {
    s.deck_run += 1;
    if let Some(task) = s.deck_task.take() {
        task.abort();
    }
    s.snapshot.deck.take().is_some()
}

/// When the deck's first card shows, from the loading screen's start.
const DECK_AFTER: Duration = Duration::from_secs(8);
/// How often the deck looks again while it has no card to show.
const DECK_IDLE: Duration = Duration::from_secs(1);

/// One start's loading deck (plans/loading-deck-build.md 5): from
/// `DECK_AFTER` into the start, a card at a time, each for its dwell, past
/// `ready` until `end_deck` (the first frame playing on, a failure, a
/// reopen, the view's end). Cards are composed again whenever the relay's
/// facts come; the relay is asked only here, never with the setting off or
/// for a kids profile.
async fn deck(
    core: Core,
    target: Arc<PlayTarget>,
    state: Weak<Mutex<State>>,
    snapshot: SharedObservable<PlaybackSnapshot>,
    run: u64,
) {
    if !core.deck_on() {
        return;
    }
    let Some(since) = state.upgrade().map(|s| lock(&s).loading_since) else {
        return;
    };
    let mut local = core.deck_local(&target).await;
    let ids = crate::deck::deck_ids(&target);
    let (got, mut facts_in) = tokio::sync::mpsc::unbounded_channel();
    // Both rows at once: an episode's own row is often a cold build while
    // the series' is cached, and the series' must not wait behind it.
    let fetch = futures_util::future::join_all(ids.iter().enumerate().map(|(slot, id)| {
        let (core, got) = (&core, &got);
        async move {
            if let Some(facts) = core.deck_facts(id).await {
                let _ = got.send((slot, facts));
            }
        }
    }));
    let fetch = async {
        fetch.await;
    };
    let mut fetch = std::pin::pin!(fetch);
    let mut fetching = true;
    // The title's (or the episode's) row, then the series'.
    let mut facts: [Option<Arc<mq_deck::TitleFacts>>; 2] = [None, None];
    let seed = mq_library::hlc::now_ms();
    let mut rotation = crate::deck::Rotation::default();
    let mut at = since + DECK_AFTER;
    loop {
        tokio::select! {
            () = &mut fetch, if fetching => {
                fetching = false;
                continue;
            }
            Some((slot, got)) = facts_in.recv() => {
                facts[slot] = Some(got);
                continue;
            }
            () = mq_rt::sleep_until(at) => {}
        }
        let Some(state) = state.upgrade() else { return };
        {
            let s = lock(&state);
            if s.deck_run != run || s.closed {
                return;
            }
            local.form = s.deck_form;
            local.auto_next = s.auto_next;
            local.quality = s
                .candidates
                .get(s.next.saturating_sub(1))
                .and_then(crate::deck::quality);
        }
        local.watched_by_director = core.watched_by_director(&facts, &target.item_id);
        let cards = core.deck_cards(facts[0].as_deref(), facts[1].as_deref(), &local);
        let cards = mq_deck::card::order(cards, &local, seed);
        let view = rotation.next(&cards, local.series);
        if view.is_none() && !fetching {
            // Nothing to show, and nothing more is coming.
            return;
        }
        at = mq_rt::Instant::now()
            + view.as_ref().map_or(DECK_IDLE, |v| {
                Duration::from_millis(u64::from(v.card.dwell_ms))
            });
        let mut s = lock(&state);
        if s.deck_run != run || s.closed {
            return;
        }
        if s.snapshot.deck != view {
            s.snapshot.deck = view;
            snapshot.set(s.snapshot.clone());
        }
    }
}

/// A new source: the old one's skip segments do not apply to it.
fn clear_segments(s: &mut State) {
    s.source += 1;
    s.lookup = None;
    if let Some(task) = s.segments_task.take() {
        task.abort();
    }
    s.snapshot.segments.clear();
    s.snapshot.next_at_ms = None;
}

/// Finds skip segments for one source and duration: the release-matched
/// source first, published at once, then the gap filler. When the
/// release-matched source cannot be asked (a timeout, a refusal), the filler
/// goes ahead and that source is asked again after each of the finder's
/// waits, so one slow answer does not cost the whole playback its Skip; what
/// it finds later takes precedence over the filler's. Results for a source or
/// duration that is no longer current are dropped, and the task ends with the
/// source.
async fn find_segments(
    core: Core,
    state: Arc<Mutex<State>>,
    snapshot: SharedObservable<PlaybackSnapshot>,
    target: Target,
    lookup: (u64, u64),
) {
    let publish = |change: &dyn Fn(&mut PlaybackSnapshot)| {
        let mut s = lock(&state);
        if s.lookup == Some(lookup) {
            change(&mut s.snapshot);
            snapshot.set(s.snapshot.clone());
        }
    };
    let duration_ms = lookup.1;
    let finder = core.segments();
    let fill = |have: Vec<Segment>| {
        let finder = &finder;
        let target = &target;
        async move {
            let extra = mq_rt::timeout(SEGMENTS_DEADLINE, finder.fill(target, duration_ms, &have))
                .await
                .unwrap_or_default();
            if !extra.is_empty() {
                publish(&|s| s.segments = segments::merge(&s.segments, extra.clone()));
            }
        }
    };
    let mut filled = false;
    let waits = std::iter::once(Duration::ZERO).chain(finder.retries());
    for wait in waits {
        mq_rt::sleep(wait).await;
        let asked = mq_rt::timeout(SEGMENTS_DEADLINE, finder.primary(&target, duration_ms)).await;
        match asked {
            Ok(Some(found)) => {
                if !found.segments.is_empty() {
                    publish(&|s| {
                        s.segments = segments::merge(&found.segments, s.segments.clone());
                        s.next_at_ms = found.next_at_ms;
                    });
                }
                if !filled {
                    fill(found.segments).await;
                }
                return;
            }
            _ if !filled => {
                filled = true;
                fill(Vec::new()).await;
            }
            _ => {}
        }
    }
}

/// Whether a `speech` op is the playing source's: not at or below the
/// `gen` the source before a failover reached. Notes its `gen` and audio
/// track (the late timing's recheck includes the track, decision 11).
fn admit_speech(s: &mut State, op: &mq_server::speech::Op) -> bool {
    let (generation, track) = op.epoch();
    if s.speech_floor.is_some_and(|floor| generation <= floor) {
        return false;
    }
    s.speech_gen = s.speech_gen.max(Some(generation));
    if s.audio_track.as_deref() != Some(track) {
        s.audio_track = Some(track.to_owned());
    }
    true
}

/// Ends the stream's and the subtitles' loopback URLs; they stop working.
/// Under the view's lock, which the lease's drop follows with the server's:
/// never the reverse.
fn release_all(s: &mut State) {
    // Any stall was the released source's: its watcher stands down, and
    // its drop, move or failure is its report, never a later end or close.
    s.stall += 1;
    s.stall_from = None;
    s.snapshot.url = None;
    s.snapshot.manifest = false;
    s.snapshot.container = None;
    s.snapshot.audio.clear();
    s.snapshot.engine = None;
    s.snapshot.subtitles.clear();
    s.snapshot.subtitle_notes.clear();
    s.snapshot.auto_subtitle = None;
    s.snapshot.auto_second_subtitle = None;
    s.snapshot.spoken_language = None;
    s.snapshot.start_subtitle_failed = false;
    s.snapshot.audio_description = false;
    // A pick was of this source's tracks: the next one's settle may turn on
    // the title's remembered choice again.
    s.subtitle_picked = false;
    s.start_settled = false;
    s.start_wants = None;
    s.start_tried.clear();
    s.first_picked = None;
    s.second_settled = false;
    s.second_picked = false;
    s.order.clear();
    // The audio source followed this source's lines: the next source
    // listens again for its own, and the old one's speech never reaches it.
    s.listened.clear();
    s.snapshot.listen = false;
    s.speech_floor = s.speech_gen.or(s.speech_floor);
    s.lease = None;
    s.streaming = None;
    s.network = None;
    s.in_use = None;
    s.local_open = false;
    s.debrid_link = None;
    #[cfg(feature = "torrent")]
    {
        s.rate_of = None;
        s.claim = None;
        s.held = None;
    }
}

/// The container of the file a source opened (plans/apple-second-engine.md
/// 2.1): the opened file's name as the core parses it, else what an
/// earlier play of this version opened (`remembered`), else the release's.
/// A torrent pack's file says what its release cannot ("Movie.mp4" in a
/// release listed as mp4 can be an mkv).
fn playing_container(
    file: Option<&str>,
    remembered: impl FnOnce() -> Option<String>,
    release: Option<&str>,
) -> Option<String> {
    file.and_then(|f| mq_relparse::parse(f.rsplit('/').next().unwrap_or(f)).container)
        .or_else(remembered)
        .or_else(|| release.map(str::to_owned))
}

/// A release's audio formats in the core's serde names ("dts_hd_ma").
fn audio_names(audio: &[mq_relparse::Audio]) -> Vec<String> {
    audio
        .iter()
        .filter_map(|a| serde_json::to_value(a).ok()?.as_str().map(str::to_owned))
        .collect()
}

/// Whether `run` still owns the view's source and tracks.
fn current(s: &State, run: u64) -> bool {
    !s.closed && s.run == run
}

/// A source failed (its attempt just listed): what it says of the start,
/// for `empty`. A failure of the version's own on this device
/// nothingPlaysHere, a swarm that did not start notStarted, while every
/// failure says the same; anything else (a source that could not be
/// reached) reads unreachable.
fn note_failure(s: &mut State) {
    let kind = if s.version_failed == Some(NOT_HERE) {
        EmptyKind::NothingPlaysHere
    } else if s.version_failed == Some(NOT_STARTED) {
        EmptyKind::NotStarted
    } else {
        EmptyKind::Unreachable
    };
    s.failed_as = Some(match (s.failed_as, kind) {
        (Some(was), kind) if was != kind => EmptyKind::Unreachable,
        (_, kind) => kind,
    });
}

/// The budget ran out with nothing playing.
fn out_of_budget(s: &mut State) {
    // A hand pick keeps its offer (code review 2026-10-20 r4 P3-3):
    // move_on only offers to one.
    if s.pick.as_ref().is_some_and(|p| !p.recommended()) {
        move_on(s);
    }
    // A first play's attempts say what failed; a "Try again" run says it
    // gave up.
    if s.retry_until.is_some() {
        s.snapshot.attempts.push(Attempt {
            key: String::new(),
            via: "Momotus".into(),
            error: RETRY_GAVE_UP.into(),
        });
    }
    // "This didn't start".
    s.failed_as = Some(EmptyKind::NotStarted);
    failed(s);
}

/// Waits until `at`; forever with none.
async fn until(at: Option<mq_rt::Instant>) {
    match at {
        Some(at) => mq_rt::sleep_until(at).await,
        None => std::future::pending().await,
    }
}

/// An attempt's failure as a closed word: a player passes any `kind` it
/// likes, and a host or a file name in it must never reach a report.
fn failure_word(kind: &str) -> &str {
    if mq_reports::FAILURES.contains(&kind) {
        kind
    } else {
        "other"
    }
}

/// The report's view of a failed source: its kind, service, the player's
/// failure class and status, and the release's format.
fn report_attempt(
    stream: &ParsedStream,
    kind: Option<&str>,
    status: Option<u16>,
) -> mq_reports::Attempt {
    let source = match &stream.source {
        Source::Http { .. } => "http",
        Source::Torrent { .. } => "torrent",
        Source::ClientResolve(_) => "clientResolve",
        Source::Archive { .. } => "archive",
        Source::Usenet { .. } => "usenet",
        _ => "other",
    };
    let word = |value: serde_json::Value| value.as_str().map(str::to_owned);
    let release = &stream.release;
    mq_reports::Attempt {
        source: Some(source.into()),
        store: stream.service.clone(),
        failure: kind.map(|k| failure_word(k).to_owned()),
        status,
        resolution: serde_json::to_value(release.resolution).ok().and_then(word),
        codec: serde_json::to_value(release.codec).ok().and_then(word),
        hdr: release
            .hdr
            .first()
            .and_then(|h| serde_json::to_value(h).ok())
            .and_then(word),
        audio: release
            .audio
            .first()
            .and_then(|a| serde_json::to_value(a).ok())
            .and_then(word),
    }
}

/// Whether a stall that lasted `raw` is a report: long enough, and not a
/// pause inside it (wall time, not loading).
fn stall_is_reportable(raw: Duration, paused: bool) -> bool {
    raw >= STALL_REPORT && !paused
}

/// A drop in the middle of a play, or a stall a viewer sat through, as a
/// `playback` report: classes and buckets only, never the player's own
/// text, a title or a link (plans/player-reports-picker.md R1 to R4). Takes
/// plain values, never the view's state: callers hold its lock. `kind` is
/// closed to the words below. Never in Incognito (`reports::push` drops it).
fn report_drop(
    (session, generation): (mq_reports::Session, u64),
    kind: Option<&str>,
    stream: Option<&ParsedStream>,
    status: Option<u16>,
    played_ms: u64,
    stalled: Option<Duration>,
    player_said: &str,
) {
    let mut report = drop_report(kind, stream, status, played_ms, stalled, player_said);
    report.session = Some(Box::new(session));
    crate::reports::push_captured(report, generation);
}

/// The play's session for a report made now, and the generation it was
/// gathered under.
fn captured(s: &mut State) -> (mq_reports::Session, u64) {
    // What the file needs: its size over its duration, the player's for
    // the file playing once it said one, else the one remembered.
    let duration = (s.play.duration_ms())
        .or(s.known_duration_ms)
        .filter(|&ms| ms > 0);
    let needs = s
        .snapshot
        .size_bytes
        .zip(duration)
        .map(|(size, ms)| size * 1000 / ms);
    s.play.report(needs)
}

/// How long a drop's swarm sample may take before it says "unknown".
#[cfg(feature = "torrent")]
const SWARM_SAMPLE: Duration = Duration::from_secs(2);

/// How often a playing torrent's swarm is read for its session: its bytes
/// and its marks come from the one read, so a rate is never over a stretch
/// longer than its marks say.
#[cfg(feature = "torrent")]
const SWARM_EVERY: Duration = Duration::from_secs(2);

/// A drop of a source that is opened again, as `report_drop`, with its
/// swarm at the drop when it is a torrent: the engine's stats read outside
/// the view's lock, within `SWARM_SAMPLE`. A weak link and a dying swarm
/// look alike in a drop alone (plans/firetv-midplay-failure-2026-12-12.md
/// 3, 4.4).
fn report_swarm_drop(
    core: &Core,
    #[cfg(feature = "torrent")] torrent: Option<mq_engine::TorrentHandle>,
    #[cfg(not(feature = "torrent"))] _torrent: (),
    (kind, stream, status, played_ms): (Option<&str>, Option<ParsedStream>, Option<u16>, u64),
    (session, generation): (mq_reports::Session, u64),
    stalled: Option<Duration>,
    player_said: &str,
) {
    let mut report = drop_report(
        kind,
        stream.as_ref(),
        status,
        played_ms,
        stalled,
        player_said,
    );
    report.session = Some(Box::new(session));
    #[cfg(feature = "torrent")]
    if let Some(torrent) = torrent {
        let core = core.clone();
        mq_rt::spawn(async move {
            let stats = async { core.torrent_engine().await.ok()?.stats(torrent).await.ok() };
            let stats = mq_rt::timeout(SWARM_SAMPLE, stats).await.ok().flatten();
            let report = with_swarm(report, stats.as_ref());
            crate::reports::push_captured(report, generation);
        });
        return;
    }
    let _ = core;
    crate::reports::push_captured(report, generation);
}

/// Where a torrent start ended before its swarm was asked, as the attempt's
/// word, for the report of that attempt (only while the run is current).
#[cfg(feature = "torrent")]
fn stage_at(state: &Mutex<State>, run: u64, stage: &'static str) {
    let mut s = lock(state);
    if current(&s, run) {
        s.open_stage = Some(stage);
    }
}

/// A drop's report with its swarm at the drop in the message. The session
/// is left as the play gathered it: its `upstream` is the measure of the
/// playback (none for a file whole on disk), and the engine's rate right
/// now is neither.
#[cfg(feature = "torrent")]
fn with_swarm(
    mut report: mq_reports::Report,
    stats: Option<&mq_engine::TorrentStats>,
) -> mq_reports::Report {
    let words = swarm_words(stats.map(swarm_sample));
    report.message = Some(match report.message.take() {
        Some(said) => format!("{said}, {words}"),
        None => words,
    });
    report
}

/// A torrent's peers, download rate (bytes a second) and whether our own
/// pause or space stop holds it, as a report reads them.
#[cfg(feature = "torrent")]
fn swarm_sample(stats: &mq_engine::TorrentStats) -> (usize, u64, bool) {
    (
        stats.peers,
        stats.down_bytes_per_s,
        stats.paused || stats.stopped_for_space,
    )
}

/// Where a torrent start with its details known died, as the attempt's
/// word, from the start's own history: held by us (`short` is the engine's
/// own space check), an unchoke and then too little, a peer that connected
/// and never unchoked us (`peered`: seen at any read of the start, or now),
/// or no peer at all.
#[cfg(feature = "torrent")]
fn stage_word(stats: &mq_engine::TorrentStats, peered: bool, short: bool) -> &'static str {
    if short || stats.paused || stats.stopped_for_space {
        "held"
    } else if stats.unchoked_ms.is_some() {
        "stalled"
    } else if peered || stats.peers > 0 {
        "noUnchoke"
    } else {
        "noPeers"
    }
}

/// A swarm's peers and download rate (bytes a second) as closed words with
/// no digits, so the queue's merge (digits folded) keeps the buckets apart
/// and the scrubber has nothing to take.
#[cfg_attr(not(feature = "torrent"), allow(dead_code))]
fn swarm_words(stats: Option<(usize, u64, bool)>) -> String {
    let Some((peers, bytes_per_s, held)) = stats else {
        return "swarm unknown".into();
    };
    if held {
        return "swarm held".into();
    }
    let peers = match peers {
        0 => "no peers",
        1..=4 => "few peers",
        5..=19 => "some peers",
        _ => "many peers",
    };
    let bits = bytes_per_s.saturating_mul(8);
    let rate = if bits < 100_000 {
        "swarm idle"
    } else if bits < 4_000_000 {
        "swarm slow"
    } else {
        "swarm fast"
    };
    format!("{rate} with {peers}")
}

fn drop_report(
    kind: Option<&str>,
    stream: Option<&ParsedStream>,
    status: Option<u16>,
    played_ms: u64,
    stalled: Option<Duration>,
    player_said: &str,
) -> mq_reports::Report {
    const KINDS: [&str; 9] = [
        "stall",
        "http",
        "network",
        "timeout",
        "decode",
        "picture",
        "audio",
        "unreadable",
        "ended",
    ];
    let kind = kind.filter(|k| KINDS.contains(k)).unwrap_or("other");
    let mut report = mq_reports::Report::new(mq_reports::Kind::Playback, mq_library::hlc::now_ms());
    report.context = Some(mq_reports::Context {
        failure_kind: Some(kind.into()),
        ..Default::default()
    });
    let mut words = drop_words(played_ms, stalled);
    if let Some(code) = player_code(player_said) {
        words.push_str(", player ");
        words.push_str(&code);
    }
    report.message = Some(words);
    report.attempts = stream
        .map(|s| report_attempt(s, Some(kind), status))
        .into_iter()
        .collect();
    report
}

/// The two closed tokens of a player's error text: a Media3 `ERROR_CODE_...`
/// name and a `cause=ClassName`. Nothing else of what a player writes (it
/// can hold a title or a link) goes into a report
/// (plans/player-reports-picker.md R2).
fn player_code(said: &str) -> Option<String> {
    let token = |start: usize, ok: fn(char) -> bool, max: usize| -> String {
        said[start..]
            .chars()
            .take_while(|&c| ok(c))
            .take(max)
            .collect()
    };
    let code = said
        .find("ERROR_CODE_")
        .map(|at| token(at, |c| c.is_ascii_uppercase() || c == '_', 48));
    // A class name only (an app sends its exception's): any other word is
    // not ours to send.
    let cause = said
        .find("cause=")
        .map(|at| token(at + 6, |c| c.is_ascii_alphabetic(), 40))
        .filter(|c| c.ends_with("Exception") || c.ends_with("Error"));
    match (code, cause) {
        (None, None) => None,
        (Some(code), None) => Some(code),
        (None, Some(cause)) => Some(format!("cause {cause}")),
        (Some(code), Some(cause)) => Some(format!("{code} cause {cause}")),
    }
}

/// How long it had played and how long it stood still, in buckets, so
/// repeats merge into one group (the queue folds digits, not ranges).
fn drop_words(played_ms: u64, stalled: Option<Duration>) -> String {
    let played = match played_ms / 60_000 {
        0 => "under 1 min",
        1..=4 => "1 to 5 min",
        5..=19 => "5 to 20 min",
        _ => "over 20 min",
    };
    match stalled.map(|d| d.as_secs()) {
        None => format!("dropped after {played} played"),
        Some(0..=14) => format!("dropped after {played} played, stalled 8 to 15 s"),
        Some(15..=29) => format!("dropped after {played} played, stalled 15 to 30 s"),
        Some(_) => format!("dropped after {played} played, stalled 30 s or more"),
    }
}

/// Nothing played: the failure card, with why, and a `playback` report
/// with the sources tried (never in Incognito: `reports::push` drops it).
fn failed(s: &mut State) {
    end_reopen(s, false);
    end_deck(s);
    let empty = s.failed_as.unwrap_or(EmptyKind::Unreachable);
    if s.snapshot.phase != PlaybackPhase::Failed {
        s.play.note("failed", None, None, None);
        let (report, generation) = failed_report(s, empty);
        crate::reports::push_captured(report, generation);
    }
    s.snapshot.phase = PlaybackPhase::Failed;
    s.snapshot.start = None;
    s.snapshot.choose_another = false;
    s.snapshot.start_budget_ends_at = None;
    s.snapshot.empty = Some(empty);
}

/// `failed`'s report: the sources tried, and the card's empty kind as its
/// `failureKind`, so a play with nothing tried (no source at all, or every
/// addon down) groups by why instead of folding into one group with no
/// place (nightly 2026-12-13, group ddd57ea32ceb183e).
fn failed_report(s: &mut State, empty: EmptyKind) -> (mq_reports::Report, u64) {
    let mut report = mq_reports::Report::new(mq_reports::Kind::Playback, mq_library::hlc::now_ms());
    report.context = Some(mq_reports::Context {
        failure_kind: serde_json::to_value(empty)
            .ok()
            .and_then(|v| v.as_str().map(str::to_owned)),
        ..Default::default()
    });
    report.attempts = std::mem::take(&mut s.report_attempts);
    let (session, generation) = captured(s);
    report.session = Some(Box::new(session));
    (report, generation)
}

/// A source that never reached the player, for the report: its open failed
/// (`open` with the origin's `status`, a word of `open_kind`, or `disk` for a
/// full disk), or the budget ran out while it was still opening (`timeout`).
/// Without it a play whose every source failed to open sends a report that
/// names none.
fn report_unopened(s: &mut State, stream: &ParsedStream, kind: &str, status: Option<u16>) {
    if s.report_attempts.len() < 5 {
        s.report_attempts
            .push(report_attempt(stream, Some(kind), status));
    }
}

/// The report's failure word and status for a source the server could not
/// open: the origin's status under `open`, else a closed word. Never a
/// URL, a host or a body.
fn open_kind(why: Option<OpenWhy>) -> (&'static str, Option<u16>) {
    match why {
        Some(OpenWhy::Status(code)) => ("open", Some(code)),
        Some(OpenWhy::Unreachable(reach)) => (reach, None),
        Some(OpenWhy::Silent) => ("silent", None),
        Some(OpenWhy::Private) => ("private", None),
        Some(OpenWhy::Playlist) => ("playlist", None),
        Some(OpenWhy::Format) => ("format", None),
        Some(OpenWhy::Protected) => ("protected", None),
        Some(OpenWhy::Page) => ("page", None),
        None => ("open", None),
    }
}

/// The version did not play here, for a reason of its own.
fn not_here(state: &Mutex<State>) {
    lock(state).version_failed = Some(NOT_HERE);
}

/// The version did not start here (a swarm); a reason it did not play
/// here, found first, stays.
fn failed_to_start(s: &mut State) {
    s.version_failed.get_or_insert(NOT_STARTED);
}

/// Keeps `lease` as the playing source's, only while the view is open and
/// `run` is still the newest; else it is dropped here, which ends its token.
fn adopt(s: &mut State, run: u64, lease: Lease) -> bool {
    if !current(s, run) {
        return false;
    }
    s.snapshot.url = Some(lease.url.clone());
    s.snapshot.manifest = lease.format.is_some();
    s.snapshot.attempt += 1;
    // A new source: no stall of an earlier one carries over.
    s.stall += 1;
    s.stutter.clear();
    s.stall_from = None;
    s.lease = Some(lease);
    // A source plays: what failed before it says nothing about a later
    // failure, and the move on that led here is over (code review
    // 2026-10-20 P3: a later source failover is not a next version).
    s.version_failed = None;
    s.unanswered = None;
    s.reported_ms = None;
    // The source that played, opened again: it keeps what it played, so a
    // second drop is still a drop and never a start that failed.
    let reopened = s
        .recover
        .is_some_and(|r| s.next.checked_sub(1) == Some(r.idx));
    let class = s.playing().map_or("other", |p| class_word(&p.source));
    if reopened {
        s.play.note("reopened", None, None, None);
    } else {
        s.play.note("adopt", None, Some(class), None);
    }
    if reopened {
        if let Some(r) = s.recover.as_mut() {
            r.adopted = true;
        }
        // Its own lease claims the swarm now.
        #[cfg(feature = "torrent")]
        {
            s.held = None;
        }
    } else {
        s.recover = None;
        s.snapshot.reopened = false;
        s.progressed = false;
        s.played_ms = 0;
        s.play.new_source();
    }
    s.playhead = None;
    // A source plays: the "Try again" run is over, its patience and its
    // budget with it (code review 2026-10-20 r4 P3-2).
    s.retry_until = None;
    s.patient = false;
    s.snapshot.trying = None;
    s.snapshot.choose_another = false;
    s.failed_on = None;
    s.snapshot.moved = s.left_because.filter(|_| !reopened).and_then(|why| {
        let playing = s.candidates.get(s.next.checked_sub(1)?)?;
        let announced = s.first.first()?;
        let (now, then) = (
            version_label(&playing.release),
            version_label(&announced.release),
        );
        Some(moved_words(&now, &then, why))
    });
    true
}

/// `moved`: the version playing (`now`), the one announced (`then`) and
/// why it was left.
fn moved_words(now: &str, then: &str, why: &str) -> String {
    if now == then {
        format!("Playing another {now}: the first one {why}")
    } else {
        format!("Playing {now}: the {then} {why}")
    }
}

/// Swarms that failed to start in one playback's chain, remembered as dead
/// only once something in the chain proved the connection works (code
/// review r1 P2-5, P3): a swarm that unchoked us and sent nothing proves
/// it itself; a metadata timeout waits for another candidate's peer or
/// source.
#[derive(Debug, Default)]
struct Dead {
    reached: bool,
    pending: Vec<String>,
}

impl Dead {
    /// `hash` did not start; `proven`: a peer of its own unchoked us.
    /// The hashes to remember now.
    #[cfg_attr(not(feature = "torrent"), allow(dead_code))]
    fn failed(&mut self, hash: &str, proven: bool) -> Vec<String> {
        self.pending.push(hash.to_ascii_lowercase());
        if proven {
            self.reached = true;
        }
        self.flush()
    }

    /// Something in the chain reached a peer or a source.
    fn reached(&mut self) -> Vec<String> {
        self.reached = true;
        self.flush()
    }

    fn flush(&mut self) -> Vec<String> {
        if self.reached {
            std::mem::take(&mut self.pending)
        } else {
            Vec::new()
        }
    }
}

/// Remembers `hashes` as stalled on this device for a day.
fn remember_dead(core: &Core, hashes: Vec<String>) {
    let now = mq_library::hlc::now_ms();
    for hash in hashes {
        crate::speed::record_dead(core.library(), &hash, now);
    }
}

/// A swarm that sent, too slowly, through a start of at least `LIVE` from
/// its add (`added`): it ranks as not keeping up for a while
/// (plans/swarm-speed.md v2). A start the budget cut sooner says nothing of
/// the swarm.
#[cfg(feature = "torrent")]
fn remember_slow(core: &Core, info_hash: &str, added: tokio::time::Instant) {
    if added.elapsed() >= LIVE {
        crate::speed::record_slow(core.library(), info_hash, mq_library::hlc::now_ms());
    }
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

fn attempt(stream: &ParsedStream, error: &str) -> Attempt {
    Attempt {
        key: stream.key.clone(),
        via: stream
            .service
            .clone()
            .unwrap_or_else(|| stream.addon_name.clone()),
        error: said(error),
    }
}

/// An attempt's line as the viewer reads it: a full disk, from whatever
/// arm, reads as a start that failed, never in the system's words (the
/// owner's rule, plans/no-space-warnings.md, review r3 P1); a service's
/// words about its storage, or an older core's, too.
fn said(error: &str) -> String {
    if names_full_disk(error) {
        NOT_STARTED.to_owned()
    } else {
        error.to_owned()
    }
}

/// A failure in a system's words (the engine, the library, the stream
/// server): the log keeps them and the attempt list says the source did not
/// start, never the raw text (the owner's rule). A full disk keeps its
/// words, which the attempt line and the version's mark read
/// (`names_full_disk`).
fn unsaid(e: impl std::fmt::Display) -> String {
    let text = e.to_string();
    tracing::info!("source did not start: {text}");
    if names_full_disk(&text) {
        text
    } else {
        NOT_STARTED.to_owned()
    }
}

/// Words for a full disk or storage: the system's (ENOSPC,
/// `ErrorKind::StorageFull`), a service's, an older core's.
fn names_full_disk(text: &str) -> bool {
    let text = text.to_ascii_lowercase();
    [
        "os error 28",
        "no space left",
        "storagefull",
        "storage full",
        "storage is full",
        "disk full",
        "disk is full",
        "out of space",
        "not enough space",
        "free space",
    ]
    .iter()
    .any(|w| text.contains(w))
}

/// An engine error that a write met on a full disk (ENOSPC), however the
/// torrent wrapped it.
#[cfg(feature = "torrent")]
fn disk_full(e: &mq_engine::EngineError) -> bool {
    use mq_engine::EngineError;
    let io = |e: &std::io::Error| e.kind() == std::io::ErrorKind::StorageFull;
    let kind = match e {
        EngineError::Io(e) => io(e),
        EngineError::Torrent(e) => e.chain().any(|c| c.downcast_ref().is_some_and(io)),
        _ => false,
    };
    kind || names_full_disk(&format!("{e:#}"))
}

/// Saves a position. At the end it marks the video watched, with the write
/// a Trakt session holds for it in the same transaction.
fn save_progress(
    core: &Core,
    target: &PlayTarget,
    position_ms: u64,
    duration_ms: u64,
    first: bool,
    trakt: Option<&crate::trakt::Scrobble>,
) -> Result<(), crate::CoreError> {
    let (library, profile) = (core.library(), core.profile());
    // Continue Watching needs a name and poster for titles outside the library.
    if first
        && let Some(name) = &target.name
        && !library.is_in_library(profile, &target.item_id)?
    {
        let row = LibraryItemRow {
            item_id: target.item_id.clone(),
            kind: target.kind.clone(),
            name: name.clone(),
            // Never RPDB's cover: it carries the user's key into the library
            // (and sync), and the band is drawn again from the key in use.
            poster: target
                .poster
                .clone()
                .filter(|p| !p.starts_with(crate::covers::RPDB)),
            poster_shape: None,
            added_ms: mq_library::hlc::now_ms() as i64,
        };
        // Only a cache of what was played: any real library edit wins.
        library.upsert_item(profile, &row, false, &core.zero_hlc())?;
    }
    library.set_progress(
        profile,
        ProgressRow {
            video_id: &target.video_id,
            item_id: &target.item_id,
            position_ms: position_ms as i64,
            duration_ms: duration_ms as i64,
            updated_ms: mq_library::hlc::now_ms() as i64,
        },
        core.clock(),
    )?;
    if duration_ms > 0 && position_ms as f64 >= duration_ms as f64 * FINISHED_RATIO {
        let account = trakt.and_then(|t| t.to_hold(core));
        let hold = trakt
            .zip(account.as_deref())
            .map(|(t, a)| t.intent(profile, a));
        let holds = hold.is_some();
        library.set_watched_holding(
            profile,
            &target.item_id,
            &target.video_id,
            core.clock(),
            hold,
        )?;
        if let Some(trakt) = trakt.filter(|_| holds) {
            trakt.held();
        }
        // Smart downloads (plans/offline-downloads.md 4.14).
        core.downloads()
            .finished(core, &target.item_id, &target.video_id);
    }
    Ok(())
}

/// Tries candidates from `state.next` until one answers, then publishes its
/// loopback URL; publishes `Failed` when none is left.
async fn resolve_next(
    core: Core,
    target: Arc<PlayTarget>,
    plays: Arc<[Format]>,
    state: Arc<Mutex<State>>,
    snapshot: SharedObservable<PlaybackSnapshot>,
    run: u64,
) {
    let server = match core.stream_server().await {
        Ok(server) => server,
        Err(e) => {
            let mut s = lock(&state);
            s.snapshot.attempts.push(Attempt {
                key: String::new(),
                via: "Momotus".into(),
                error: unsaid(format!("local stream server did not start: {e}")),
            });
            failed(&mut s);
            snapshot.set(s.snapshot.clone());
            return;
        }
    };
    let hvc1_only = lock(&state).pick.as_ref().is_some_and(|p| p.caps.hvc1_only);
    loop {
        // A source opened again waits its back-off first, inside this task:
        // a newer run or a closed view aborts it.
        let wait = {
            let mut s = lock(&state);
            if !current(&s, run) {
                return;
            }
            s.recover.as_mut().and_then(|r| r.wait.take())
        };
        if let Some(wait) = wait {
            mq_rt::sleep(wait).await;
            if !current(&lock(&state), run) {
                return;
            }
        }
        if !may_move(&core, &state, &snapshot, run).await {
            return;
        }
        let stream = {
            let mut s = lock(&state);
            if s.closed {
                return;
            }
            if budget_left(&s).is_some_and(|left| left.is_zero()) {
                out_of_budget(&mut s);
                snapshot.set(s.snapshot.clone());
                return;
            }
            if s.next >= s.candidates.len() && move_on(&mut s) {
                snapshot.set(s.snapshot.clone());
            }
            let Some(stream) = s.candidates.get(s.next).cloned() else {
                failed(&mut s);
                snapshot.set(s.snapshot.clone());
                return;
            };
            s.next += 1;
            if s.recover.is_none() {
                let idx = s.next - 1;
                s.play
                    .tried(idx, class_word(&stream.source), stream.service.as_deref());
            }
            // A first play's attempt: the first one's add starts the budget.
            // A reopen has none: it is not a start (its tries bound it).
            if !s.patient && s.recover.is_none() {
                if s.start_at.is_none() {
                    s.start_at = Some(mq_rt::Instant::now());
                    let ends = mq_library::hlc::now_ms() + START_BUDGET.as_millis() as u64;
                    s.snapshot.start_budget_ends_at = Some(ends);
                }
                s.tries += 1;
            }
            let swarm = matches!(stream.source, Source::Torrent { .. })
                && by_engine(&stream, core.debrid().is_some(), core.has_engine());
            // A loading screen's first source starts its deck: never in a
            // zap (the title is hidden), a reopen or once a source played.
            if s.snapshot.start.is_none()
                && s.recover.is_none()
                && s.zap_at.is_none()
                && !s.progressed
                && !s.deck_done
                && s.deck_task.is_none()
            {
                let task = deck(
                    core.clone(),
                    target.clone(),
                    Arc::downgrade(&state),
                    snapshot.clone(),
                    s.deck_run,
                );
                s.deck_task = Some(mq_rt::spawn(task));
            }
            begin_start(
                &mut s,
                if swarm {
                    StartStage::Details
                } else {
                    StartStage::Connecting
                },
            );
            snapshot.set(s.snapshot.clone());
            (stream, swarm)
        };
        let (stream, swarm) = stream;
        // The debrid link this attempt resolved, for a reopen whose own limit
        // ends it before its probe does (review r6).
        let tried_link = Mutex::new(None::<String>);
        // Why the server could not open this source, for its report.
        let open_why = Mutex::new(None::<OpenWhy>);
        lock(&state).link_fault = None;
        // No stage of an earlier attempt is this one's.
        #[cfg(feature = "torrent")]
        {
            lock(&state).open_stage = None;
        }
        // The HTTP source's received bytes, for the session's `upstream`.
        let counter = Mutex::new(None::<Arc<AtomicU64>>);
        let work = async {
            match open_source(&core, &stream, &target, (&state, &snapshot, run)).await {
                Ok((upstream, filename, size)) => {
                    *lock(&tried_link) = debrid_link(&stream, &upstream);
                    // The first byte comes through the server now (review
                    // P3-8): the fill and its words do not sit at the last
                    // count meanwhile.
                    show_opening(&state, &snapshot, run);
                    let name = filename
                        .clone()
                        .unwrap_or_else(|| format!("{}.mkv", target.video_id));
                    let probe = within_budget(&state, PROBE_TIMEOUT);
                    // A link's bytes are counted from the first one, so the
                    // loading screen shows live megabytes and speed.
                    let received = Arc::new(AtomicU64::new(0));
                    if matches!(upstream, Upstream::Http { .. }) {
                        *lock(&counter) = Some(received.clone());
                        download_words(&state, &snapshot, run, &received);
                    }
                    // Incognito and kids profiles never leave their viewing on disk
                    // (the wasm core keeps nothing on disk at all).
                    #[cfg(not(target_arch = "wasm32"))]
                    let open = {
                        let keep = !core.incognito() && !core.policy().kids();
                        server.open_kept(
                            upstream.clone(),
                            &name,
                            probe,
                            &plays,
                            keep,
                            Some(received),
                        )
                    };
                    #[cfg(target_arch = "wasm32")]
                    let open = server.open_for(upstream.clone(), &name, probe, &plays);
                    tokio::pin!(open);
                    // A link has no samples of its own: its words come when it
                    // has taken long, as a torrent's do (LONG_STAGE).
                    let long = lock(&state).source_since + LONG_STAGE;
                    let open = tokio::select! {
                        open = &mut open => open,
                        () = mq_rt::sleep_until(long) => {
                            show_opening(&state, &snapshot, run);
                            open.await
                        }
                    };
                    match open {
                        Ok(lease) => shows_picture(&core, &stream, &lease, hvc1_only, &state)
                            .await
                            .map(|()| (upstream, filename, size, lease)),
                        // A format or a copy protection the player cannot
                        // play is the version's, never the source's reach.
                        Err(e) => {
                            *lock(&open_why) = Some(e.why);
                            let e = e.words;
                            let words = [mq_server::FORMAT_NOT_HERE, mq_server::COPY_PROTECTED];
                            if words.contains(&e.as_str()) {
                                not_here(&state);
                            }
                            // A reopen's fresh debrid link the server could
                            // not read is not asked for again from the cache
                            // (review r4).
                            let reopening = lock(&state).recover.is_some();
                            if let (true, Some(link), Some(resolver)) =
                                (reopening, debrid_link(&stream, &upstream), core.debrid())
                            {
                                resolver.forget(&link);
                            }
                            Err(e)
                        }
                    }
                }
                Err(e) => Err(e),
            }
        };
        tokio::pin!(work);
        // One clock for every kind of source (review 2026-10-23 P2-2):
        // "Choose another version" at `CHOOSE_AFTER`, and the budget's end.
        // A torrent's own watch ends at the budget's end and closes its
        // swarm; every other source ends here.
        // A reopen has its own limit for the whole open, whatever source.
        let reopen_end =
            (lock(&state).recover.is_some()).then(|| mq_rt::Instant::now() + REOPEN_OPEN);
        let opened = loop {
            let (end, choose) = {
                let s = lock(&state);
                let end = budget_left(&s)
                    .filter(|_| !swarm)
                    .map(|left| mq_rt::Instant::now() + left);
                let choose = (!s.snapshot.choose_another).then_some(s.loading_since + CHOOSE_AFTER);
                (end, choose)
            };
            tokio::select! {
                opened = &mut work => break opened,
                () = until(reopen_end) => {
                    if let (Some(link), Some(resolver)) = (lock(&tried_link).take(), core.debrid()) {
                        resolver.forget(&link);
                    }
                    lock(&state).link_fault = Some(Fault::Silent);
                    break Err("it did not open again in time".to_owned());
                }
                () = until(end) => {
                    let mut s = lock(&state);
                    if current(&s, run) {
                        report_unopened(&mut s, &stream, "timeout", None);
                        out_of_budget(&mut s);
                        snapshot.set(s.snapshot.clone());
                    }
                    return;
                }
                () = until(choose) => {
                    let mut s = lock(&state);
                    if current(&s, run) && s.snapshot.phase == PlaybackPhase::Resolving {
                        s.snapshot.choose_another = true;
                        snapshot.set(s.snapshot.clone());
                    }
                }
            }
        };
        match opened {
            Ok((upstream, filename, size, lease)) => {
                // Read once: a pick while the list fills reorders nothing
                // under it (the built-in source, the addons and the frame
                // rate rank alike).
                let device = start_device(&core, &state);
                let wanted = preferred_languages(&core, &state, device.as_deref());
                // The stream's own tracks come from its addon.
                let addon_url = stream.addon_url.as_ref();
                let slot = lease.subtitles();
                listen_for_trouble(&slot, Arc::downgrade(&state), snapshot.clone(), run);
                listen_for_timing(&slot, Arc::downgrade(&state), snapshot.clone(), run);
                let tally = core.clone();
                slot.on_count(move |what| {
                    let _ = tally.library().count_device(TALLY, what);
                });
                let reader = lease.reader();
                // Read before the playback's lock.
                let own_tracks: Vec<SubtitleTrack> = stream
                    .subtitles
                    .iter()
                    .filter_map(|w| {
                        let url = slot.add(w.url.as_str(), &w.lang, addon_url)?;
                        let title_forced = forced_mark(stream_name(&stream));
                        Some(track(
                            w,
                            &stream.addon_name,
                            &stream.addon_id,
                            url,
                            title_forced,
                        ))
                    })
                    .collect();
                let delay = remembered_delay(&core, &target, &stream.key);
                let proven = {
                    let mut s = lock(&state);
                    if !adopt(&mut s, run, lease) {
                        return;
                    }
                    s.play.counting(lock(&counter).take());
                    s.network = streams_from_network(&core, &stream, &target, &upstream);
                    s.debrid_link = debrid_link(&stream, &upstream);
                    // A download's own file holds it from `open_source` on:
                    // a delete since then must still wait (code review r2 R1).
                    if s.in_use.is_none() {
                        s.in_use = core.downloads().playing(
                            &target.item_id,
                            &target.video_id,
                            &stream.key,
                        );
                    }
                    s.streaming = s
                        .network
                        .as_ref()
                        .map(|torrent| core.downloads().streaming(torrent.as_deref()));
                    let proven = s.dead.reached();
                    if let Some(pick) = &s.pick {
                        pick.ready(&stream.key);
                    }
                    clear_segments(&mut s);
                    s.snapshot.phase = PlaybackPhase::Ready;
                    s.snapshot.start = None;
                    s.playing = OwnedPlaying::of_stream(&stream);
                    s.delay = delay;
                    s.snapshot.key = Some(stream.key.clone());
                    s.snapshot.filename = filename.clone();
                    s.snapshot.size_bytes = size.or(stream.size_bytes);
                    let played_for = (target.season, target.episode);
                    // A manifest is what the player opens (DASH served as HLS
                    // is `m3u8`), whatever the release is named.
                    let served = s.lease.as_ref().and_then(|l| l.format);
                    s.snapshot.container = match served {
                        Some(format) => Some(format.extension().to_owned()),
                        None => playing_container(
                            filename.as_deref(),
                            || {
                                core.known(|l| {
                                    crate::speed::container_of(l, &stream.key, played_for)
                                })
                            },
                            stream.release.container.as_deref(),
                        ),
                    };
                    s.snapshot.audio = audio_names(&stream.release.audio);
                    s.snapshot.engine =
                        core.known(|l| crate::speed::engine_of(l, &stream.key, played_for));
                    s.snapshot.subtitles = own_tracks;
                    let own: Vec<String> =
                        s.snapshot.subtitles.iter().map(|t| t.url.clone()).collect();
                    for (rank, url) in own.into_iter().enumerate() {
                        s.order.insert(url, (0, rank));
                    }
                    reorder(&mut s, &wanted);
                    s.snapshot.subtitles_pending = true;
                    s.snapshot.binge_group = stream.binge_group.clone();
                    snapshot.set(s.snapshot.clone());
                    proven
                };
                if !proven.is_empty() {
                    remember_dead(&core, proven);
                    let pick = lock(&state).pick.clone();
                    if let Some(pick) = pick {
                        pick.relearn();
                    }
                }
                if matches!(upstream, Upstream::Http { .. }) {
                    let attempt = lock(&state).snapshot.attempt;
                    spawn_http_sample(&core, &state, attempt);
                }
                #[cfg(feature = "torrent")]
                if matches!(upstream, Upstream::Torrent { .. }) {
                    let watch = {
                        let s = lock(&state);
                        (s.rate_of).map(|(torrent, file, len)| SwarmWatch {
                            attempt: s.snapshot.attempt,
                            run,
                            torrent,
                            file,
                            len,
                        })
                    };
                    if let Some(watch) = watch {
                        spawn_swarm_watch(&core, &state, watch);
                    }
                }
                // The torrent file it plays, for "On this device".
                let played = match &upstream {
                    #[cfg(feature = "torrent")]
                    Upstream::Torrent { file, .. } => size.map(|len| (*file, len)),
                    _ => None,
                };
                // A held zap keeps it for when its hold lifts (plans/zap.md 1.2).
                let held = {
                    let mut s = lock(&state);
                    if s.zap_held {
                        s.held_stream = Some((stream.clone(), played));
                    }
                    s.zap_held
                };
                if !held {
                    remember_stream(&core, &target, &stream, played);
                }
                // The addons ask with the hash; the built-in source lists at
                // once and ranks with the frame rate. Pending ends with both.
                #[cfg(not(target_arch = "wasm32"))]
                add_kept_tracks(
                    &core,
                    &target,
                    &stream,
                    &wanted,
                    (&slot, run, &state, &snapshot),
                );
                let subtitles = async {
                    // With no network no source is asked: nothing waits on a
                    // request that cannot go (plans/offline-downloads.md 4.12).
                    let installed = if core.downloads().link().offline {
                        Vec::new()
                    } else {
                        core.installed_addons().unwrap_or_default()
                    };
                    let reader = video_reader(&upstream, reader).await;
                    let reader = reader.as_deref();
                    // Read once, for every track's release match (the
                    // frame rate) and the audio language.
                    let probed = probe_video(reader).shared();
                    // The measured rate counts in the order as soon as it is
                    // read, whichever source answers first.
                    let rated_done = tokio::sync::Notify::new();
                    let rated = async {
                        let found = probed.clone().await;
                        let fps = found.fps.map(|fps| fps as f32);
                        {
                            let mut s = lock(&state);
                            if found.described && current(&s, run) {
                                s.snapshot.audio_description = true;
                                snapshot.set(s.snapshot.clone());
                            }
                            // The one writer of the rate.
                            if fps.is_some() && current(&s, run) {
                                s.playing.fps = fps;
                                reorder(&mut s, &wanted);
                                snapshot.set(s.snapshot.clone());
                            }
                        }
                        // The start pick ranks with the rate in.
                        rated_done.notify_one();
                    };
                    let addons = async {
                        let extra = video_extra(reader, filename.as_deref()).await;
                        let found = (&slot, run, &*state, &snapshot);
                        find_subtitles(&core, &target, &installed, extra, &wanted, found).await
                    };
                    let built_in = built_in_tracks(
                        &core,
                        &target,
                        &stream,
                        &installed,
                        probed.clone(),
                        &wanted,
                        &slot,
                        run,
                        &state,
                        &snapshot,
                    );
                    // The start subtitle waits for every source until
                    // START_SUBTITLE_WAIT and the rate, then settles as soon
                    // as a track in the first language is listed: one slow
                    // addon (SubSense took 12 to 20 s, the iphone-a walk) never
                    // leaves subtitles off that long.
                    let early = async {
                        mq_rt::sleep(START_SUBTITLE_WAIT).await;
                        rated_done.notified().await;
                        let audio = lock(&state).snapshot.audio_languages.clone();
                        let wants = StartWants::read(
                            &core,
                            &target,
                            audio_of(probed.clone().await, &stream, &audio),
                            device.as_deref(),
                        );
                        // Nothing to settle early with no first language.
                        // ponytail: looks at the list every 100 ms; a signal
                        // from each source if those 100 ms ever matter.
                        if wants.first().is_some() {
                            // Both lines: `&`, not `&&`, so both settle on every
                            // look; the second never before the first.
                            while !(settle_start(&state, &snapshot, run, &wants, false)
                                & settle_second(&state, &snapshot, run, &wants, false))
                            {
                                mq_rt::sleep(Duration::from_millis(100)).await;
                            }
                        }
                        std::future::pending::<()>().await;
                    };
                    // Every source has listed: hash rows can be read.
                    let listed = tokio::sync::Notify::new();
                    let pick = async {
                        tokio::select! {
                            _ = async { tokio::join!(addons, built_in, rated) } => {}
                            () = early => {}
                        }
                        let audio = lock(&state).snapshot.audio_languages.clone();
                        let wants = StartWants::read(
                            &core,
                            &target,
                            audio_of(probed.clone().await, &stream, &audio),
                            device.as_deref(),
                        );
                        settle_start(&state, &snapshot, run, &wants, true);
                        settle_second(&state, &snapshot, run, &wants, true);
                        listed.notify_one();
                    };
                    let timeline = async {
                        // Only once a subtitle is shown and the video plays
                        // (or `REFERENCE_AFTER`): plays without subtitles
                        // read nothing, and the read never slows the start.
                        if !slot.served().await {
                            tracing::info!("subtitle reference: unread (no subtitle shown)");
                            return;
                        }
                        let since = mq_rt::Instant::now();
                        loop {
                            {
                                let s = lock(&state);
                                if !current(&s, run) {
                                    tracing::info!("subtitle reference: unread (play changed)");
                                    return;
                                }
                                if s.advancing {
                                    break;
                                }
                            }
                            if since.elapsed() >= REFERENCE_AFTER {
                                break;
                            }
                            mq_rt::sleep(Duration::from_millis(500)).await;
                        }
                        let found = probed.clone().await;
                        let lib = core.library();
                        timing_reference(lib, reader, &found, &slot, &state, &listed).await;
                    };
                    tokio::join!(pick, timeline);
                };
                let next = async {
                    // A zap offers no next episode (plans/zap.md 1.2).
                    if lock(&state).zap_at.is_some() {
                        return;
                    }
                    if let Some(next) = next_episode(&core, &target).await {
                        let mut s = lock(&state);
                        // Checked as it is set: the title may have left a
                        // kids list while its meta was on the way.
                        let policy = core.policy();
                        let allowed = policy.allows(&target.kind, &target.item_id)
                            && (!policy.kids() || Policy::belongs(&target.item_id, &next.video_id));
                        if allowed && !s.closed {
                            s.snapshot.next = Some(next);
                            snapshot.set(s.snapshot.clone());
                        }
                    }
                };
                tokio::join!(subtitles, next);
                return;
            }
            Err(error) => {
                // A reopen that did not open counts a try and opens the same
                // source again after its back-off, until its tries are spent.
                {
                    let mut s = lock(&state);
                    if !current(&s, run) {
                        return;
                    }
                    // A torrent that opened but failed after (the server's
                    // probe) is not played: its claim goes, and a reopen
                    // still holds the one it began with (review r2).
                    #[cfg(feature = "torrent")]
                    {
                        s.claim = None;
                        s.rate_of = None;
                    }
                    let idx = s.next.checked_sub(1);
                    if let Some(idx) = idx.filter(|&i| s.recover.is_some_and(|r| r.idx == i)) {
                        if may_reopen(&s, idx) {
                            // This run goes on: the loop's top sleeps the
                            // back-off and takes the same candidate.
                            begin_reopen(&mut s, idx, true, "other");
                            snapshot.set(s.snapshot.clone());
                            continue;
                        }
                        let ended = end_reopen(&mut s, false);
                        leave_stalled(&core, &mut s, ended);
                    }
                }
                let pick = {
                    let mut s = lock(&state);
                    let disk = names_full_disk(&error);
                    if disk {
                        failed_to_start(&mut s);
                    }
                    #[cfg(feature = "torrent")]
                    let stage = s.open_stage.take();
                    #[cfg(not(feature = "torrent"))]
                    let stage = None;
                    let why = lock(&open_why).take();
                    let fault = (s.link_fault.take()).or_else(|| why.as_ref().and_then(open_fault));
                    source_fault(&mut s, &stream, fault);
                    let (kind, status) = match stage {
                        _ if disk => ("disk", None),
                        Some(stage) => (stage, None),
                        None => open_kind(why),
                    };
                    report_unopened(&mut s, &stream, kind, status);
                    s.snapshot.attempts.push(attempt(&stream, &error));
                    s.play.source_left("failed");
                    note_failure(&mut s);
                    snapshot.set(s.snapshot.clone());
                    s.pick.clone()
                };
                if let Some(pick) = pick {
                    pick.failed(&stream.key);
                }
            }
        }
    }
}

/// On an engine that shows HEVC only from `hvc1` entries (Apple), a file
/// with an `hev1` entry that has no parameter sets plays as sound alone,
/// even relabelled: the version fails over, and the ranking remembers it.
async fn shows_picture(
    core: &Core,
    stream: &ParsedStream,
    lease: &Lease,
    hvc1_only: bool,
    state: &Mutex<State>,
) -> Result<(), String> {
    if !hvc1_only || !lease.picture_missing_on_apple().await {
        return Ok(());
    }
    not_here(state);
    let now = mq_library::hlc::now_ms();
    crate::speed::record_no_picture(core.library(), &stream.key, now);
    Err("This file's video shows no picture on this device".into())
}

/// A source that played this long since its first progress report played
/// well: a decode error after it is not the version's (code review
/// 2026-10-20 P2-2). Apple reports a picture that never came within 4 s.
const PLAYED_PAST_START: Duration = Duration::from_secs(30);

/// The subtitle reference is read once the video plays, or this long after
/// a subtitle was first served when no progress says so.
const REFERENCE_AFTER: Duration = Duration::from_secs(20);
/// The apps report progress every few seconds; a larger step forward is a
/// seek or a source that started further on, not playback.
const PLAYED_STEP: Duration = Duration::from_secs(15);

/// A step forward of `step_ms` over `wall` since the last report is the
/// play going on: at the rate the player said, within a tenth and a
/// second of what that rate covers in the wall time (up to
/// [`PLAYED_STEP`] of it); with no rate said, up to [`PLAYED_STEP`].
fn steps_on(step_ms: u64, wall: Duration, rate: Option<f64>) -> bool {
    match rate {
        Some(rate) => {
            let covered = wall.min(PLAYED_STEP).as_millis() as f64 * rate;
            (step_ms as f64) <= covered * 1.1 + 1_000.0
        }
        None => step_ms <= PLAYED_STEP.as_millis() as u64,
    }
}

/// A played file more than this many times longer or shorter than the
/// title's runtime is taken for another title, and its position is not
/// saved as the title's progress. Wide on purpose: a series' runtime is
/// one typical episode's (a double pilot runs 2x) and a film's cut may
/// run long; the wrong film for a 10 min short ran 13x (QA r1 Q5 row 23).
const OFF_RUNTIME: u64 = 3;

/// Whether a file of `duration_ms` is too far off the title's runtime to
/// be it (`OFF_RUNTIME`); never when either is not known.
fn off_runtime(runtime_s: Option<u32>, duration_ms: u64) -> bool {
    let Some(runtime_ms) = runtime_s.filter(|&r| r > 0).map(|r| u64::from(r) * 1000) else {
        return false;
    };
    duration_ms > 0
        && (duration_ms > runtime_ms * OFF_RUNTIME || duration_ms * OFF_RUNTIME < runtime_ms)
}

/// One "Try again" run gives up after this, however many sources are left
/// (code review 2026-10-20 r3 P3-11).
const RETRY_BUDGET: Duration = Duration::from_secs(180);
const RETRY_GAVE_UP: &str = "Tried again for 3 minutes";

/// What is left of the budget: a "Try again" run's, else a first play's
/// start (`START_BUDGET`); None before a start's first attempt.
fn budget_left(s: &State) -> Option<Duration> {
    let until = s.retry_until.or(s.start_at.map(|at| at + START_BUDGET))?;
    Some(until.saturating_duration_since(mq_rt::Instant::now()))
}

/// `wait`, cut to what is left of the budget.
fn within_budget(state: &Mutex<State>, wait: Duration) -> Duration {
    budget_left(&lock(state)).map_or(wait, |left| wait.min(left))
}

/// A first play's start budget (plans/play-every-version.md 2e): from the
/// first attempt's add, every attempt and every move to another version
/// ends within it, and the player shows why nothing played at its end,
/// never later. A source that played ends it: leaving that one for a stall
/// or a failure begins a new one. From bench/torrent/start-latency.jsonl
/// (333 healthy runs): Ready p50 8.2 s, p90 20.3 s, max 64.3 s; first
/// unchoke p50 2.4 s, p90 7.3 s, p99 27.9 s. Every swarm dead: attempts at
/// 0, 20, 32, 44, 56 and 68 s, the last running to 90 s.
const START_BUDGET: Duration = Duration::from_secs(90);
/// An attempt with no unchoke this long after its add is a dead swarm: the
/// first attempt (cuts 3.5 % of healthy starts, 12 s would cut 6.0 %), then
/// every later one.
#[cfg(any(test, feature = "torrent"))]
const DEAD_FIRST: Duration = Duration::from_secs(20);
#[cfg(any(test, feature = "torrent"))]
const DEAD_LATER: Duration = Duration::from_secs(12);
/// An attempt with peers unchoked runs this long after its add, then ends
/// unless its window grows (what it received rose in the last `GROWING`).
/// One that begins with less than this left of the budget, or with nothing
/// else to play after it for as long as that lasts (`Attempting::last_now`),
/// is the last: it runs to the budget's end.
#[cfg(any(test, feature = "torrent"))]
const LIVE: Duration = Duration::from_secs(30);
#[cfg(any(test, feature = "torrent"))]
const GROWING: Duration = Duration::from_secs(5);
/// The loading screen offers "Choose another version" this long into a
/// start.
const CHOOSE_AFTER: Duration = Duration::from_secs(20);
/// Why a version was left, in the words of `moved`.
const NOT_HERE: &str = "did not play on this device";
const NOT_STARTED: &str = "did not start here";
/// A version that plays only through a streaming account, with none here:
/// said quietly, never pointing at Settings or an account (the owner's
/// rule: no account call to action outside Settings).
const NO_ACCOUNT_HERE: &str = "This version does not play on this device";

/// How a "Try again" run judges a torrent's start (a first play's attempts
/// follow `Attempting`): whether a swarm that falls short may be cut at its
/// first window, and the deadline, each limit cut to what is left of its
/// budget.
#[cfg(feature = "torrent")]
fn start_rule(s: &State) -> Rule {
    let elsewhere = may_cut_early(s);
    let mut rule = Rule {
        windows: elsewhere,
        elsewhere,
        deadline: TORRENT_READY_TIMEOUT,
        cap: 3 * TORRENT_READY_TIMEOUT,
    };
    if let Some(left) = budget_left(s) {
        rule.deadline = rule.deadline.min(left);
        rule.cap = rule.cap.min(left);
    }
    rule
}

/// How a torrent's start is judged (`watch_start`).
#[cfg(any(test, feature = "torrent"))]
#[derive(Clone, Copy, Debug)]
struct Rule {
    /// A swarm that falls short of a window may be cut then.
    windows: bool,
    /// Another source or version can play instead: past the deadline even
    /// a swarm still in its window is cut.
    elsewhere: bool,
    deadline: Duration,
    /// Never past this.
    cap: Duration,
}

/// A swarm that falls short may be cut at its first window when something
/// else can play instead: another source of this version, or, for the
/// recommendation with moves left, the version the ranking picks next.
/// Never after "Try again".
fn may_cut_early(s: &State) -> bool {
    let next_version =
        || s.pick.as_ref().is_some_and(PickHandle::recommended) && s.next_version().is_some();
    // A reopen of a source that played is never cut as a dead swarm.
    !s.patient && s.recover.is_none() && (s.next < s.candidates.len() || next_version())
}

/// Every source of the version failed, whatever the reason: the ranking's
/// next version follows, by itself when the recommendation started (within
/// the start's budget and `MAX_MOVES`, `trying` names it), as the failure
/// card's offer when the user picked the version by hand. Whether a version
/// is next comes from the Versions view, read now.
fn move_on(s: &mut State) -> bool {
    // What is tried next has not played.
    let played = std::mem::take(&mut s.progressed);
    let unsaid = if played { STALLED } else { NOT_STARTED };
    let why = s.version_failed.take().unwrap_or(unsaid);
    let Some(next) = s.next_version() else {
        return false;
    };
    let other = OtherVersion {
        key: next.key.clone(),
        label: next.label,
    };
    if !s.pick.as_ref().is_some_and(PickHandle::recommended) {
        s.snapshot.offer = Some(other);
        return false;
    }
    if s.hops == 0 {
        s.left_because = Some(why);
    }
    s.hops += 1;
    s.moves += 1;
    s.play.moved(if why == NOT_HERE {
        "notHere"
    } else if why == STALLED {
        "stalled"
    } else {
        "failed"
    });
    s.tried
        .extend(next.candidates.iter().map(|c| c.key.clone()));
    s.candidates = next.candidates;
    s.next = 0;
    // A reopen names a candidate of the list just left.
    s.recover = None;
    s.snapshot.reopened = false;
    s.snapshot.trying = Some(other);
    true
}

/// How a link failed, when that says something of its host.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Fault {
    /// No connection, or silence.
    Silent,
    /// 429 or 5xx.
    Busy,
}

/// What a link the server could not open says of its host; a 403, a 404 or
/// an unreadable file is the link's own.
fn open_fault(why: &OpenWhy) -> Option<Fault> {
    match why {
        OpenWhy::Unreachable(_) | OpenWhy::Silent => Some(Fault::Silent),
        OpenWhy::Status(429 | 500..=599) => Some(Fault::Busy),
        _ => None,
    }
}

/// The same of a source that failed in the player.
fn drop_fault(kind: Option<&str>, status: Option<u16>) -> Option<Fault> {
    match status {
        Some(429 | 500..=599) => Some(Fault::Busy),
        _ => matches!(kind, Some("network" | "timeout" | "stall")).then_some(Fault::Silent),
    }
}

/// The same of a service asked to resolve a link.
fn service_fault(error: &DebridError) -> Option<Fault> {
    match error {
        DebridError::Http(_) | DebridError::Timeout => Some(Fault::Silent),
        DebridError::RateLimited { .. } => Some(Fault::Busy),
        DebridError::Provider { code, .. } if code.starts_with('5') => Some(Fault::Busy),
        _ => None,
    }
}

/// `stream` just failed: its host is passed over while others are left, and
/// with no answer at all the network is asked before the next move.
fn source_fault(s: &mut State, stream: &ParsedStream, fault: Option<Fault>) {
    s.unanswered = (fault == Some(Fault::Silent)).then(|| stream.clone());
    if fault.is_some() {
        s.down_hosts.extend(link_host(stream));
    }
}

/// Before the version moves on: offline it does not, and after a link that
/// nothing answered, only once something does (that link or its addon, or
/// the next version's). The card shows otherwise. Whether the run goes on.
async fn may_move(
    core: &Core,
    state: &Mutex<State>,
    snapshot: &SharedObservable<PlaybackSnapshot>,
    run: u64,
) -> bool {
    let asks = {
        let mut s = lock(state);
        if !current(&s, run) {
            return false;
        }
        if s.next < s.candidates.len() || !s.pick.as_ref().is_some_and(PickHandle::recommended) {
            return true;
        }
        let Some(next) = s.next_version() else {
            return true;
        };
        let failed = s.unanswered.take();
        if core.downloads().link().offline {
            Vec::new()
        } else {
            let Some(failed) = failed else {
                return true;
            };
            let mut asks = next
                .candidates
                .first()
                .map(|c| askable(core, c))
                .unwrap_or_default();
            // A built-in or plugin torrent has nothing to ask: it moves,
            // whatever the failed link said.
            if asks.is_empty() {
                return true;
            }
            asks.extend(askable(core, &failed));
            asks
        }
    };
    if any_answers(&asks, within_budget(state, REACH)).await {
        return true;
    }
    let mut s = lock(state);
    if !current(&s, run) {
        return false;
    }
    // The budget ran out meanwhile: the run's next step says so.
    if budget_left(&s).is_some_and(|left| left.is_zero()) {
        return true;
    }
    failed(&mut s);
    snapshot.set(s.snapshot.clone());
    false
}

/// What can be asked of a source to learn whether the network works: its
/// link, when it is one, and its addon, on the client its playback uses.
fn askable(core: &Core, stream: &ParsedStream) -> Vec<(mq_http::HttpClient, String)> {
    let builtin = (stream.addon_url.as_ref())
        .filter(|u| matches!(u.scheme(), "mq-builtin" | crate::plugins::LINK_SCHEME));
    let http = match builtin {
        Some(link) => mq_server::upstream_http(core.http(), Some(link)),
        None => core.http().clone(),
    };
    let link = match &stream.source {
        Source::Http { url } => Some(url),
        _ => None,
    };
    let addon = (stream.addon_url.as_ref()).filter(|u| matches!(u.scheme(), "http" | "https"));
    (link.into_iter().chain(addon))
        .map(|url| (http.clone(), url.to_string()))
        .collect()
}

/// Whether any of `asks`, sent at once, answers within `limit` (any status
/// is an answer).
async fn any_answers(asks: &[(mq_http::HttpClient, String)], limit: Duration) -> bool {
    let opts = mq_http::RequestOptions {
        timeout: limit,
        allow_private: true,
        ..Default::default()
    };
    let mut asked: FuturesUnordered<_> = (asks.iter())
        .map(|(http, url)| http.get_range(url, 0, 1, &opts))
        .collect();
    let first = async {
        while let Some(answer) = asked.next().await {
            if let Ok(_)
            | Err(mq_http::HttpError::Status { .. } | mq_http::HttpError::TooLarge { .. }) =
                answer
            {
                return true;
            }
        }
        false
    };
    mq_rt::timeout(limit, first).await.unwrap_or(false)
}

type Opened = (Upstream, Option<String>, Option<u64>);

/// The resolve run a source opens in: the view's state, the snapshot it
/// publishes, and its number (`current`).
type InRun<'a> = (
    &'a Mutex<State>,
    &'a SharedObservable<PlaybackSnapshot>,
    u64,
);

/// Resolves one stream to an upstream. Its scope is the install that listed
/// it (the candidate's `addon_url`); neither the installed row's bit, which
/// sync may set, nor the manifest id, which any addon may declare, is read.
async fn open_source(
    core: &Core,
    stream: &ParsedStream,
    target: &PlayTarget,
    run: InRun<'_>,
) -> Result<Opened, String> {
    let state = run.0;
    // The download's own file, once a run: a file that fails to play goes
    // on to the same version online, never back to itself (code review
    // r1 m4).
    lock(state).local_open = false;
    if !lock(state).local_tried
        && let Some(local) = downloaded_file(core, stream, target)
    {
        let mut s = lock(state);
        s.local_tried = true;
        s.local_open = true;
        // Held from the moment its path is chosen: a delete meanwhile
        // waits for this play (code review r2 R1).
        s.in_use = core
            .downloads()
            .playing(&target.item_id, &target.video_id, &stream.key);
        return Ok(local);
    }
    // A torrent download of this version plays from the engine's folder,
    // a streaming account connected or not.
    #[cfg(feature = "torrent")]
    if let Source::Torrent {
        info_hash,
        file_idx,
        trackers,
        ..
    } = &stream.source
        && !lock(state).local_tried
        && core
            .downloads()
            .torrent_download(&target.item_id, &target.video_id)
            .is_some_and(|(key, _, _)| key == stream.key)
    {
        // Once a run, as a file is (code review r2 N3); held from here.
        {
            let mut s = lock(state);
            s.local_tried = true;
            s.local_open = true;
            s.in_use = core
                .downloads()
                .playing(&target.item_id, &target.video_id, &stream.key);
        }
        return open_torrent(core, stream, target, run, info_hash, *file_idx, trackers).await;
    }
    let (url, headers, filename, size, addon_url) = match &stream.source {
        Source::Http { url } => (
            url.to_string(),
            stream.headers.clone(),
            stream.filename.clone(),
            stream.size_bytes,
            stream.addon_url.clone(),
        ),
        Source::Torrent {
            info_hash,
            file_idx,
            trackers,
            ..
        } if by_engine(stream, core.debrid().is_some(), core.has_engine()) => {
            // Full builds play torrents with the built-in engine; store
            // builds have none and need a debrid account.
            #[cfg(feature = "torrent")]
            return open_torrent(core, stream, target, run, info_hash, *file_idx, trackers).await;
            #[cfg(not(feature = "torrent"))]
            {
                let _ = (info_hash, file_idx, trackers);
                return Err(NO_ACCOUNT_HERE.into());
            }
        }
        Source::ClientResolve(_) | Source::Torrent { .. } => {
            let (service, request) = debrid_request(stream, target.season, target.episode)
                .ok_or("The addon did not say which torrent to play")?;
            let resolver = core.debrid().ok_or(NO_ACCOUNT_HERE)?;
            let resolved = resolver
                .resolve(with_store(&resolver, service.as_deref(), request))
                .await
                .map_err(|e| {
                    if matches!(stream.source, Source::ClientResolve(_)) {
                        lock(state).link_fault = service_fault(&e);
                    }
                    crate::debrid::link_words(&e)
                });
            // Hybrid: a torrent the debrid store cannot give plays peer to
            // peer in full builds, and the attempt line is the swarm's (the
            // account's reason is in the log).
            #[cfg(feature = "torrent")]
            if let (
                Err(_),
                Source::Torrent {
                    info_hash,
                    file_idx,
                    trackers,
                    ..
                },
            ) = (&resolved, &stream.source)
            {
                return open_torrent(core, stream, target, run, info_hash, *file_idx, trackers)
                    .await;
            }
            let link = resolved.map_err(str::to_owned)?;
            if let Some(why) = never_opens(core, stream, target, state, &link.filename) {
                not_here(state);
                return Err(why);
            }
            // The provider's link, not the addon's: no install scope.
            (link.url, Vec::new(), Some(link.filename), link.size, None)
        }
        other => return Err(format!("{} streams cannot play here", source_word(other))),
    };
    // Whether it answers is checked by the stream server's first read.
    Ok((
        Upstream::Http {
            url,
            headers,
            addon_url,
        },
        filename,
        size,
    ))
}

/// Whether the playing source takes from the network, and the torrent it
/// plays if one: a file on this device and a whole torrent download take
/// nothing, so downloads go on beside them (plans/offline-downloads.md 4.4).
#[cfg_attr(not(feature = "torrent"), allow(unused_variables))]
fn streams_from_network(
    core: &Core,
    stream: &ParsedStream,
    target: &PlayTarget,
    upstream: &Upstream,
) -> Option<Option<String>> {
    match upstream {
        Upstream::File { .. } => None,
        Upstream::Http { .. } => Some(None),
        #[cfg(feature = "torrent")]
        Upstream::Torrent { .. } => {
            let kept = core
                .downloads()
                .torrent_download(&target.item_id, &target.video_id)
                .filter(|(key, _, _)| *key == stream.key);
            match kept {
                Some((_, _, true)) => None,
                Some((_, t, false)) => Some(Some(t.hash)),
                None => match &stream.source {
                    Source::Torrent { info_hash, .. } => Some(Some(info_hash.clone())),
                    _ => Some(None),
                },
            }
        }
    }
}

/// The download of this version of the video, when it plays from disk now
/// (plans/offline-downloads.md 4.12): a whole file; one still being
/// written while its download runs, or with no network, as far as it
/// holds. One held back online (paused, queued) plays from the network.
fn downloaded_file(core: &Core, stream: &ParsedStream, target: &PlayTarget) -> Option<Opened> {
    let downloads = core.downloads();
    let (key, local) = downloads.local(&target.item_id, &target.video_id)?;
    if key != stream.key {
        return None;
    }
    let plays = local
        .held
        .as_ref()
        .is_none_or(|held| downloads.link().offline || held.has_changed().is_ok());
    if !plays {
        return None;
    }
    let size = local.len;
    Some((
        Upstream::File {
            path: local.path,
            len: local.len,
            held: local.held,
        },
        Some(local.file_name),
        Some(size),
    ))
}

/// Plays a torrent with the built-in engine: metadata, file choice (the
/// addon's `fileIdx`, else its filename, else the episode, else the largest
/// video), then the head and container tail verified before the player gets
/// the URL. A torrent that already did not start in this view is skipped at
/// once; while this one waits, the next torrent candidate's metadata comes
/// in (start-latency 4.1). Its start shows in `start` once a second.
#[cfg(feature = "torrent")]
async fn open_torrent(
    core: &Core,
    stream: &ParsedStream,
    target: &PlayTarget,
    run: InRun<'_>,
    info_hash: &str,
    file_idx: Option<u32>,
    trackers: &[String],
) -> Result<Opened, String> {
    use mq_engine::FileHint;
    let state = run.0;
    let hash = torrent_id(info_hash);
    lock(state).open_stage = None;
    // A swarm that played, opened again after a drop: a start that fails
    // now is the moment's (the link's, the network's), so nothing is
    // remembered against the swarm and its torrent stays in the engine,
    // peers and all (plans/firetv-midplay-failure-2026-12-12.md 4.1).
    let reopening = lock(state).recover.is_some();
    {
        let mut s = lock(state);
        if s.failed_hashes.contains(&hash) {
            failed_to_start(&mut s);
            if current(&s, run.2) {
                s.open_stage = Some("same");
            }
            return Err(SAME_TORRENT.into());
        }
    }
    let engine = (core.torrent_engine().await).map_err(|e| {
        stage_at(state, run.2, "engine");
        unsaid(e)
    })?;
    // The add, once the engine is up: a cold engine start never eats into
    // the attempt's window.
    let begun = mq_rt::Instant::now();
    let policy = attempt_policy(&lock(state), begun, stream);
    // This playback's own check, read before the torrent is touched: a
    // hold placed after it (the title left a kids list) is never lifted by
    // it (plans/m11-kids.md 4.4).
    let generation = match core.library().authorize(
        core.profile(),
        &target.kind,
        &target.item_id,
        Some(&target.video_id),
    ) {
        Ok(Authorization::Authorized { generation }) => generation,
        Ok(Authorization::Denied { .. }) => {
            stage_at(state, run.2, "refused");
            return Err("This title is not on the list".into());
        }
        Err(e) => {
            stage_at(state, run.2, "refused");
            return Err(unsaid(e));
        }
    };
    // Addresses the policy refused while this torrent tried to start, as
    // counts only (plans/c27-torrent-policy.md 3.8). The window is this
    // open's; another torrent opening at the same time adds its own.
    let refused_before = engine.refused();
    let did_not_start = || {
        let d = engine.refused().since(refused_before);
        tracing::info!(
            trackers = d.trackers,
            peers = d.peers,
            "torrent did not start"
        );
    };
    // Fetched ahead while an earlier candidate waited: its answer first.
    let ahead = lock(state)
        .ahead
        .iter()
        .find(|a| a.hash == hash)
        .map(|a| a.done.clone());
    // Once this candidate has waited LONG_STAGE with no details or Ready,
    // the next torrent's details start (review P2-2: a start that goes at
    // once asks nothing of another swarm).
    let ahead_now = || {
        if begun.elapsed() >= LONG_STAGE {
            look_ahead(core, &engine, &mut lock(state), &hash);
        }
    };
    // A torrent Incognito creates is recorded before its add, to go with
    // the scope (plans/batch-10-incognito.md 2.5).
    let record = core.record_torrent(&hash);
    if matches!(record, crate::incognito::Record::Ended) {
        return Err(INCOGNITO_ENDED.into());
    }
    let add = async {
        // Fetched ahead: its answer first, so the swarm is asked once.
        if let Some(mut done) = ahead {
            let _ = done.wait_for(|done| *done).await;
        }
        engine.add_magnet(info_hash, trackers, &[]).await
    };
    let details = Sample {
        stage: StartStage::Details,
        ..Sample::default()
    };
    let tick = || {
        publish_start(run, details);
        ahead_now();
    };
    // A first play's attempt has its details within its own window, read
    // each second (a version listed meanwhile shortens it); a "Try again"
    // run's gets the full wait, cut to its budget. `full`: the wait it
    // ended on was the whole details wait.
    let torrent = match policy {
        Some(p) => {
            let window = || p.window_now(|| may_cut_early(&lock(state)));
            within_live(ticking(add, tick), p.added, window)
                .await
                .map_err(|_| p.added.elapsed() >= METADATA_TIMEOUT)
        }
        None => {
            let wait = within_budget(state, METADATA_TIMEOUT);
            mq_rt::timeout(wait, ticking(add, tick))
                .await
                .map_err(|_| wait == METADATA_TIMEOUT)
        }
    };
    let torrent = torrent
        .map_err(|full| {
            did_not_start();
            // Stale seeder counts fail this way: dead, once the chain shows
            // the connection works, and only when it had the full wait (a
            // "Try again" budget can cut it short, code review 2026-10-20 r4
            // P3-1).
            let now = {
                let mut s = lock(state);
                failed_to_start(&mut s);
                if current(&s, run.2) {
                    s.open_stage = Some("noDetails");
                }
                if reopening {
                    return "No peer sent the torrent's details in time".to_owned();
                }
                s.failed_hashes.push(hash.clone());
                if full {
                    s.dead.failed(info_hash, false)
                } else {
                    Vec::new()
                }
            };
            remember_dead(core, now);
            "No peer sent the torrent's details in time".to_owned()
        })?
        .map_err(|e| {
            stage_at(state, run.2, "engine");
            unsaid(e)
        })?;
    if matches!(record, crate::incognito::Record::Recorded) {
        core.added_torrent(&hash, torrent);
    }
    // This profile's use of it, for as long as the playback lives: a hold
    // for another profile leaves the torrent running for it.
    let profile = core.profile();
    let claim = engine.claim(torrent, profile).map_err(|e| {
        stage_at(state, run.2, "claim");
        unsaid(e)
    })?;
    {
        // Kept from now on, so a closure pauses it even before its head is
        // ready; a view already stopped starts nothing.
        let mut s = lock(state);
        if s.closed {
            return Err("The playback was stopped".into());
        }
        s.torrents.push(torrent);
        // This start's now: its own failure removes it, never the fetch,
        // and a later turn (Try again, another version) may fetch it ahead
        // again.
        s.ahead.retain(|a| {
            let mine = a.hash == hash;
            if mine {
                a.taken.store(true, std::sync::atomic::Ordering::Relaxed);
            }
            !mine
        });
    }
    publish_start(
        run,
        Sample {
            stage: StartStage::Connecting,
            ..Sample::default()
        },
    );
    // Only a newer authorization lifts a hold; an older one leaves it, and
    // the file choice below then answers that the torrent is held.
    if let Err(e) = engine.release_hold(torrent, profile, generation).await {
        tracing::debug!("torrent hold: {e}");
    }
    let hint = match (file_idx, &stream.filename, target.season, target.episode) {
        (Some(i), ..) => FileHint::Index(i as usize),
        (None, Some(name), ..) => FileHint::Name(name.clone()),
        (None, None, Some(season), Some(episode)) => FileHint::Episode { season, episode },
        _ => FileHint::Largest,
    };
    let by_episode = matches!(hint, FileHint::Episode { .. });
    // The rate the ranking sized the row with (2.2): the file over the last
    // session's duration, else the meta runtime, else the guess.
    let rate_of = |len: u64| {
        let s = lock(state);
        let duration_s = s
            .known_duration_ms
            .map(|ms| ms / 1000)
            .or(s.runtime_s.map(u64::from));
        window_rate(
            stream,
            len,
            by_episode || target.episode.is_some(),
            duration_s,
        )
    };
    // A torrent this device kept before this start (its details beside its
    // folder, written by an earlier file choice) keeps its folder when the
    // start fails: an offline or stalled start never takes a kept title off
    // the device.
    let kept = {
        let (dir, hash) = (core.torrent_dir().to_owned(), info_hash.to_owned());
        mq_rt::spawn_blocking(move || mq_engine::cached_on_disk(&dir, &hash, 0, 0).is_some())
            .await
            .unwrap_or(false)
    };
    // Whether a peer was connected at any read of this start.
    let peered = std::sync::atomic::AtomicBool::new(false);
    // The start's last read of the swarm, for the report when a fresh one
    // is not to be waited for.
    let seen = Mutex::new(None);
    let started = async {
        let file = engine.select_file(torrent, profile, &hint).await?;
        let len = engine.files(torrent)?.get(file).map_or(0, |f| f.len);
        // Where a resume reads first: the saved share of the file.
        let resume = {
            let s = lock(state);
            s.snapshot.resume_ms.zip(s.known_duration_ms)
        }
        .and_then(|(pos, dur)| resume_offset(pos, dur, len));
        open_window(core, &engine, torrent, file, len, rate_of(len), resume).await?;
        let reader = claim.open_reader(file).await?;
        let info = reader.file().clone();
        // The file the addon pointed at must be the one listed (3.4).
        if let Some(why) = judge_file(core, stream, target, &info.path, info.len, by_episode) {
            return Ok((file, info, Started::Wrong(why.into())));
        }
        // Before its start is asked for: nothing of it is fetched.
        if let Some(why) = never_opens(core, stream, target, state, &info.path) {
            return Ok((file, info, Started::Wrong(why)));
        }
        // A resume opens its own point first: the focus, whose blocking
        // window and the index make Ready. The head's blocking window is
        // kept beside it as a probe (2.3, 2.8), for the player's first read.
        let blocking = engine.blocking_bytes();
        // Within the head's blocking window the head read fetches it anyway.
        let at = resume.filter(|&at| at > blocking);
        let mut from = match at {
            Some(at) => Some(reader.range(at, None).await?),
            None => None,
        };
        let mut head = reader.range(0, at.map(|_| blocking)).await?;
        let ready = async {
            if let Some(from) = from.as_mut() {
                from.ready().await?;
            }
            head.ready().await
        };
        // Received payload and the first unchoke (code review r1 P1): a
        // piece verifies only whole, long after its first blocks.
        let progress = || async {
            let s = engine.stats(torrent).await.ok()?;
            if s.peers > 0 || s.unchoked_ms.is_some() {
                peered.store(true, Ordering::Relaxed);
            }
            *lock(&seen) = Some(s.clone());
            publish_start(run, sample(&s));
            ahead_now();
            Some(Progress {
                received: s.received_bytes,
                unchoked: s.unchoked_ms.is_some(),
                peer: s.peers > 0,
                need: s.start_need.saturating_sub(s.start_have),
            })
        };
        let rule = start_rule(&lock(state));
        let ready = match policy {
            Some(p) => watch_policy(ready, progress, p, || may_cut_early(&lock(state))).await,
            None => watch_start(ready, progress, STALL, rule).await,
        };
        Ok::<_, mq_engine::EngineError>((file, info, ready))
    };
    let started = started.await;
    // A start our own space stop held is not the swarm's failure: nothing
    // is remembered against it (review r3 P2).
    let short = engine.short_of_space(torrent);
    let swarm_failed = (started.as_ref()).is_ok_and(|(_, _, started)| not_started(started));
    // Another source of a swarm that did not start is skipped in this view.
    if !short && !reopening && swarm_failed {
        lock(state).failed_hashes.push(hash);
    }
    let failed = match started {
        Ok((file, info, Started::Ready(Ok(())))) => {
            let name = info
                .path
                .rsplit('/')
                .next()
                .unwrap_or(&info.path)
                .to_owned();
            spawn_sample(core, torrent, info_hash, stream.seeders);
            // Seconds of this file for the scheduler, until the player says
            // how long it is (plans/streaming-window.md 2.2).
            let metered = core.network() == crate::speed::Network::Cellular;
            let _ = engine
                .set_rate(torrent, file, rate_of(info.len), metered)
                .await;
            {
                let mut s = lock(state);
                if current(&s, run.2) {
                    s.rate_of = Some((torrent, file, info.len));
                    s.claim = Some(claim.clone());
                }
            }
            let upstream = Upstream::Torrent { claim, file };
            return Ok((upstream, Some(name), Some(info.len)));
        }
        // Held for this profile (its check is older than the hold): the
        // torrent, its hold and its files stay, since another profile may
        // be playing it, and the next candidate plays instead.
        Err(mq_engine::EngineError::Held) => return Err("This title is not on the list".into()),
        Ok((_, _, Started::Late { .. } | Started::Stalled { .. })) if short => {
            did_not_start();
            failed_to_start(&mut lock(state));
            NOT_STARTED.to_owned()
        }
        Ok((_, _, Started::Late { unchoked })) => {
            did_not_start();
            failed_to_start(&mut lock(state));
            if unchoked && !reopening {
                let now = lock(state).dead.reached();
                remember_dead(core, now);
                remember_slow(core, info_hash, begun);
            }
            "the swarm did not send the start of the video in time".to_owned()
        }
        Ok((_, _, Started::Stalled { nothing })) => {
            did_not_start();
            // Ranked last here for a day only when it sent nothing at all
            // in the full window it got (the listed seeders were wrong);
            // its unchoke proves the connection either way.
            let now = {
                let mut s = lock(state);
                failed_to_start(&mut s);
                if reopening {
                    Vec::new()
                } else if nothing {
                    s.dead.failed(info_hash, true)
                } else {
                    s.dead.reached()
                }
            };
            remember_dead(core, now);
            if !nothing && !reopening {
                remember_slow(core, info_hash, begun);
            }
            "the swarm sent almost nothing".to_owned()
        }
        Ok((_, _, Started::Wrong(why))) => {
            not_here(state);
            why
        }
        Ok((_, _, Started::Ready(Err(e)))) | Err(e) if disk_full(&e) => {
            // The true floor (plans/no-space-warnings.md): said as a start
            // that failed, never as storage.
            tracing::info!(error = %e, "a write found the disk full");
            failed_to_start(&mut lock(state));
            NOT_STARTED.to_owned()
        }
        Ok((_, _, Started::Ready(Err(e)))) | Err(e) => {
            // The engine's own error (a file choice, a window, a reader),
            // not the swarm's silence.
            stage_at(state, run.2, "engine");
            unsaid(e)
        }
    };
    // The swarm as the start last saw it (its own last read, at most one
    // poll old), only for a report that gathers. Nothing is awaited here: a
    // failover never waits on a diagnostic.
    let gathering = lock(state).play.live();
    let last = lock(&seen).take();
    let stats = (swarm_failed && gathering).then_some(last).flatten();
    if let Some(stats) = stats {
        let mut s = lock(state);
        if current(&s, run.2) {
            s.open_stage = Some(stage_word(&stats, peered.load(Ordering::Relaxed), short));
            let (peers, _, held) = swarm_sample(&stats);
            s.play.swarm(peers, held || short);
        }
    }
    // The next candidate plays instead: stop downloading this one, unless
    // another playback still claims it (the engine then keeps it). What it
    // held before this start stays.
    drop(claim);
    if !reopening {
        let _ = engine.remove(torrent, kept).await;
    }
    Err(failed)
}

/// Plays `file` in a window when it does not fit whole
/// (plans/streaming-window.md 2.1, `WindowInputs::fits_whole`), or in a
/// walk build's override window; else it plays whole.
#[cfg(feature = "torrent")]
async fn open_window(
    core: &Core,
    engine: &mq_engine::Engine,
    torrent: mq_engine::TorrentHandle,
    file: usize,
    len: u64,
    rate: u64,
    resume_at: Option<u64>,
) -> Result<(), mq_engine::EngineError> {
    let walk = core.walk_window();
    let Some(free) = core.free_bytes() else {
        return Ok(());
    };
    let p2p = core.speed(crate::speed::Kind::P2p).mbps;
    // The torrent's own folder counts in R for a window (review P1-2: a
    // resume finds its window there), never for a whole file (review r2
    // P1-1: a pack's earlier episodes are not freed for the next one).
    let inputs = engine
        .window_inputs(
            torrent,
            file,
            free,
            rate,
            (f64::from(p2p) * 125_000.0) as u64,
        )
        .await?;
    if walk.is_none() && inputs.fits_whole(len) {
        // A window another file of the torrent left (Up Next in a pack)
        // ends with it.
        return engine.play_whole(torrent, file).await;
    }
    let plan = match walk {
        Some(w) => mq_engine::window_within(engine.device_class(), inputs, w),
        None => mq_engine::window_plan(engine.device_class(), inputs),
    };
    tracing::info!(
        budget = plan.budget,
        free = inputs.free,
        room = inputs.room(),
        walk = ?walk,
        "torrent window"
    );
    let window = mq_engine::Window {
        plan,
        bitrate: rate,
        metered: core.network() == crate::speed::Network::Cellular,
        resume_at,
    };
    engine.window(torrent, file, window).await
}

/// A torrent another source of which did not start a moment ago.
#[cfg(feature = "torrent")]
const SAME_TORRENT: &str = "The same torrent did not start from another source";

/// One torrent candidate's metadata, fetched ahead.
#[cfg(feature = "torrent")]
struct Ahead {
    /// Lowercase.
    hash: String,
    /// Turns true when the add answered, either way.
    done: tokio::sync::watch::Receiver<bool>,
    /// A start took its torrent: that start's own failure removes it.
    taken: Arc<std::sync::atomic::AtomicBool>,
}

/// A fetch ahead gives up after the longest one candidate holds the start:
/// its details, then three deadlines for a swarm that keeps sending with
/// nothing else to play (`start_rule`'s cap). Its own turn then asks again.
#[cfg(feature = "torrent")]
const AHEAD_FOR: Duration =
    Duration::from_secs(METADATA_TIMEOUT.as_secs() + 3 * TORRENT_READY_TIMEOUT.as_secs());

/// A torrent's info hash as the engine spells it (40 lowercase hex), from
/// hex or base32 (review P3-10); the text lowercased when it is neither.
#[cfg(feature = "torrent")]
fn torrent_id(hash: &str) -> String {
    use std::str::FromStr;
    let hash = hash.trim();
    mq_engine::librqbit::dht::Id20::from_str(&hash.to_ascii_uppercase())
        .map_or_else(|_| hash.to_ascii_lowercase(), |id| id.as_string())
}

/// Where this playback reads, for the prepare lane (plans/idle-prefetch.md
/// 2.2): none while a start runs, before it plays past its start, with its
/// duration unknown, after a seek until it plays on (its window starts at
/// a point the last report does not name yet), and during a stall.
#[cfg(feature = "torrent")]
fn play_point(state: &Mutex<State>) -> Option<crate::prepare::Point> {
    let s = lock(state);
    let (torrent, file, len) = s.rate_of?;
    let (at, dur) = s.last.filter(|_| plays_on(&s))?;
    let hashes = s
        .candidates
        .iter()
        .filter_map(|c| match &c.source {
            Source::Torrent { info_hash, .. } => Some(torrent_id(info_hash)),
            _ => None,
        })
        .chain(s.ahead.iter().map(|a| a.hash.clone()))
        .collect();
    Some(crate::prepare::Point {
        torrent,
        file,
        // ponytail: the last report's position, a second or so behind.
        pos: resume_offset(at, dur, len).unwrap_or(len),
        len,
        hashes,
    })
}

/// `play_point`'s rule: Ready, past its start, its duration known, and
/// neither just after a seek nor in a stall.
#[cfg(any(test, feature = "torrent"))]
fn plays_on(s: &State) -> bool {
    let seeking = !s.advancing && !s.paused;
    let stalled = s.stall_on == Some(s.stall);
    s.snapshot.phase == PlaybackPhase::Ready
        && s.progressed
        && s.last.is_some_and(|(_, dur)| dur > 0)
        && !seeking
        && !stalled
}

/// Starts the metadata of the next torrent candidate after the one opening
/// now (`current`, as `torrent_id` spells it), when it is another torrent that has
/// not failed in this view and nothing fetches it yet (start-latency 4.1).
/// Metadata only: nothing downloads before its file is chosen, and the
/// candidate's own `add_magnet` then finds it known. When the view closes,
/// a torrent no start took, and that no reader ever woke, is removed, its
/// folder kept (a resume's data stays).
#[cfg(feature = "torrent")]
fn look_ahead(core: &Core, engine: &mq_engine::Engine, s: &mut State, current: &str) {
    let account = core.debrid().is_some();
    let next = s.candidates[s.next.min(s.candidates.len())..]
        .iter()
        .find_map(|c| match &c.source {
            Source::Torrent {
                info_hash,
                trackers,
                ..
            } if by_engine(c, account, true) => {
                let hash = torrent_id(info_hash);
                (hash != current && !s.failed_hashes.contains(&hash)).then_some((hash, trackers))
            }
            _ => None,
        });
    let Some((hash, trackers)) = next else {
        return;
    };
    if s.closed || s.ahead.iter().any(|a| a.hash == hash) {
        return;
    }
    let (said, done) = tokio::sync::watch::channel(false);
    let taken = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let (engine, closing, kept) = (engine.clone(), s.closing.clone(), taken.clone());
    let (fetch, trackers) = (hash.clone(), trackers.clone());
    let core = core.clone();
    mq_rt::spawn(async move {
        // Recorded before its add, as a start's own torrent; after the end
        // nothing is (plans/batch-10-incognito.md 2.5).
        let record = core.record_torrent(&fetch);
        if matches!(record, crate::incognito::Record::Ended) {
            return;
        }
        let add = mq_rt::timeout(AHEAD_FOR, engine.add_magnet(&fetch, &trackers, &[]));
        let added = tokio::select! {
            added = add => added.ok().and_then(Result::ok),
            () = closing.cancelled() => return,
        };
        if let (Some(torrent), crate::incognito::Record::Recorded) = (added, &record) {
            core.added_torrent(&fetch, torrent);
        }
        let _ = said.send(true);
        closing.cancelled().await;
        // `pieces_total` is 0 until a file choice starts the torrent: one
        // that another playback woke since keeps going.
        if let Some(torrent) = added
            && !kept.load(std::sync::atomic::Ordering::Relaxed)
            && engine
                .stats(torrent)
                .await
                .is_ok_and(|s| s.pieces_total == 0)
        {
            let _ = engine.remove(torrent, true).await;
        }
    });
    s.ahead.push(Ahead { hash, done, taken });
}

/// A start asked after its Incognito ended.
#[cfg(feature = "torrent")]
const INCOGNITO_ENDED: &str = "Incognito ended";

/// The start never reads 1 before `ready`.
const START_MAX: f32 = 0.99;
/// A source starting this long gets the core's words for its stage.
const LONG_STAGE: Duration = Duration::from_secs(3);

/// What a source's start is doing now.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Sample {
    stage: StartStage,
    peers: u32,
    have: u64,
    need: u64,
    rate: u64,
}

impl Default for Sample {
    fn default() -> Self {
        Self {
            stage: StartStage::Details,
            peers: 0,
            have: 0,
            need: 0,
            rate: 0,
        }
    }
}

/// The next source of the version starts: its start goes on from where the
/// last source's got (one start never goes back), at `stage`.
fn begin_start(s: &mut State, stage: StartStage) {
    // A loading screen begins with its first source.
    if s.snapshot.start.is_none() {
        s.loading_since = mq_rt::Instant::now();
    }
    s.snapshot.choose_another = s.loading_since.elapsed() >= CHOOSE_AFTER;
    let progress = s.snapshot.start.as_ref().map_or(0.0, |p| p.progress);
    s.start_base = progress;
    s.source_since = mq_rt::Instant::now();
    let (source, sources) = (s.next as u32, s.candidates.len() as u32);
    s.snapshot.start = Some(StartProgress {
        stage,
        peers: 0,
        have_bytes: 0,
        need_bytes: 0,
        bytes_per_s: 0,
        source,
        sources,
        progress,
        caption: (source > 1 && s.recover.is_none())
            .then(|| format!("Trying source {source} of {sources}")),
    });
}

/// Shows `x` as the starting source's start: its share of what was left
/// when the source began, never back, and the stage's words once the source
/// has taken long.
fn show_start(s: &mut State, x: Sample) {
    s.snapshot.choose_another = s.loading_since.elapsed() >= CHOOSE_AFTER;
    let long = s.source_since.elapsed() >= LONG_STAGE;
    let base = s.start_base;
    let reopening = s.recover.is_some();
    let Some(start) = s.snapshot.start.as_mut() else {
        return;
    };
    start.caption = match x.stage {
        // Real numbers show at once, live: what the swarm sent of the start
        // the player needs, and how fast (owner, 2026-12-05).
        StartStage::Buffering if x.need > 0 => Some(buffering_words(&x)),
        _ if !long => (start.source > 1 && !reopening)
            .then(|| format!("Trying source {} of {}", start.source, start.sources)),
        StartStage::Details => Some("Getting the file's details".into()),
        StartStage::Connecting if x.peers == 0 => Some("Finding peers".into()),
        StartStage::Connecting => Some(format!("Finding peers, {} so far", x.peers)),
        // The engine counts nothing once a range of the file was Ready (a
        // later start of the same file): no numbers then.
        StartStage::Buffering if x.need == 0 => Some("Buffering".into()),
        StartStage::Buffering => Some("Buffering".into()),
        StartStage::Opening => Some("Opening the video".into()),
    };
    start.progress = (base + (START_MAX - base) * start_share(&x)).max(start.progress);
    start.stage = x.stage;
    start.peers = x.peers;
    start.have_bytes = x.have;
    start.need_bytes = x.need;
    start.bytes_per_s = x.rate;
}

/// [`show_start`], published, while `run` is the view's and it resolves.
#[cfg(feature = "torrent")]
fn publish_start((state, snapshot, run): InRun, x: Sample) {
    let mut s = lock(state);
    if current(&s, run) && s.snapshot.phase == PlaybackPhase::Resolving {
        show_start(&mut s, x);
        snapshot.set(s.snapshot.clone());
    }
}

/// The source is open; its first byte is read through the server: the
/// start's last numbers stay, at the `opening` stage.
fn show_opening(state: &Mutex<State>, snapshot: &SharedObservable<PlaybackSnapshot>, run: u64) {
    let mut s = lock(state);
    if !current(&s, run) || s.snapshot.phase != PlaybackPhase::Resolving {
        return;
    }
    let Some(start) = s.snapshot.start.as_ref() else {
        return;
    };
    let opening = Sample {
        stage: StartStage::Opening,
        peers: start.peers,
        have: start.have_bytes,
        need: start.need_bytes,
        rate: start.bytes_per_s,
    };
    show_start(&mut s, opening);
    snapshot.set(s.snapshot.clone());
}

/// While the start is on, once a second: a link's (or a debrid file's)
/// downloaded megabytes and speed as the loading words, from the counter the
/// server adds to. Ends with the start (or the view).
fn download_words(
    state: &Arc<Mutex<State>>,
    snapshot: &SharedObservable<PlaybackSnapshot>,
    run: u64,
    received: &Arc<AtomicU64>,
) {
    let (state, snapshot, received) = (Arc::downgrade(state), snapshot.clone(), received.clone());
    mq_rt::spawn(async move {
        let mut last = 0;
        loop {
            mq_rt::sleep(Duration::from_secs(1)).await;
            let Some(state) = state.upgrade() else { return };
            let total = received.load(Ordering::Relaxed);
            let mut s = lock(&state);
            if !current(&s, run) || s.snapshot.phase != PlaybackPhase::Resolving {
                return;
            }
            let Some(start) = s.snapshot.start.as_mut() else {
                return;
            };
            if total > 0 {
                start.have_bytes = total;
                start.bytes_per_s = total.saturating_sub(last);
                start.caption = Some(downloading_words(total, start.bytes_per_s));
                snapshot.set(s.snapshot.clone());
            }
            last = total;
        }
    });
}

/// "Downloading, 4.1 MB, 2.1 MB/s": what has come, and the speed while
/// something comes.
fn downloading_words(total: u64, rate: u64) -> String {
    let words = format!("Downloading, {} MB", mb(total));
    if rate == 0 {
        words
    } else {
        format!("{words}, {} MB/s", mb(rate))
    }
}

/// A source's share of its start done: the bytes of the start the player
/// needs that have arrived, and nothing else. Peers, speed and the details
/// are no progress (a made-up head start jumped the bar by 5 % at once);
/// where nothing is counted (a link, a file that was Ready once) the share
/// is 0 and the player's own buffer fills the bar from there.
fn start_share(x: &Sample) -> f32 {
    if x.need == 0 {
        return 0.0;
    }
    (x.have as f32 / x.need as f32).min(1.0)
}

/// "Buffering, 4.1 of 8.4 MB, 2.1 MB/s": what has come, and the speed while
/// something comes.
fn buffering_words(x: &Sample) -> String {
    let words = format!("Buffering, {} of {} MB", mb(x.have), mb(x.need));
    if x.rate == 0 {
        words
    } else {
        format!("{words}, {} MB/s", mb(x.rate))
    }
}

/// Megabytes with one decimal: "4.1", "8".
fn mb(bytes: u64) -> String {
    let mb = format!("{:.1}", bytes as f64 / 1e6);
    mb.strip_suffix(".0").map_or(mb.clone(), str::to_owned)
}

/// A torrent's start as its stats say: the details are in; connecting
/// until a peer unchoked or sent; of the start, what the engine counts of
/// the focused range's Ready set (its blocking window and the file's
/// index, in whole pieces).
#[cfg(feature = "torrent")]
fn sample(stats: &mq_engine::TorrentStats) -> Sample {
    let sending = stats.unchoked_ms.is_some() || stats.received_bytes > 0;
    Sample {
        stage: if sending {
            StartStage::Buffering
        } else {
            StartStage::Connecting
        },
        peers: stats.peers as u32,
        have: stats.start_have,
        need: stats.start_need,
        rate: stats.down_bytes_per_s,
    }
}

/// `work`, until it ends or `added` plus `window()`, read each second, has
/// passed: then Err with the window that ended it.
#[cfg(any(test, feature = "torrent"))]
#[cfg_attr(not(feature = "torrent"), allow(dead_code))]
async fn within_live<T>(
    work: impl std::future::Future<Output = T>,
    added: mq_rt::Instant,
    mut window: impl FnMut() -> Duration,
) -> Result<T, Duration> {
    tokio::pin!(work);
    let mut every = mq_rt::interval(Duration::from_secs(1));
    loop {
        tokio::select! {
            biased;
            out = &mut work => return Ok(out),
            _ = every.tick() => {
                let window = window();
                if mq_rt::Instant::now() >= added + window {
                    return Err(window);
                }
            }
        }
    }
}

/// `work`, with `tick` once a second while it runs (the first at once).
#[cfg(feature = "torrent")]
async fn ticking<T>(work: impl std::future::Future<Output = T>, mut tick: impl FnMut()) -> T {
    tokio::pin!(work);
    let mut every = mq_rt::interval(Duration::from_secs(1));
    loop {
        tokio::select! {
            out = &mut work => return out,
            _ = every.tick() => tick(),
        }
    }
}

/// Where a play saved at `pos_ms` of `dur_ms` resumes in a file of `len`
/// bytes: the same share of the file. The playback, its window and "On this
/// device" all place it so (a guessed or floored rate would land an 80 min
/// episode a third too far). None with the duration unknown, or at or past
/// the file's end.
#[cfg(any(test, feature = "torrent"))]
fn resume_offset(pos_ms: u64, dur_ms: u64, len: u64) -> Option<u64> {
    if dur_ms == 0 {
        return None;
    }
    let at = u128::from(pos_ms) * u128::from(len) / u128::from(dur_ms);
    u64::try_from(at).ok().filter(|&at| at < len)
}

#[cfg(test)]
use mq_streams::guessed_rate;
#[cfg(any(test, feature = "torrent"))]
use mq_streams::window_rate;

/// How a torrent's start went.
#[cfg(any(test, feature = "torrent"))]
#[cfg_attr(not(feature = "torrent"), allow(dead_code))]
enum Started<T> {
    Ready(T),
    /// Verified bytes grew by less than the floor in a window, and another
    /// candidate can play; `nothing`: not one byte came in it.
    Stalled {
        nothing: bool,
    },
    /// The deadline passed; `unchoked`: a peer had unchoked us.
    Late {
        unchoked: bool,
    },
    /// The file is not the one the version listed, or one the device
    /// never opens.
    #[cfg_attr(test, allow(dead_code))]
    Wrong(String),
}

#[cfg(test)]
impl Sample {
    fn with_need(self, need: u64) -> Self {
        Self { need, ..self }
    }
}

/// A start that ended so says its swarm did not start: no Ready by the
/// deadline, or a stall.
#[cfg(any(test, feature = "torrent"))]
fn not_started<T>(started: &Started<T>) -> bool {
    matches!(started, Started::Late { .. } | Started::Stalled { .. })
}

/// How long a swarm may take to send each `floor` of verified bytes: the
/// first window, from its first connected peer, is longer, since a swarm
/// spends its first seconds finding and unchoking peers.
#[cfg(any(test, feature = "torrent"))]
#[derive(Clone, Copy)]
struct Stall {
    first: Duration,
    later: Duration,
    floor: u64,
}

/// What the engine says of a starting torrent, each second.
#[cfg(any(test, feature = "torrent"))]
#[derive(Clone, Copy)]
struct Progress {
    /// Payload received (code review r1 P1: a 16 MiB piece verifies long
    /// after its first blocks arrive).
    received: u64,
    /// A peer unchoked us.
    unchoked: bool,
    /// A peer is connected.
    peer: bool,
    /// The bytes the start still waits on (`start_need` less `start_have`);
    /// 0 with no range open.
    need: u64,
}

/// How a first play's attempt is judged (plans/play-every-version.md 2e),
/// from its add: with no unchoke it ends at `dead`; with one, at `LIVE`
/// unless its window grows; never past `until`, the budget's end. The last
/// attempt that fits runs to `until`; one that is last only because nothing
/// else was listed at its add stops being the last once something is.
#[cfg(any(test, feature = "torrent"))]
#[cfg_attr(not(feature = "torrent"), allow(dead_code))]
#[derive(Clone, Copy, Debug)]
struct Attempting {
    added: mq_rt::Instant,
    dead: Duration,
    until: mq_rt::Instant,
    last: bool,
    /// Under `LIVE` of the budget was left at its add: the last whatever
    /// else is listed later.
    short: bool,
    /// The trackers counted no seeder for it before Play: even as the last
    /// attempt it ends at `dead` with no peer and no unchoke by then.
    none_counted: bool,
}

#[cfg(any(test, feature = "torrent"))]
#[cfg_attr(not(feature = "torrent"), allow(dead_code))]
impl Attempting {
    /// Whether it is the last attempt now: a start begun while the Versions
    /// list was still loading learns of a next version only later, and from
    /// then on is cut like any other (`more`: something else can play now).
    fn last_now(&self, more: impl FnOnce() -> bool) -> bool {
        self.short || (self.last && !more())
    }

    /// How long its details may take as it stands now (`last_now`): its
    /// dead window, or to the budget's end for the last attempt the trackers
    /// did not count empty.
    fn window_now(&self, more: impl FnOnce() -> bool) -> Duration {
        let left = self.until.saturating_duration_since(self.added);
        if self.last_now(more) && !self.none_counted {
            left
        } else {
            self.dead.min(left)
        }
    }
}

/// The policy of a first play's attempt added at `added`; None in a "Try
/// again" run, which waits patiently (`start_rule`). The first attempt of
/// the start gets `DEAD_FIRST`, every later one `DEAD_LATER`; it is the
/// last when less than `LIVE` is left or nothing else can play after it
/// (read again each second while it runs, `Attempting::last_now`). The
/// Versions view says whether the trackers counted no seeder for
/// `stream` before Play.
#[cfg(feature = "torrent")]
fn attempt_policy(s: &State, added: mq_rt::Instant, stream: &ParsedStream) -> Option<Attempting> {
    let start = s.start_at.filter(|_| !s.patient)?;
    Some(Attempting {
        none_counted: s.pick.as_ref().is_some_and(|p| p.none_counted(stream)),
        ..attempting(start, s.tries, added, may_cut_early(s))
    })
}

/// Attempt `tries` (from 1) of a start begun at `start`, added at `added`;
/// `more`: something else can play after it.
#[cfg(any(test, feature = "torrent"))]
#[cfg_attr(not(feature = "torrent"), allow(dead_code))]
fn attempting(start: mq_rt::Instant, tries: u32, added: mq_rt::Instant, more: bool) -> Attempting {
    let until = start + START_BUDGET;
    let short = until.saturating_duration_since(added) < LIVE;
    Attempting {
        added,
        dead: if tries <= 1 { DEAD_FIRST } else { DEAD_LATER },
        until,
        last: short || !more,
        short,
        none_counted: false,
    }
}

/// Waits for `ready` under a first play's `Attempting`: each second it reads
/// whether a peer unchoked and what the swarm received, which is what
/// buffers ahead of the playhead before Ready. A dead swarm ends as `Late`,
/// a live one whose window stopped growing as `Stalled`.
#[cfg(any(test, feature = "torrent"))]
async fn watch_policy<T, P, F>(
    ready: impl std::future::Future<Output = T>,
    mut progress: P,
    p: Attempting,
    mut more: impl FnMut() -> bool,
) -> Started<T>
where
    P: FnMut() -> F,
    F: std::future::Future<Output = Option<Progress>>,
{
    tokio::pin!(ready);
    let (mut unchoked, mut peer) = (false, false);
    let mut first = None;
    // When a peer first unchoked, and what had been received by then.
    let mut opened = None;
    let mut need = 0;
    // What it had received each second, over the last `GROWING`.
    let mut seen = std::collections::VecDeque::new();
    let mut tick = mq_rt::interval(Duration::from_secs(1));
    loop {
        tokio::select! {
            out = &mut ready => return Started::Ready(out),
            _ = tick.tick() => {
                let now = mq_rt::Instant::now();
                if now >= p.until {
                    return Started::Late { unchoked };
                }
                if let Some(x) = progress().await {
                    unchoked |= x.unchoked;
                    peer |= x.peer;
                    need = x.need;
                    first.get_or_insert(x.received);
                    if x.unchoked {
                        opened.get_or_insert((now, x.received));
                    }
                    seen.push_back((now, x.received));
                }
                while seen.front().is_some_and(|&(at, _)| now - at > GROWING) {
                    seen.pop_front();
                }
                let age = now - p.added;
                let last = p.last_now(&mut more);
                // With no unchoke by its dead window a swarm is dead; the
                // last attempt waits on to the budget's end, unless the
                // trackers counted no seeder before Play and no peer has
                // come since (plans/play-every-version.md 2e).
                let silent = !unchoked && age >= p.dead;
                if silent && (!last || (p.none_counted && !peer)) {
                    return Started::Late { unchoked: false };
                }
                if last {
                    continue;
                }
                let growing = seen.front().zip(seen.back()).is_some_and(|(a, b)| b.1 > a.1);
                if unchoked && age >= LIVE && !growing {
                    let received = seen.back().map(|&(_, r)| r);
                    return Started::Stalled { nothing: received == first };
                }
                // A live swarm too slow to bring what the start waits on before
                // the budget's end, at the better of its mean rate since the
                // first unchoke and its last `GROWING`: it holds the budget
                // otherwise, sending a little each second (the owner's South
                // Park S1:E1, 2026-11-16).
                if let (true, Some(opened), Some(&from), Some(&to)) =
                    (age >= LIVE && need > 0, opened, seen.front(), seen.back())
                {
                    let rate = per_second(opened, to).max(per_second(from, to));
                    let left = p.until.saturating_duration_since(now).as_secs_f64();
                    if rate * left < need as f64 {
                        return Started::Late { unchoked: true };
                    }
                }
            }
        }
    }
}

/// Bytes received per second between two `(when, received)` readings.
#[cfg(any(test, feature = "torrent"))]
fn per_second(from: (mq_rt::Instant, u64), to: (mq_rt::Instant, u64)) -> f64 {
    to.1.saturating_sub(from.1) as f64 / (to.0 - from.0).as_secs_f64().max(1.0)
}

/// Waits for `ready` while the swarm keeps sending: a window opens at its
/// first unchoke (the metadata is already in), and each `floor` of
/// received payload must come within it (`first`, then `later`). A swarm
/// that falls short is cut when `others` can play instead; otherwise, and
/// with no unchoke at all, it gets until `deadline`. Past the deadline a swarm still in its window is
/// kept only when nothing else can play, and never past three deadlines
/// (code review 2026-10-20 r2 P2-1: a trickle must not hold the start).
#[cfg(any(test, feature = "torrent"))]
async fn watch_start<T, P, F>(
    ready: impl std::future::Future<Output = T>,
    mut progress: P,
    stall: Stall,
    rule: Rule,
) -> Started<T>
where
    P: FnMut() -> F,
    F: std::future::Future<Output = Option<Progress>>,
{
    let start = mq_rt::Instant::now();
    tokio::pin!(ready);
    let first = progress().await.map_or(0, |p| p.received);
    // The bytes and time the current window began with, and its length.
    let mut window: Option<(u64, mq_rt::Instant, Duration)> = None;
    let mut tick = mq_rt::interval(Duration::from_secs(1));
    loop {
        tokio::select! {
            out = &mut ready => return Started::Ready(out),
            _ = tick.tick() => {
                let now = mq_rt::Instant::now();
                // Within its current window, a swarm is progressing.
                let progressing = window.is_some_and(|(_, since, length)| now - since < length);
                let past = now - start >= rule.deadline && (rule.elsewhere || !progressing);
                if past || now - start >= rule.cap {
                    return Started::Late { unchoked: window.is_some() };
                }
                let Some(p) = progress().await else { continue };
                match window {
                    None if p.unchoked => window = Some((p.received, now, stall.first)),
                    None => {}
                    Some((mark, _, _)) if p.received >= mark.saturating_add(stall.floor) => {
                        window = Some((p.received, now, stall.later));
                    }
                    Some((_, since, length)) if rule.windows && now - since >= length => {
                        return Started::Stalled { nothing: p.received == first };
                    }
                    Some(_) => {}
                }
            }
        }
    }
}

/// The verdict on the file a torrent opened (3.4), kept on this device
/// when it is not the version listed: under the stream key and the target
/// it played for, for 30 days (code review 2026-10-20 r2 P3-3, r3 P3-3,
/// P3-4: the keeping is part of the verdict `open_torrent` asks for).
#[cfg(any(test, feature = "torrent"))]
fn judge_file(
    core: &Core,
    stream: &ParsedStream,
    target: &PlayTarget,
    path: &str,
    len: u64,
    by_episode: bool,
) -> Option<&'static str> {
    let why = wrong_file(path, len, stream.size_bytes, target, by_episode)?;
    // A film's key without a file index (`bt:{hash}:auto`) can stand for
    // every film of a collection: only an episode, or a file index, says
    // which file was wrong (code review 2026-10-20 r4 P3-7).
    if target.episode.is_some() || !stream.key.ends_with(":auto") {
        let now = mq_library::hlc::now_ms();
        let played_for = (target.season, target.episode);
        crate::speed::record_wrong_file(core.library(), &stream.key, played_for, now);
    }
    Some(why)
}

/// Why a debrid or torrent file, named `path` once the service or the
/// swarm says, never plays here: its container is one the device's player
/// does not open and no second engine does (an MKV one on Apple). The
/// version fails as its own before the player gets it; its container is
/// kept, so the ranking hides it from then on. Not "did not play": the
/// listing had not named the file.
fn never_opens(
    core: &Core,
    stream: &ParsedStream,
    target: &PlayTarget,
    state: &Mutex<State>,
    path: &str,
) -> Option<String> {
    let name = path.rsplit('/').next().unwrap_or(path);
    let container = mq_relparse::parse(name).container?;
    let opens = |c: &DeviceCaps| c.has_fallback_engine || c.opens(&container);
    if lock(state).pick.as_ref().is_none_or(|p| opens(&p.caps)) {
        return None;
    }
    let played_for = (target.season, target.episode);
    let now = mq_library::hlc::now_ms();
    crate::speed::record_container(core.library(), &stream.key, played_for, &container, now);
    Some(format!(
        "This device cannot open {} files",
        container.to_ascii_uppercase()
    ))
}

/// Why the file a torrent opened is not the version listed (3.4): larger
/// than the listed size by more than 10% (smaller is a pack's file), or
/// named for another episode. `by_episode`: the file was found by the
/// episode already.
#[cfg(any(test, feature = "torrent"))]
fn wrong_file(
    path: &str,
    len: u64,
    listed: Option<u64>,
    target: &PlayTarget,
    by_episode: bool,
) -> Option<&'static str> {
    if listed.is_some_and(|l| len as f64 > l as f64 * 1.1) {
        return Some("the torrent's file is larger than the version listed");
    }
    if by_episode {
        return None;
    }
    let r = mq_relparse::parse(path.rsplit('/').next().unwrap_or(path));
    let other = |named: &[u32], want: Option<u32>| {
        want.is_some_and(|w| !named.is_empty() && !named.contains(&w))
    };
    // A name with no season numbers its episodes across the show (anime:
    // "One Piece - 1071"), which a per-season episode cannot judge (code
    // review r1 P2-3).
    let seasoned = !r.seasons.is_empty();
    (other(&r.seasons, target.season) || (seasoned && other(&r.episodes, target.episode)))
        .then_some("the torrent's file is another episode")
}

/// Reads the torrent's capacity sample once its first 30 s are over and
/// counts it into the estimate; a torrent removed by then (it failed over)
/// gives none. Once per torrent and network: a pack's next episode reads
/// the same first 30 s again (code review r1 P2-1).
#[cfg(feature = "torrent")]
fn spawn_sample(
    core: &Core,
    torrent: mq_engine::TorrentHandle,
    info_hash: &str,
    seeders: Option<u32>,
) {
    if !first_sample(info_hash, core.network()) {
        return;
    }
    let core = core.clone();
    mq_rt::spawn(async move {
        mq_rt::sleep(SAMPLE_AFTER).await;
        let Ok(engine) = core.torrent_engine().await else {
            return;
        };
        let Ok(stats) = engine.stats(torrent).await else {
            return;
        };
        let sample = crate::speed::Sample {
            kind: crate::speed::Kind::P2p,
            bytes: stats.sample_bytes,
            busy: Duration::from_millis(stats.sample_busy_ms),
            seeders,
        };
        let min = core.prefs().streams.min_seeders;
        // Throughput by network and kind names no title: the device's.
        crate::speed::record(
            core.device_library(),
            core.network(),
            &sample,
            min,
            mq_library::hlc::now_ms(),
        );
    });
}

/// The torrent a swarm watch was started for, and the play it belongs to.
#[cfg(feature = "torrent")]
#[derive(Clone, Copy)]
struct SwarmWatch {
    attempt: u64,
    run: u64,
    torrent: mq_engine::TorrentHandle,
    file: usize,
    len: u64,
}

/// The watch still owns the play: the view lives, no failover or resolve
/// has begun since (the run moved), the source is the one it was started
/// for and is still the playing torrent, and the session still gathers
/// (reports off ends it).
#[cfg(feature = "torrent")]
fn watch_owns(s: &State, w: &SwarmWatch) -> bool {
    current(s, w.run)
        && s.snapshot.attempt == w.attempt
        && s.rate_of.is_some_and(|(t, ..)| t == w.torrent)
        && s.play.live()
}

/// A sample into the session, if the watch still owns the play under the
/// lock that writes: a sample that was in flight across a failover writes
/// nothing into the next source's session.
#[cfg(feature = "torrent")]
fn record_swarm(state: &Mutex<State>, w: &SwarmWatch, stats: &mq_engine::TorrentStats) -> bool {
    let mut s = lock(state);
    if !watch_owns(&s, w) {
        return false;
    }
    let (peers, _, held) = swarm_sample(stats);
    s.play.received(stats.received_bytes);
    s.play.swarm(peers, held);
    true
}

/// While a torrent plays: its received bytes and its swarm go into the
/// session, as a link's bytes do. Ends with the play it was started for,
/// and when the file is whole on disk (a torrent that needs no peer says
/// nothing of its swarm).
#[cfg(feature = "torrent")]
fn spawn_swarm_watch(core: &Core, state: &Arc<Mutex<State>>, w: SwarmWatch) {
    let (core, state) = (core.clone(), Arc::downgrade(state));
    mq_rt::spawn(async move {
        loop {
            let Some(state) = state.upgrade() else {
                return;
            };
            if !watch_owns(&lock(&state), &w) {
                return;
            }
            let sample = async {
                let engine = core.torrent_engine().await.ok()?;
                let stats = engine.stats(w.torrent).await.ok()?;
                let whole = engine.held_ahead(w.torrent, w.file, 0).await >= w.len;
                Some((stats, whole))
            };
            if let Some((stats, whole)) = mq_rt::timeout(SWARM_SAMPLE, sample).await.ok().flatten()
            {
                if whole {
                    let mut s = lock(&state);
                    if watch_owns(&s, &w) {
                        s.play.counting(None);
                    }
                    return;
                }
                if !record_swarm(&state, &w, &stats) {
                    return;
                }
            }
            drop(state);
            mq_rt::sleep(SWARM_EVERY).await;
        }
    });
}

/// Reads an HTTP playback's capacity sample once its first 30 s are over,
/// while it is still the playing source and the view lives, and counts it
/// into the estimate.
fn spawn_http_sample(core: &Core, state: &Arc<Mutex<State>>, attempt: u64) {
    let (core, state) = (core.clone(), Arc::downgrade(state));
    mq_rt::spawn(async move {
        mq_rt::sleep(SAMPLE_AFTER).await;
        let Some(state) = state.upgrade() else {
            return;
        };
        let sample = {
            let mut s = lock(&state);
            if s.closed || s.snapshot.attempt != attempt {
                return;
            }
            take_http_sample(&mut s)
        };
        if let Some(sample) = sample {
            record_http_sample(&core, sample);
        }
    });
}

/// The playing HTTP source's capacity sample, once per view.
fn take_http_sample(s: &mut State) -> Option<(u64, Duration)> {
    if s.sampled {
        return None;
    }
    let sample = s.lease.as_ref().and_then(Lease::sample)?;
    s.sampled = true;
    Some(sample)
}

fn record_http_sample(core: &Core, (bytes, busy): (u64, Duration)) {
    let sample = crate::speed::Sample {
        kind: crate::speed::Kind::Http,
        bytes,
        busy,
        seeders: None,
    };
    let min = core.prefs().streams.min_seeders;
    // Throughput names no title: the device's.
    crate::speed::record(
        core.device_library(),
        core.network(),
        &sample,
        min,
        mq_library::hlc::now_ms(),
    );
}

/// True the first time this process samples `info_hash` on `network`.
// ponytail: per process; a restart may sample a torrent once more.
#[cfg(any(test, feature = "torrent"))]
fn first_sample(info_hash: &str, network: crate::speed::Network) -> bool {
    static SAMPLED: Mutex<Vec<(String, crate::speed::Network)>> = Mutex::new(Vec::new());
    let key = (info_hash.to_ascii_lowercase(), network);
    let mut sampled = lock(&SAMPLED);
    if sampled.contains(&key) {
        return false;
    }
    sampled.push(key);
    true
}

// A torrent row plays through the engine when there is no account, or
// when our cache check found the service does not have it: the ranking
// scored it by torrent speed (3.2), and asking the service would add it
// to the account (code review r1 P2-2). One predicate with the kind chips.
pub(crate) use mq_streams::by_engine;

/// Verified torrent bytes for the subtitle hash.
#[cfg(feature = "torrent")]
struct TorrentBytes(mq_engine::StreamReader);

#[cfg(feature = "torrent")]
impl mq_media::RangeReader for TorrentBytes {
    fn len(&self) -> futures_util::future::BoxFuture<'_, Result<u64, mq_media::ProbeError>> {
        let len = self.0.len();
        Box::pin(async move { Ok(len) })
    }

    fn read_at(
        &self,
        offset: u64,
        len: u64,
    ) -> futures_util::future::BoxFuture<'_, Result<bytes::Bytes, mq_media::ProbeError>> {
        Box::pin(async move {
            use tokio::io::AsyncReadExt;
            let err = |e: String| mq_media::ProbeError::Http(e);
            let mut range = self
                .0
                .range(offset, Some(offset.saturating_add(len)))
                .await
                .map_err(|e| err(e.to_string()))?;
            let mut out = Vec::new();
            range
                .read_to_end(&mut out)
                .await
                .map_err(|e| err(e.to_string()))?;
            Ok(out.into())
        })
    }
}

/// What to ask a debrid store for this stream, with the service the addon
/// named; `None` for sources that need no debrid.
pub(crate) fn debrid_request(
    stream: &ParsedStream,
    season: Option<u32>,
    episode: Option<u32>,
) -> Option<(Option<String>, ResolveRequest)> {
    match &stream.source {
        Source::ClientResolve(c) => Some((
            c.service.clone().or_else(|| stream.service.clone()),
            ResolveRequest {
                store: None,
                info_hash: c.info_hash.clone()?,
                file_idx: c.file_idx,
                filename_hint: c.filename.clone(),
                season: c.season.or(season),
                episode: c.episode.or(episode),
            },
        )),
        Source::Torrent {
            info_hash,
            file_idx,
            ..
        } => Some((
            stream.service.clone(),
            ResolveRequest {
                store: None,
                info_hash: info_hash.clone(),
                file_idx: *file_idx,
                filename_hint: stream.filename.clone(),
                season,
                episode,
            },
        )),
        _ => None,
    }
}

/// Uses the store the addon named when that account is configured, else the
/// default store.
pub(crate) fn with_store(
    resolver: &Resolver,
    service: Option<&str>,
    mut request: ResolveRequest,
) -> ResolveRequest {
    request.store = service
        .and_then(StoreId::from_service)
        .filter(|id| resolver.stores().contains(id));
    request
}

/// Warms the debrid link of a version the user is likely to play, so Play
/// starts from the resolver cache. Only versions the addon reports cached:
/// asking a store for an uncached torrent adds it to the user's account.
pub(crate) fn prefetch(
    core: &Core,
    stream: &ParsedStream,
    season: Option<u32>,
    episode: Option<u32>,
) {
    if stream.cached != Some(true) {
        return;
    }
    let (Some(resolver), Some((service, request))) =
        (core.debrid(), debrid_request(stream, season, episode))
    else {
        return;
    };
    let request = with_store(&resolver, service.as_deref(), request);
    mq_rt::spawn(async move {
        if let Err(e) = resolver.prefetch(request).await {
            tracing::debug!("debrid prefetch failed: {e}");
        }
    });
}

fn source_word(source: &Source) -> &'static str {
    match source {
        Source::YouTube { .. } => "YouTube",
        Source::PlayerFrame { .. } => "Embedded player",
        Source::External { .. } => "External",
        Source::Usenet { .. } => "Usenet",
        Source::Archive { .. } => "Archive",
        _ => "These",
    }
}

/// Hears the subtitle route's failures for this run's tracks. Weak: the
/// state owns the lease, which owns this reporter.
fn listen_for_trouble(
    slot: &SubtitleSlot,
    state: Weak<Mutex<State>>,
    snapshot: SharedObservable<PlaybackSnapshot>,
    run: u64,
) {
    slot.on_trouble(move |url, trouble| {
        let Some(state) = state.upgrade() else {
            return;
        };
        let mut s = lock(&state);
        // Unreadable or not answering, the start subtitle hands over.
        if current(&s, run)
            && (start_track_failed(&mut s, url, trouble == SubtitleTrouble::Unreadable)
                || second_track_failed(&mut s, url, trouble == SubtitleTrouble::Unreadable)
                || note_trouble(&mut s.snapshot, url, trouble))
        {
            snapshot.set(s.snapshot.clone());
        }
    });
}

/// Hears the automatic timing of this run's tracks: the track takes it and
/// is drawn with it unless the viewer set its timing before. A withdrawn
/// timing (`None`) clears it, and the track is drawn as it was before. The
/// track is looked up again here, at publish: a track gone meanwhile takes
/// nothing, and a pair the viewer set meanwhile stays drawn (`applied`).
fn listen_for_timing(
    slot: &SubtitleSlot,
    state: Weak<Mutex<State>>,
    snapshot: SharedObservable<PlaybackSnapshot>,
    run: u64,
) {
    let showing = state.clone();
    slot.on_display(move |url, timing| match showing.upgrade() {
        Some(state) => drawn(&lock(&state), url, timing),
        None => drawn_as_is(timing),
    });
    let lines = state.clone();
    slot.on_shown(move |url| {
        lines
            .upgrade()
            .is_some_and(|state| on_a_line(&lock(&state), run, url))
    });
    let listening = state.clone();
    let shown = snapshot.clone();
    slot.on_listen(move |url, on| {
        let Some(state) = listening.upgrade() else {
            return;
        };
        let mut s = lock(&state);
        // An older run's lines only let go.
        if on && current(&s, run) {
            s.listened.insert(url.to_owned());
        } else if !s.listened.remove(url) {
            return;
        }
        if relisten(&mut s) {
            shown.set(s.snapshot.clone());
        }
    });
    let staging = state.clone();
    slot.on_stage(move |url| {
        if let Some(state) = staging.upgrade() {
            let mut s = lock(&state);
            if current(&s, run) {
                let stamp = stamp(&s, url);
                s.staged.insert(url.to_owned(), stamp);
            }
        }
    });
    slot.on_timing(move |url, timing| {
        let Some(state) = state.upgrade() else {
            return;
        };
        let mut s = lock(&state);
        if !current(&s, run) || !unchanged(&mut s, url) {
            return;
        }
        let State {
            snapshot: shown,
            delay,
            ..
        } = &mut *s;
        let Some(t) = shown.subtitles.iter_mut().find(|t| t.url == url) else {
            return;
        };
        t.timing = timing.map(|t| SubtitleTiming {
            ratio: t.ratio,
            offset_ms: t.offset_ms,
        });
        (t.ratio, t.delay_ms) = applied(delay, t);
        snapshot.set(s.snapshot.clone());
    });
}

/// Sets the snapshot's `listen`: a track the audio source follows is on a
/// line, and the viewer set no timing of their own for it (decision 13).
/// Whether it changed.
fn relisten(s: &mut State) -> bool {
    let listen = s.listened.iter().any(|url| {
        let viewer_timed = s
            .snapshot
            .subtitles
            .iter()
            .find(|t| t.url == *url)
            .is_some_and(|t| s.delay.iter().any(|k| k.origin == t.origin));
        stamp(s, url).0.is_some() && !viewer_timed
    });
    let changed = s.snapshot.listen != listen;
    s.snapshot.listen = listen;
    changed
}

/// The picture stands at `position_ms` (a stall): a late subtitle change
/// stops estimating the playhead on until the next progress report.
fn hold_playhead(s: &State, position_ms: u64) {
    if let Some(lease) = &s.lease {
        lease.subtitles().report_playhead(position_ms, false, None);
    }
}

/// The map the player draws track `url` with when its automatic timing is
/// `timing`: the viewer's remembered pair, a legacy offset with the
/// automatic ratio, else the automatic timing (`applied`).
fn drawn(s: &State, url: &str, timing: Option<mq_server::Timing>) -> mq_server::Timing {
    let Some(t) = s.snapshot.subtitles.iter().find(|t| t.url == url) else {
        return drawn_as_is(timing);
    };
    let mut t = t.clone();
    t.timing = timing.map(|t| SubtitleTiming {
        ratio: t.ratio,
        offset_ms: t.offset_ms,
    });
    let (ratio, offset_ms) = applied(&s.delay, &t);
    mq_server::Timing { ratio, offset_ms }
}

fn drawn_as_is(timing: Option<mq_server::Timing>) -> mq_server::Timing {
    timing.unwrap_or(mq_server::Timing {
        ratio: 1.0,
        offset_ms: 0,
    })
}

/// The line a track is on (first or second, `None` for neither), how
/// often the viewer set its timing, and the audio track the speech came
/// from.
type Stamp = (Option<usize>, u64, Option<String>);

fn stamp(s: &State, url: &str) -> Stamp {
    let first = match s.subtitle_picked {
        true => s.chosen[0].as_deref(),
        false => s.snapshot.auto_subtitle.as_deref(),
    };
    let second = match s.second_picked {
        true => s.chosen[1].as_deref(),
        false => s.snapshot.auto_second_subtitle.as_deref(),
    };
    let line = [first, second].iter().position(|l| *l == Some(url));
    let edits = s.edits.get(url).copied().unwrap_or(0);
    (line, edits, s.audio_track.clone())
}

/// The player shows track `url` on its first or second line, in this run.
fn on_a_line(s: &State, run: u64, url: &str) -> bool {
    current(s, run) && stamp(s, url).0.is_some()
}

/// A late timing for `url` may be applied: the track is on the line it was
/// on when the timing was decided, and the viewer has not set its timing
/// since (decision 5). One decided and reported at once has no stamp.
fn unchanged(s: &mut State, url: &str) -> bool {
    let Some(was) = s.staged.remove(url) else {
        return true;
    };
    let same = was == stamp(s, url);
    if !same {
        tracing::info!("subtitle timing: dropped (line changed or edited)");
    }
    same
}

/// Picture codecs whose held-out gate passed (plans/2026-12-11-subtitle-
/// timing-v2.md decision 6); the others are decided in shadow, logged and
/// never applied. Gate of 2026-12-11 (ffmpeg and mkvmerge muxes of
/// Sintel, Tears of Steel and Elephants Dream, each against the real rows
/// of its own film, 159 in all, and 318 unrelated pairs): VobSub, shows
/// only, matched the text reference on every row. PGS and DVB, whose
/// clears are cue points too, moved one already correct row by 300 ms and
/// missed 4 of 8 frame-rate conversions.
const LIVE_PICTURES: [mq_media::SubtitleCodec; 1] = [mq_media::SubtitleCodec::VobSub];
/// Picture codecs that apply through streamed blocks, which keep only PGS
/// and DVB shows (section 8.5). Gate of 2026-12-11, the same 18 and 30
/// MKVs read through `Blocks::starts_in`: every codec and muxer kept
/// 108/108 and 68/68 correct rows `Fits`, fixed 40/40 and 1/1 shifted rows
/// right (Sintel +30 s 8/8, the 25 fps rows 8/8), and refused 318/318
/// unrelated, 795/795 unrelated and 292/292 other-episode rows.
const LIVE_STREAMED_PICTURES: [mq_media::SubtitleCodec; 3] = [
    mq_media::SubtitleCodec::VobSub,
    mq_media::SubtitleCodec::Pgs,
    mq_media::SubtitleCodec::DvbSub,
];
/// Hash rows read for the majority, in picker order, and how long they
/// may take: a row still unread then counts as unread (decision 7).
const HASH_ROWS: usize = 6;
const HASH_DEADLINE: Duration = Duration::from_secs(10);
/// The device tally of reference reasons and verdicts (decision 21).
pub(crate) const TALLY: &str = "subtitle_timing";

/// The reference chain (decision 1): the file's own text or picture track,
/// then the hash majority once every source has listed (`listed`), then
/// streamed blocks when the file's subtitle tracks are not indexed (or
/// its best indexed one is a picture codec in shadow), else audio; set on
/// `slot`. Each reason is logged and counted on the device. A picture
/// track in shadow rides along with whatever the hash rows give.
async fn timing_reference(
    lib: &mq_library::Library,
    reader: Option<&dyn mq_media::RangeReader>,
    found: &Probed,
    slot: &SubtitleSlot,
    state: &Mutex<State>,
    listed: &tokio::sync::Notify,
) {
    let count = |what: String| {
        let _ = lib.count_device(TALLY, &what);
    };
    slot.set_frame_rate(found.fps);
    let reference = in_file_reference(reader, found).await;
    let streams = streamed_tracks(found, &reference);
    let (shadow, in_file) = match reference {
        Ok((starts, reason, true)) => {
            tracing::info!("subtitle reference: {reason}");
            count(reason.kind());
            let anchor = mq_server::Anchor::new(starts).with_source(reason.kind());
            return slot.set_reference(Some(anchor));
        }
        Ok((starts, reason, false)) => {
            count(format!("{} shadow", reason.kind()));
            (starts, format!("{reason}, shadow"))
        }
        Err(reason) => {
            count(reason.kind());
            (Vec::new(), reason.to_string())
        }
    };
    listed.notified().await;
    let (hash, why) = hash_reference(slot, state).await;
    count(why.kind());
    if let Some(hash) = hash {
        tracing::info!("subtitle reference: {why} ({in_file})");
        let anchor = hash.with_shadow(shadow).with_source(why.kind());
        return slot.set_reference(Some(anchor));
    }
    match streams {
        Some(tracks) => {
            tracing::info!("subtitle reference: streamed ({in_file}, {why})");
            slot.set_streamed(tracks, &LIVE_STREAMED_PICTURES);
        }
        None => {
            tracing::info!("subtitle reference: audio ({in_file}, {why})");
            slot.set_audio();
        }
    }
}

/// The reference the hash rows make (decision 7): up to [`HASH_ROWS`] rows
/// OpenSubtitles made for this very file, in picker order, read within
/// [`HASH_DEADLINE`]; their majority, and the counts for the log.
async fn hash_reference(
    slot: &SubtitleSlot,
    state: &Mutex<State>,
) -> (Option<mq_server::Anchor>, mq_media::ReferenceReason) {
    let urls: Vec<String> = lock(state)
        .snapshot
        .subtitles
        .iter()
        .filter(|t| t.hash_match)
        .take(HASH_ROWS)
        .map(|t| t.url.clone())
        .collect();
    let deadline = mq_rt::Instant::now() + HASH_DEADLINE;
    let rows = futures_util::future::join_all(urls.iter().map(|url| async move {
        mq_rt::timeout_at(deadline, slot.starts(url))
            .await
            .ok()
            .flatten()
    }))
    .await;
    mq_server::hash_majority(&rows)
}

/// The subtitle tracks whose blocks, read from the bytes served to the
/// player, stand in for the file's own reference
/// (plans/2026-12-11-subtitle-timing-v2.md decision 2): a Matroska file
/// whose subtitle tracks its index leaves out, or whose best indexed one
/// is a picture codec in shadow (PGS and DVB clears are cue points; served
/// blocks show their sizes, 8.5). Any other outcome goes on to audio.
fn streamed_tracks(
    found: &Probed,
    in_file: &InFileReference,
) -> Option<Vec<mq_media::SubtitleTrack>> {
    use mq_media::ReferenceReason::{NoIndex, PictureNotIndexed, TextNotIndexed};
    let probe = found.stream.as_deref()?;
    let matroska = matches!(
        probe.container.value,
        Some(mq_media::Container::Matroska | mq_media::Container::WebM)
    );
    let eligible = matches!(
        in_file,
        Ok((_, _, false)) | Err(NoIndex | TextNotIndexed(_) | PictureNotIndexed(_))
    );
    (matroska && eligible && !probe.subtitles.is_empty()).then(|| probe.subtitles.clone())
}

/// The file's own reference: its starts, why, and whether it applies; or
/// why there is none.
type InFileReference =
    Result<(Vec<u32>, mq_media::ReferenceReason, bool), mq_media::ReferenceReason>;

/// The file's own reference (`mq_media::subtitle_reference`): its starts,
/// why, and whether it applies (a picture codec in shadow does not); or
/// why there is none. The start probe has 1.5 s: a Matroska or MP4 file
/// whose index it did not reach (a torrent's tail still coming) is read
/// again with the reference's own budget.
async fn in_file_reference(
    reader: Option<&dyn mq_media::RangeReader>,
    found: &Probed,
) -> InFileReference {
    use mq_media::{Container, InFile, ReferenceReason};
    let reader = reader.ok_or(ReferenceReason::NoReader)?;
    let cancel = mq_media::CancellationToken::new();
    let probe = match found.stream.as_deref() {
        Some(probe) if probe.seek_index.value.is_some() => probe.clone(),
        // A start probe that never read the head knows no container: read
        // again, as for a file whose index it missed.
        Some(probe)
            if probe.container.value.as_ref().is_some_and(|c| {
                !matches!(c, Container::Matroska | Container::WebM | Container::Mp4)
            }) =>
        {
            return Err(ReferenceReason::NotMatroska);
        }
        _ => {
            let budget = mq_media::ProbeBudget {
                max_bytes: 8 << 20,
                max_time: Duration::from_secs(6),
            };
            mq_media::probe(reader, budget, &cancel).await
        }
    };
    Ok(
        match mq_media::subtitle_reference(reader, &probe, &cancel).await? {
            InFile::Text(starts) => (starts, ReferenceReason::InFileText, true),
            InFile::Mp4(starts) => (starts, ReferenceReason::Mp4Text, true),
            InFile::Pictures(mut pictures) => {
                let lists: Vec<Vec<u32>> = pictures.iter().map(|p| p.starts.clone()).collect();
                let picked =
                    mq_server::pick_picture(&lists).ok_or(ReferenceReason::PicturesDisagree)?;
                let picture = pictures.swap_remove(picked);
                let live = LIVE_PICTURES.contains(&picture.codec);
                let reason = ReferenceReason::InFilePicture {
                    lines: picture.starts.len(),
                    codec: picture.codec,
                };
                (picture.starts, reason, live)
            }
        },
    )
}

/// The note for a track the route could not serve; a file that cannot be
/// read also leaves the list. False when nothing changed.
fn note_trouble(snapshot: &mut PlaybackSnapshot, url: &str, trouble: SubtitleTrouble) -> bool {
    let Some(at) = snapshot.subtitles.iter().position(|t| t.url == url) else {
        return false;
    };
    let (source, problem) = match trouble {
        SubtitleTrouble::Unreachable => (
            snapshot.subtitles[at].source.clone(),
            SubtitleProblem::Unreachable,
        ),
        SubtitleTrouble::Unreadable => (
            snapshot.subtitles.remove(at).source,
            SubtitleProblem::TrackFailed,
        ),
    };
    let removed = trouble == SubtitleTrouble::Unreadable;
    add_note(snapshot, source, problem) || removed
}

/// The start subtitle's file cannot be read (`unreadable`: it leaves the
/// list) or did not come (it stays listed, as it may load when picked
/// again): the next best track not tried yet takes its place as
/// `autoSubtitle`, with no note and no source named, as subtitles are never
/// left to a manual pick; with none left, `start_subtitle_failed`, the list
/// kept. False for any other track (the viewer's own pick keeps its note
/// and stays theirs).
fn start_track_failed(s: &mut State, url: &str, unreadable: bool) -> bool {
    if s.snapshot.auto_subtitle.as_deref() != Some(url) {
        return false;
    }
    if unreadable {
        s.snapshot.subtitles.retain(|t| t.url != url);
    }
    s.start_tried.insert(url.to_owned());
    // ponytail: a copy of the untried tracks, a few dozen at most.
    let tracks: Vec<SubtitleTrack> = s
        .snapshot
        .subtitles
        .iter()
        .filter(|t| !s.start_tried.contains(&t.url))
        .cloned()
        .collect();
    let tracks = &tracks;
    // The title's remembered language spent, the profile's languages in
    // order: subtitles are never left to a manual pick.
    let next = s.start_wants.as_ref().and_then(|w| {
        auto_subtitle(w.remembered.as_deref(), &w.explicit, &w.audio, tracks)
            .or_else(|| auto_subtitle(None, &w.explicit, &w.audio, tracks))
    });
    s.snapshot.start_subtitle_failed = next.is_none();
    s.snapshot.auto_subtitle = next;
    // The first line moved: the second follows it.
    decide_second(s);
    true
}

/// The second line's start track failed as `start_track_failed` reads it: it
/// is tried and the next best of its language takes its place, with no note
/// (the first line's state is the one the viewer reads). False for any other
/// track: a second line the viewer picked keeps its note.
fn second_track_failed(s: &mut State, url: &str, unreadable: bool) -> bool {
    if s.snapshot.auto_second_subtitle.as_deref() != Some(url) {
        return false;
    }
    if unreadable {
        s.snapshot.subtitles.retain(|t| t.url != url);
    }
    s.start_tried.insert(url.to_owned());
    decide_second(s);
    true
}

/// Adds the note once; false when it was there.
fn add_note(snapshot: &mut PlaybackSnapshot, source: String, problem: SubtitleProblem) -> bool {
    let note = SubtitleNote { source, problem };
    let new = !snapshot.subtitle_notes.contains(&note);
    if new {
        snapshot.subtitle_notes.push(note);
    }
    new
}

fn is_built_in(addon: &InstalledAddon) -> bool {
    turkcealtyazi::is_builtin(addon.transport_url.as_str(), Some(&addon.manifest.id))
}

/// The built-in TurkceAltyazi.org tracks (plans/m13-turkcealtyazi.md 3.8):
/// listed at once, ranked when the frame rate is read (the probe waits at
/// most 1.5 s), placed where its row sits among the addons. Once, however
/// many rows stand for it.
#[allow(clippy::too_many_arguments)]
async fn built_in_tracks(
    core: &Core,
    target: &PlayTarget,
    stream: &ParsedStream,
    installed: &[InstalledAddon],
    probed: impl std::future::Future<Output = Probed>,
    wanted: &[String],
    slot: &SubtitleSlot,
    run: u64,
    state: &Arc<Mutex<State>>,
    snapshot: &SharedObservable<PlaybackSnapshot>,
) {
    let Some(position) = installed.iter().position(is_built_in) else {
        return;
    };
    let (Some(digits), Some(want)) = (
        turkcealtyazi::digits(&target.item_id),
        turkcealtyazi::target(target),
    ) else {
        return;
    };
    let site = core.turkcealtyazi();
    let release = &stream.release;
    let mut playing = mq_turkcealtyazi::Playing {
        group: release_group(release),
        source: release.quality,
        cut: release.cut,
        fps: None,
        part: fit::part(stream_name(stream)),
    };
    let probe = async { probed.await.fps };
    let listed = mq_rt::timeout(Deadlines::default().hard, async {
        // The request goes now; the ranking, from the cache, waits for the
        // frame rate.
        let (fps, _) = tokio::join!(probe, site.list(digits, want, &playing));
        playing.fps = fps.map(|fps| fps as f32);
        site.list(digits, want, &playing).await
    })
    .await;
    let listing = listed.unwrap_or(mq_turkcealtyazi::Listing::Problem(
        mq_turkcealtyazi::Problem::Unreachable,
    ));
    let owned = OwnedPlaying {
        group: playing.group.map(str::to_owned),
        source: playing.source,
        cut: playing.cut,
        fps: playing.fps,
        part: playing.part,
        ..OwnedPlaying::default()
    };
    let mut s = lock(state);
    if !current(&s, run) {
        return;
    }
    // The measured rate is the view's to set (`rated`): a listing cut by
    // its deadline has none and must not erase it.
    match listing {
        mq_turkcealtyazi::Listing::Tracks(tracks) => {
            for (rank, found) in tracks.into_iter().enumerate() {
                let url_cell = Arc::new(OnceLock::new());
                let fetch = BuiltInFetch {
                    site: site.clone(),
                    row: found.row.clone(),
                    target: want,
                    playing: owned.clone(),
                    url: url_cell.clone(),
                    state: Arc::downgrade(state),
                    snapshot: snapshot.clone(),
                    run,
                };
                let key = format!("turkcealtyazi:{}", found.row.altid);
                let Some(url) = slot.add_fetched(&key, "tur", fetch.into_fetch()) else {
                    return;
                };
                let _ = url_cell.set(url.clone());
                s.order.insert(url.clone(), (position + 1, rank));
                // A file a download kept is listed once, as kept.
                let known = |k: &SubtitleTrack| k.url == url || k.origin == key;
                if !s.snapshot.subtitles.iter().any(known) {
                    s.snapshot.subtitles.push(built_in_track(url, key, found));
                }
            }
        }
        mq_turkcealtyazi::Listing::Nothing => return,
        mq_turkcealtyazi::Listing::Problem(p) => {
            add_note(&mut s.snapshot, BUILT_IN.into(), problem(p));
        }
    }
    reorder(&mut s, wanted);
    snapshot.set(s.snapshot.clone());
}

/// A built-in TurkceAltyazi.org track: its own label already says what
/// tells its files apart.
fn built_in_track(url: String, origin: String, found: mq_turkcealtyazi::Track) -> SubtitleTrack {
    let label = Some(found.label.clone());
    SubtitleTrack {
        hearing_impaired: found.row.hearing_impaired,
        made: Made::of(found.row.made()),
        name: found.label.clone(),
        base: found.label.clone(),
        origin,
        ..SubtitleTrack::new(url, "tur", label, BUILT_IN, Some(found.label))
    }
}

/// What the playing release says (`fit::Playing`), owned by the view and
/// by a track's fetch.
#[derive(Clone, Default)]
pub(crate) struct OwnedPlaying {
    group: Option<String>,
    source: mq_relparse::Quality,
    cut: Option<mq_relparse::Cut>,
    fps: Option<f32>,
    part: Option<u8>,
    /// Its file name has the word "forced": a title's word, so a
    /// subtitle's name saying it marks nothing.
    title_forced: bool,
}

impl OwnedPlaying {
    /// What its release name says; the frame rate comes from the probe,
    /// the disc from the file name (`fit::part`).
    fn of(release: &mq_relparse::ParsedRelease) -> Self {
        Self {
            group: release_group(release).map(str::to_owned),
            source: release.quality,
            cut: release.cut,
            fps: None,
            part: None,
            title_forced: false,
        }
    }

    /// The playing stream's: its release, and the disc its name says.
    pub(crate) fn of_stream(stream: &ParsedStream) -> Self {
        Self {
            part: fit::part(stream_name(stream)),
            title_forced: forced_mark(stream_name(stream)),
            ..Self::of(&stream.release)
        }
    }

    pub(crate) fn get(&self) -> fit::Playing<'_> {
        fit::Playing {
            group: self.group.as_deref(),
            source: self.source,
            cut: self.cut,
            fps: self.fps,
            part: self.part,
        }
    }
}

/// One built-in track's fetch, run by the subtitle route each time the
/// track loads. `state` is weak: the state owns the lease, which owns this.
#[derive(Clone)]
struct BuiltInFetch {
    site: Arc<mq_turkcealtyazi::Site>,
    row: mq_turkcealtyazi::Row,
    target: mq_turkcealtyazi::Target,
    playing: OwnedPlaying,
    /// The track's URL, known once the slot gave it.
    url: Arc<OnceLock<String>>,
    state: Weak<Mutex<State>>,
    snapshot: SharedObservable<PlaybackSnapshot>,
    run: u64,
}

impl BuiltInFetch {
    fn into_fetch(self) -> mq_server::Fetch {
        let this = Arc::new(self);
        Arc::new(move || {
            let this = this.clone();
            Box::pin(async move { this.fetch().await })
        })
    }

    /// The file's bytes; else the note (and a faulty file leaves the list,
    /// for 6 h) and nothing.
    async fn fetch(&self) -> Option<Vec<u8>> {
        let fetched = self
            .site
            .fetch(&self.row, self.target, &self.playing.get())
            .await;
        if let mq_turkcealtyazi::Fetched::File(bytes) = fetched {
            return Some(bytes);
        }
        let state = self.state.upgrade()?;
        let mut s = lock(&state);
        // A file that cannot be read or did not come: the start subtitle
        // hands over (the site's blocks and changes keep their notes).
        let fault = matches!(fetched, mq_turkcealtyazi::Fetched::Fault { .. });
        let gone = fault
            || matches!(
                fetched,
                mq_turkcealtyazi::Fetched::Problem(mq_turkcealtyazi::Problem::Unreachable)
            );
        if current(&s, self.run)
            && ((gone
                && self
                    .url
                    .get()
                    .is_some_and(|u| start_track_failed(&mut s, u, fault)))
                || note_fetched(&mut s.snapshot, self.url.get(), &fetched))
        {
            self.snapshot.set(s.snapshot.clone());
        }
        None
    }
}

/// The note for a built-in fetch that gave no file: the site's problem
/// keeps the track; a fault of the file takes it off the list.
fn note_fetched(
    snapshot: &mut PlaybackSnapshot,
    url: Option<&String>,
    fetched: &mq_turkcealtyazi::Fetched,
) -> bool {
    use mq_turkcealtyazi::Fetched;
    let note = match fetched {
        Fetched::File(_) => return false,
        Fetched::Problem(p) => problem(*p),
        Fetched::Fault {
            downloads_changed: true,
            ..
        } => SubtitleProblem::Changed,
        Fetched::Fault { .. } => SubtitleProblem::TrackFailed,
    };
    let before = snapshot.subtitles.len();
    if let (Fetched::Fault { .. }, Some(url)) = (fetched, url) {
        snapshot.subtitles.retain(|t| &t.url != url);
    }
    let removed = snapshot.subtitles.len() != before;
    add_note(snapshot, BUILT_IN.into(), note) || removed
}

fn problem(p: mq_turkcealtyazi::Problem) -> SubtitleProblem {
    match p {
        mq_turkcealtyazi::Problem::Unreachable => SubtitleProblem::Unreachable,
        mq_turkcealtyazi::Problem::Blocked => SubtitleProblem::Blocked,
        mq_turkcealtyazi::Problem::Changed => SubtitleProblem::Changed,
    }
}

/// A listed track as the player reads it (its language, the file name's
/// language included, and the hard-of-hearing mark), for the title page's
/// captions (core backlog C34): no address, no source.
pub(crate) fn listed_track(w: &mq_protocol::WireSubtitle) -> SubtitleTrack {
    track(w, "", "", String::new(), false)
}

/// A track served through the loopback server as UTF-8 WebVTT, whatever
/// format and charset the addon's file has; `None` once its playback is
/// released. `title_forced`: the playing file's name has the word
/// "forced" (`OwnedPlaying::title_forced`).
fn track(
    w: &mq_protocol::WireSubtitle,
    source: &str,
    addon_id: &str,
    url: String,
    title_forced: bool,
) -> SubtitleTrack {
    let lang = file_language(w).unwrap_or_else(|| w.lang.clone());
    let mut t = SubtitleTrack::new(url, &lang, w.label.clone(), source, release(w));
    // A file name names a file, not what tells it apart: without a group,
    // source or resolution in it ("sintel_en", "Sintel (2010).eng"), the
    // track reads as its language, and the name says nothing worth a
    // detail line. An addon's own label stays.
    let says_nothing = !labelled(w) && t.release.as_ref() == Some(&t.base);
    if says_nothing {
        t.base.clone_from(&t.language_name);
        t.name.clone_from(&t.language_name);
    }
    let hearing_impaired = w.hearing_impaired || t.hearing_impaired;
    // The word in a film's own title ("Forced Vengeance") is in every
    // file's name: then only the flag counts.
    // ponytail: a real forced file of such a film needs the addon's flag.
    let named = !title_forced && t.release.as_deref().is_some_and(forced_mark);
    let forced = w.forced || named;
    if says_nothing {
        t.release = None;
    }
    // OpenSubtitles marks a match on the hash we sent with `"m": "h"`; any
    // other addon could mark every row, so only its mark counts. Its
    // `fpsMilli` is the rate the file was timed for.
    let hash = hash_match(w, addon_id);
    let fps = w
        .extra
        .get("fpsMilli")
        .and_then(|f| f.as_f64())
        .filter(|f| *f > 0.0)
        .map(|f| (f / 1000.0) as f32);
    let origin = if addon_id.is_empty() || w.id.is_empty() {
        w.url.to_string()
    } else {
        format!("{addon_id}:{}", w.id)
    };
    SubtitleTrack {
        forced,
        hearing_impaired,
        origin,
        made: Made {
            hash,
            fps,
            ..t.made.clone()
        },
        ..t
    }
}

/// A release text that marks a forced track as a word of its own
/// ("Film.2020.forced.srt", "English (Forced)"): OpenSubtitles' rows carry
/// it in the file name, not in the flag.
fn forced_mark(text: &str) -> bool {
    text.split(|c: char| !c.is_alphanumeric())
        .any(|w| w.eq_ignore_ascii_case("forced"))
}

/// OpenSubtitles made `w` for the very file asked about (its hash).
pub(crate) fn hash_match(w: &mq_protocol::WireSubtitle, addon_id: &str) -> bool {
    addon_id == OPENSUBTITLES && w.extra.get("m").and_then(|m| m.as_str()) == Some("h")
}

/// The OpenSubtitles v3 addon's manifest id: the one whose hash match counts.
const OPENSUBTITLES: &str = "org.stremio.opensubtitlesv3";

/// The language a file's name ends in when it says another than the
/// addon's code: OpenSubtitles lists "sintel.he.srt" under English, and the
/// file is Hebrew. Only a last word that names a language the core knows
/// counts ("he", "heb", "hebrew"); a two-letter one only after a dot
/// ("sintel.he", not "sintel_fi_ps"), never a short English word ("It",
/// "Back.to"), and never when the addon's own language is named before it.
/// Region and script words ("tw", "chs", "lat") name no language the core
/// knows, so they never move a track.
fn file_language(w: &mq_protocol::WireSubtitle) -> Option<String> {
    use crate::languages::{is_known, language, primary};
    let file = file_name(w)?;
    let file = file.as_str();
    let stem = file
        .rsplit_once('.')
        .map_or(file, |(stem, ext)| if ext.len() <= 4 { stem } else { file });
    let words: Vec<&str> = stem
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .collect();
    let (last, before) = words.split_last()?;
    let said = language(&w.lang).tag;
    let names =
        |word: &str, tag: &str| is_known(word) && primary(&language(word).tag) == primary(tag);
    let english_word = ENGLISH_WORDS.contains(&last.to_lowercase().as_str());
    let dotted = last.len() > 2 || stem.ends_with(&format!(".{last}"));
    (is_known(last)
        && dotted
        && !english_word
        && !names(last, &said)
        && !before.iter().any(|w| names(w, &said)))
    .then(|| (*last).to_owned())
}

/// Short English words that are also language codes ("it" Italian, "is"
/// Icelandic, "hi" Hindi and the hard-of-hearing mark): a title's last word,
/// never a file's language.
pub(crate) const ENGLISH_WORDS: &[&str] = &[
    "an", "as", "be", "ha", "hi", "id", "is", "it", "la", "lo", "mi", "my", "ne", "no", "or", "so",
    "to",
];

/// Whether the addon gave the track a label of its own, one that says more
/// than its language and is no file name: then it names the track as the
/// addon wrote it.
fn labelled(w: &mq_protocol::WireSubtitle) -> bool {
    let language = crate::languages::language(&w.lang);
    w.label.as_deref().map(str::trim).is_some_and(|l| {
        !l.is_empty()
            && !l.eq_ignore_ascii_case(&language.name)
            && !l.eq_ignore_ascii_case(&w.lang)
            && labelled_file(l).is_none()
    })
}

/// The file a track names: OpenSubtitles' `subtitleFileName`, else a label
/// that is a file name (`labelled_file`).
fn file_name(w: &mq_protocol::WireSubtitle) -> Option<String> {
    let file = w.extra.get("subtitleFileName").and_then(|f| f.as_str());
    let file = file.map(str::trim).filter(|f| !f.is_empty());
    file.map(str::to_owned)
        .or_else(|| w.label.as_deref().and_then(labelled_file))
}

/// The file name in a label that carries one, as SubSense writes its
/// labels: "OpenSubtitles · [SRT] · sintel_en.srt" names the provider (an
/// addon name a viewer never reads), the format and the file. The last
/// part after a middle dot or a bar, without bracketed tags, when the label
/// has a bracketed tag or ends in a subtitle file's extension; `None` for a
/// label that is just words ("English (Forced)", "Spanish · Latin America").
fn labelled_file(label: &str) -> Option<String> {
    const EXTENSIONS: [&str; 7] = ["srt", "vtt", "ass", "ssa", "sub", "smi", "txt"];
    let tagged = label.contains('[') && label.contains(']');
    let last = label.rsplit(['·', '|']).next().unwrap_or(label);
    let mut file = String::new();
    let mut depth = 0u32;
    for c in last.chars() {
        match c {
            '[' => depth += 1,
            ']' => depth = depth.saturating_sub(1),
            _ if depth == 0 => file.push(c),
            _ => {}
        }
    }
    let file = file.trim();
    let extension = file
        .rsplit_once('.')
        .is_some_and(|(_, ext)| EXTENSIONS.iter().any(|e| ext.eq_ignore_ascii_case(e)));
    (!file.is_empty() && (tagged || extension)).then(|| file.to_owned())
}

/// The release a file was made for, as the addon names it: its own label,
/// or the file name (`file_name`, without its extension), or
/// OpenSubtitles' release name.
fn release(w: &mq_protocol::WireSubtitle) -> Option<String> {
    let extra = |key: &str| {
        w.extra
            .get(key)?
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty())
    };
    let file = file_name(w).map(|f| {
        f.rsplit_once('.')
            .filter(|(_, ext)| ext.len() <= 4)
            .map_or(f.clone(), |(stem, _)| stem.to_owned())
    });
    // A label that only names the language says nothing of the release.
    let text = w
        .label
        .clone()
        .filter(|_| labelled(w))
        .or(file)
        .or_else(|| extra("movieReleaseName").map(str::to_owned))?;
    // At most 80 characters: a line in a menu.
    Some(text.chars().take(80).collect())
}

/// What the probe read of the playing file: its frame rate and its audio
/// language (the default track's, else the first's), as tags.
#[derive(Debug, Clone, Default)]
struct Probed {
    fps: Option<f64>,
    audio: Vec<String>,
    /// Every audio track's language, in the file's order.
    tracks: Vec<String>,
    /// An audio track is described for blind and low-vision viewers.
    described: bool,
    /// All it read, for the subtitle reference.
    stream: Option<Arc<mq_media::StreamProbe>>,
}

/// `mq_media::probe` on the playback's reader, within 2 MB and 1.5 s;
/// nothing without a reader.
async fn probe_video(reader: Option<&dyn mq_media::RangeReader>) -> Probed {
    let Some(reader) = reader else {
        return Probed::default();
    };
    let budget = mq_media::ProbeBudget::default();
    let found = mq_media::probe(reader, budget, &mq_media::CancellationToken::new()).await;
    let fps = found.video.as_ref().and_then(|v| v.fps.value);
    let tag = |a: &mq_media::AudioTrack| {
        a.language
            .value
            .clone()
            .filter(|l| !l.eq_ignore_ascii_case("und"))
            .map(|l| crate::languages::language(&l).tag)
    };
    let track = found
        .audio
        .iter()
        .find(|a| a.default.value == Some(true))
        .or(found.audio.first());
    let audio = track.and_then(tag).into_iter().collect();
    let tracks = found.audio.iter().filter_map(tag).collect();
    let described = found
        .audio
        .iter()
        .any(|a| a.audio_description.value == Some(true));
    Probed {
        fps,
        audio,
        tracks,
        described,
        stream: Some(Arc::new(found)),
    }
}

/// The device's language while the profile has never set its subtitle
/// languages (`Core::subtitle_languages_set`): an empty list it chose is No
/// subtitles, and stays so.
fn start_device(core: &Core, state: &Mutex<State>) -> Option<String> {
    let device = lock(state).device_language.clone();
    device.filter(|_| !core.subtitle_languages_set())
}

/// The languages a start subtitle is looked for in: the profile's subtitle
/// languages, else the device's language, so a profile that skipped the
/// subtitles step still starts with subtitles (the owner: the best subtitle
/// is turned on, never left to a manual pick), whatever its audio
/// languages say. `auto_subtitle` still drops the audio's own language, so
/// an English device with English audio starts with none, as the
/// onboarding step's English-device rule does.
fn subtitle_wants(set: &[String], device: Option<&str>) -> Vec<String> {
    let tag = |l: &str| crate::languages::language(l).tag;
    if set.is_empty() {
        device.map(tag).into_iter().collect()
    } else {
        set.iter().map(|l| tag(l)).collect()
    }
}

/// The audio's languages: the first of `wanted` (`audioLanguages`) the file
/// has, as the players start it, else the file's default; the release's
/// when the file says none.
fn audio_of(probed: Probed, stream: &ParsedStream, wanted: &[String]) -> Vec<String> {
    use crate::languages::primary;
    let release: Vec<String> = stream
        .release
        .languages
        .iter()
        .map(|l| crate::languages::language(l).tag)
        .collect();
    let listed = if probed.tracks.is_empty() {
        &release
    } else {
        &probed.tracks
    };
    if let Some(w) = wanted
        .iter()
        .find(|w| listed.iter().any(|l| primary(l) == primary(w)))
    {
        return vec![w.clone()];
    }
    if probed.audio.is_empty() {
        release
    } else {
        probed.audio
    }
}

/// What the start subtitle is chosen with, read once per settle: the
/// title's remembered choice, the profile's subtitle languages (else the
/// device's, `subtitle_wants`) and the audio's.
#[derive(Clone)]
struct StartWants {
    remembered: Option<String>,
    explicit: Vec<String>,
    audio: Vec<String>,
    /// The profile's second line: `AUDIO` or a tag (`Prefs::second_subtitle`).
    second: Option<String>,
    /// The audio's first language, the one `AUDIO` reads as; the title's
    /// original language when neither the file nor the release names one.
    spoken: Option<String>,
}

impl StartWants {
    fn read(core: &Core, target: &PlayTarget, audio: Vec<String>, device: Option<&str>) -> Self {
        let prefs = core.prefs();
        Self {
            remembered: remembered_subtitle(core, target),
            explicit: subtitle_wants(&prefs.subtitle_languages, device),
            second: prefs.second_subtitle.map(|l| {
                if l == AUDIO {
                    l
                } else {
                    crate::languages::language(&l).tag
                }
            }),
            // An untagged track ("AAC, stereo") speaks the original language
            // as TMDB names it (the Pixel walk, 2026-11-01).
            // ponytail: only an answer already held (the title page's or
            // `spawn_original`'s); none held at the settle stays unknown.
            spoken: audio.first().cloned().or_else(|| {
                core.original_language_held(&target.item_id, &target.kind)
                    .flatten()
            }),
            audio,
        }
    }

    fn first(&self) -> Option<&str> {
        first_language(self.remembered.as_deref(), &self.explicit, &self.audio)
    }
}

/// Decides the source's start subtitle once: early (`last` false) only when
/// a track in the first language (`first_language`) is listed, as a slower
/// source may bring one; any other pick when every source has answered,
/// which also ends `subtitles_pending`. A pick before it stays the pick.
/// True once there is nothing left to decide early.
fn settle_start(
    state: &Mutex<State>,
    snapshot: &SharedObservable<PlaybackSnapshot>,
    run: u64,
    wants: &StartWants,
    last: bool,
) -> bool {
    let mut s = lock(state);
    if !current(&s, run) {
        return true;
    }
    if s.start_settled || (s.subtitle_picked && !last) {
        // The viewer's pick decided the first line: the second may follow it now.
        if s.start_wants.is_none() {
            s.start_wants = Some(wants.clone());
            s.snapshot.spoken_language = wants.spoken.clone();
            if !last {
                snapshot.set(s.snapshot.clone());
            }
        }
        if last {
            s.snapshot.subtitles_pending = false;
            if !s.second_settled {
                decide_second(&mut s);
            }
            snapshot.set(s.snapshot.clone());
        }
        return true;
    }
    let pick = auto_subtitle(
        wants.remembered.as_deref(),
        &wants.explicit,
        &wants.audio,
        &s.snapshot.subtitles,
    )
    .filter(|_| !s.subtitle_picked);
    let first = wants.first();
    let in_first = pick.as_ref().is_some_and(|url| {
        s.snapshot.subtitles.iter().any(|t| {
            &t.url == url
                && first.is_some_and(|f| {
                    crate::languages::primary(&t.language) == crate::languages::primary(f)
                })
        })
    });
    if !(in_first || last) {
        return false;
    }
    s.start_settled = true;
    s.start_wants = Some(wants.clone());
    s.snapshot.auto_subtitle = pick;
    s.snapshot.spoken_language = wants.spoken.clone();
    if last {
        s.snapshot.subtitles_pending = false;
        // One publish with both lines: the list settles with its second line
        // in. A settled second line stays, whatever a later source listed.
        if !s.second_settled {
            decide_second(&mut s);
        }
    }
    snapshot.set(s.snapshot.clone());
    true
}

/// Decides the second line as `settle_start` decides the first, never
/// before it: early (`last` false) once a track in its language is listed,
/// else with whatever is listed when every source has answered. A slower
/// source never changes a settled second line; a change of the first line
/// still does (`decide_second`). True once there is nothing left to decide
/// early.
fn settle_second(
    state: &Mutex<State>,
    snapshot: &SharedObservable<PlaybackSnapshot>,
    run: u64,
    wants: &StartWants,
    last: bool,
) -> bool {
    let mut s = lock(state);
    if !current(&s, run) || s.second_settled || s.second_picked || wants.second.is_none() {
        return true;
    }
    // Never before the first line is decided: by its settle or the viewer.
    if s.start_wants.is_none() {
        return false;
    }
    let changed = decide_second(&mut s);
    if changed {
        snapshot.set(s.snapshot.clone());
    }
    if s.snapshot.auto_second_subtitle.is_none() && !last {
        return false;
    }
    s.second_settled = true;
    true
}

/// Sets `autoSecondSubtitle` from what the first line was decided with
/// (`start_wants`) and the first line in effect: the viewer's pick, else
/// `autoSubtitle`'s track. Nothing before the first decision, nothing once
/// the viewer picked a second line. True when it changed.
fn decide_second(s: &mut State) -> bool {
    if s.second_picked {
        return false;
    }
    let Some(wants) = &s.start_wants else {
        return false;
    };
    let first = if s.subtitle_picked {
        s.first_picked.clone()
    } else {
        let auto = s.snapshot.auto_subtitle.as_deref();
        s.snapshot
            .subtitles
            .iter()
            .find(|t| Some(t.url.as_str()) == auto)
            .map(|t| t.language.clone())
    };
    let pick = auto_second_subtitle(
        wants.second.as_deref(),
        wants.spoken.as_deref(),
        first.as_deref(),
        &s.snapshot.subtitles,
        &s.start_tried,
    );
    if pick == s.snapshot.auto_second_subtitle {
        return false;
    }
    s.snapshot.auto_second_subtitle = pick;
    true
}

/// The second line's track (plans/dual-subtitles.md 3.2): the wanted
/// language (`AUDIO` reads as the spoken one); none when it is the first
/// line's (by primary language); else its best track as `auto_subtitle`
/// finds it, never a forced one or one already tried.
fn auto_second_subtitle(
    wanted: Option<&str>,
    spoken: Option<&str>,
    first: Option<&str>,
    tracks: &[SubtitleTrack],
    tried: &HashSet<String>,
) -> Option<String> {
    use crate::languages::primary;
    let tag = match wanted? {
        AUDIO => spoken?,
        tag => tag,
    };
    if first.is_some_and(|f| primary(f) == primary(tag)) {
        return None;
    }
    let plain = || {
        tracks
            .iter()
            .filter(|t| !t.forced && !tried.contains(&t.url))
    };
    plain()
        .find(|t| t.language == tag)
        .or_else(|| plain().find(|t| primary(&t.language) == primary(tag)))
        .map(|t| t.url.clone())
}

/// How the profile's second line names the spoken language.
const AUDIO: &str = "audio";

/// The language the start subtitle wants most: the title's remembered one,
/// else the profile's first subtitle language the audio is not in; None for
/// Off or none set.
fn first_language<'a>(
    remembered: Option<&'a str>,
    explicit: &'a [String],
    audio: &[String],
) -> Option<&'a str> {
    use crate::languages::primary;
    match remembered {
        Some(OFF) => None,
        Some(tag) => Some(tag),
        None => explicit
            .iter()
            .find(|e| !audio.iter().any(|a| primary(a) == primary(e)))
            .map(String::as_str),
    }
}

/// The track the apps turn on at start, if any (plans/m13-subtitle-languages.md
/// 6), from the snapshot's order:
/// - the user's own choice for this title wins: Off turns nothing on, a
///   language turns on its best track;
/// - else the profile's subtitle languages in order, each skipped when the
///   audio is in it: the best track of the first left that has one.
fn auto_subtitle(
    remembered: Option<&str>,
    explicit: &[String],
    audio: &[String],
    tracks: &[SubtitleTrack],
) -> Option<String> {
    use crate::languages::primary;
    // A forced track only covers foreign lines: never turned on as a
    // language's subtitles.
    let plain = || tracks.iter().filter(|t| !t.forced);
    let best = |tag: &str| {
        let exact = plain().find(|t| t.language == tag);
        exact
            .or_else(|| plain().find(|t| primary(&t.language) == primary(tag)))
            .map(|t| t.url.clone())
    };
    match remembered {
        Some(OFF) => None,
        Some(tag) => best(tag),
        None => explicit
            .iter()
            // Subtitles in the audio's own language are not wanted.
            .filter(|e| !audio.iter().any(|a| primary(a) == primary(e)))
            .find_map(|e| best(e)),
    }
}

/// How a title's memory says the user turned subtitles off.
const OFF: &str = "off";

/// How long the start subtitle waits for every subtitle source before it
/// goes with the tracks listed: OpenSubtitles answers in 0.1 to 0.2 s and
/// the first frame shows at about 0.4 s, so subtitles come with the first
/// seconds of picture (the owner's lead, 2026-10-23).
const START_SUBTITLE_WAIT: Duration = Duration::from_secs(1);

/// The profile's subtitle languages with `tag`, the language of a track the
/// user picked, first: each language once, by its tag (an older "tur" gives
/// way to "tr"), a regional tag kept as picked. None when it is first
/// already, or when the track names no language the core knows.
fn picked_first(languages: &[String], tag: &str) -> Option<Vec<String>> {
    use crate::languages::{is_known, language, primary};
    if !is_known(primary(tag)) || languages.first().is_some_and(|l| l == tag) {
        return None;
    }
    let rest = languages.iter().filter(|l| language(l).tag != tag).cloned();
    Some(std::iter::once(tag.to_owned()).chain(rest).collect())
}

/// The user's subtitle choice for this title: `OFF` or a language tag.
fn remembered_subtitle(core: &Core, target: &PlayTarget) -> Option<String> {
    stream_memory(core, target)?
        .get("subtitle")?
        .as_str()
        .map(str::to_owned)
}

/// Where a title's memory keeps the newest subtitle delay it remembers:
/// `{key, videoId, origin, ratio, offsetMs}` (plans/player-polish.md 2g),
/// the one an older app reads.
const DELAY: &str = "subtitleDelay";

/// The one before it, for the other subtitle line (plans/dual-subtitles.md
/// 3.3), in the same shape.
const DELAY_BEFORE: &str = "subtitleDelayBefore";

/// The stepper's reach either way.
const MAX_DELAY_MS: i64 = 60_000;

/// The title's stream memory (synced: it belongs to the file pair, not the
/// device).
fn stream_memory(core: &Core, target: &PlayTarget) -> Option<serde_json::Value> {
    let memory = core
        .library()
        .stream_memory(core.profile(), &target.item_id)
        .ok()??;
    serde_json::from_str(&memory).ok()
}

/// A subtitle timing the title remembers: the track's origin
/// (`SubtitleTrack::origin`) and the pair its times are drawn with.
#[derive(Debug, Clone, PartialEq)]
struct Kept {
    origin: String,
    ratio: f64,
    offset_ms: i32,
    /// Written with its ratio meant (`"exact": true`): by a core that
    /// times subtitles. An older core writes every entry at ratio 1, and
    /// drops the mark when it rewrites one.
    exact: bool,
}

/// The subtitle timings the title remembers for the version `key` of this
/// video, newest first. An entry for another version or video counts for
/// nothing; the older one is dropped when it names the newest's track (an
/// older app rewrote the newest). A ratio that is none of the known ones
/// reads as 1.
fn remembered_delay(core: &Core, target: &PlayTarget, key: &str) -> Vec<Kept> {
    let Some(memory) = stream_memory(core, target) else {
        return Vec::new();
    };
    let entry = |delay: &serde_json::Value| -> Option<Kept> {
        if delay["key"].as_str() != Some(key) || delay["videoId"].as_str() != Some(&target.video_id)
        {
            return None;
        }
        let ms = delay["offsetMs"]
            .as_i64()?
            .clamp(-MAX_DELAY_MS, MAX_DELAY_MS) as i32;
        Some(Kept {
            origin: delay["origin"].as_str()?.to_owned(),
            ratio: mq_server::known_ratio(delay["ratio"].as_f64().unwrap_or(1.0)),
            offset_ms: ms,
            exact: delay["exact"].as_bool() == Some(true),
        })
    };
    let mut delay: Vec<Kept> = entry(&memory[DELAY]).into_iter().collect();
    if let Some(before) = entry(&memory[DELAY_BEFORE])
        && delay.first().is_none_or(|k| k.origin != before.origin)
    {
        delay.push(before);
    }
    delay
}

/// A track's automatic pair: its `timing`, else `(1, 0)`.
fn automatic(t: &SubtitleTrack) -> (f64, i32) {
    t.timing.map_or((1.0, 0), |t| (t.ratio, t.offset_ms))
}

/// The pair a track is drawn with, `(ratio, delayMs)`: its remembered
/// entry, else its automatic pair. An entry an older core wrote (no
/// `exact`) keeps its offset and takes the automatic ratio; at offset 0
/// it says nothing (an older core never keeps a 0 of its own).
fn applied(delay: &[Kept], t: &SubtitleTrack) -> (f64, i32) {
    let (ratio, offset) = automatic(t);
    match delay.iter().find(|k| k.origin == t.origin) {
        Some(k) if k.exact => (k.ratio, k.offset_ms),
        Some(k) if k.offset_ms != 0 => (ratio, k.offset_ms),
        _ => (ratio, offset),
    }
}

/// The video's bytes in process, for the subtitle hash and the frame rate:
/// over the playback's own cache and cursors; none for passthrough.
async fn video_reader(
    upstream: &Upstream,
    reader: Option<Box<dyn mq_media::RangeReader>>,
) -> Option<Box<dyn mq_media::RangeReader>> {
    match upstream {
        Upstream::Http { .. } | Upstream::File { .. } => reader,
        #[cfg(feature = "torrent")]
        Upstream::Torrent { claim, file } => match claim.open_reader(*file).await {
            Ok(reader) => Some(Box::new(TorrentBytes(reader)) as Box<dyn mq_media::RangeReader>),
            Err(e) => {
                tracing::warn!("torrent reader for the subtitle hash: {e}");
                None
            }
        },
    }
}

/// The OpenSubtitles hash and size when they can be had (first and last
/// 64 KiB, read in process for files), and the filename.
pub(crate) async fn video_extra(
    reader: Option<&dyn mq_media::RangeReader>,
    filename: Option<&str>,
) -> Vec<ExtraValue> {
    let mut extra = Vec::new();
    // Origins that ignore Range give no hash; filename and id still match.
    if let Some(reader) = reader
        && let Ok(Ok((hash, size))) =
            mq_rt::timeout(HASH_TIMEOUT, mq_media::opensubtitles_hash(reader)).await
    {
        extra.push(extra_value("videoHash", hash));
        extra.push(extra_value("videoSize", size.to_string()));
    }
    if let Some(name) = filename {
        extra.push(extra_value("filename", name.to_owned()));
    }
    extra
}

/// Asks every subtitles addon for this video with `extra`, and adds tracks
/// to the snapshot as each addon answers, while `run` is still the view's.
/// The built-in source's rows are never asked (`built_in_tracks`).
async fn find_subtitles(
    core: &Core,
    target: &PlayTarget,
    installed: &[InstalledAddon],
    extra: Vec<ExtraValue>,
    wanted: &[String],
    (slot, run, state, snapshot): (
        &SubtitleSlot,
        u64,
        &Mutex<State>,
        &SharedObservable<PlaybackSnapshot>,
    ),
) {
    let path = ResourcePath {
        resource: "subtitles".into(),
        r#type: target.kind.clone(),
        id: target.video_id.clone(),
        extra,
    };
    let addons: Vec<_> = installed
        .iter()
        .filter(|a| a.supports(&path) && !is_built_in(a))
        .cloned()
        .collect();
    let mut fanout = core.addons().fan_out(&addons, &path, Deadlines::default());
    while let Some(event) = fanout.next().await {
        let AddonEvent::Arrived {
            addon_id,
            transport_url,
            body,
            ..
        } = event
        else {
            continue;
        };
        let addon = addons.iter().find(|a| a.transport_url == transport_url);
        let source = addon.map_or(addon_id.clone(), |a| a.manifest.name.clone());
        let position = installed
            .iter()
            .position(|a| a.transport_url == transport_url)
            .map_or(usize::MAX, |at| at + 1);
        let found = decode_subtitles(&body)
            .map(|r| r.subtitles)
            .unwrap_or_default();
        // One file, one loopback address: compare by it. The fetch has the
        // scope of the install that answered.
        let mut listed = Vec::with_capacity(found.len());
        for (rank, w) in found.iter().enumerate() {
            let Some(url) = slot.add(w.url.as_str(), &w.lang, Some(&transport_url)) else {
                return;
            };
            listed.push((rank, url, w));
        }
        // Read outside the playback's lock, once per file not listed yet.
        let (known, title_forced): (std::collections::HashSet<String>, bool) = {
            let s = lock(state);
            if !current(&s, run) {
                return;
            }
            let known = s.snapshot.subtitles.iter().map(|t| t.url.clone()).collect();
            (known, s.playing.title_forced)
        };
        let fresh: Vec<SubtitleTrack> = listed
            .iter()
            .filter(|(_, url, _)| !known.contains(url))
            .map(|(_, url, w)| track(w, &source, &addon_id, url.clone(), title_forced))
            .collect();
        let mut s = lock(state);
        if !current(&s, run) {
            return;
        }
        for (rank, url, _) in &listed {
            s.order.entry(url.clone()).or_insert((position, *rank));
        }
        for t in fresh {
            // A file a download kept is listed once, as kept.
            let known = |k: &SubtitleTrack| k.url == t.url || k.origin == t.origin;
            if !s.snapshot.subtitles.iter().any(known) {
                s.snapshot.subtitles.push(t);
            }
        }
        reorder(&mut s, wanted);
        snapshot.set(s.snapshot.clone());
    }
}

/// The tracks a download of this version kept (plans/offline-downloads.md
/// 4.10), served from their files, ordered as their sources listed them.
// mq-rt: native-only (no downloads on wasm)
#[cfg(not(target_arch = "wasm32"))]
fn add_kept_tracks(
    core: &Core,
    target: &PlayTarget,
    stream: &ParsedStream,
    wanted: &[String],
    (slot, run, state, snapshot): (
        &SubtitleSlot,
        u64,
        &Mutex<State>,
        &SharedObservable<PlaybackSnapshot>,
    ),
) {
    let kept = core
        .downloads()
        .kept_subtitles(&target.item_id, &target.video_id, &stream.key);
    if kept.is_empty() {
        return;
    }
    let title_forced = lock(state).playing.title_forced;
    let mut tracks = Vec::new();
    for (stored, path) in kept {
        let fetch: mq_server::Fetch = Arc::new(move || {
            let path = path.clone();
            Box::pin(async move { tokio::fs::read(path).await.ok() })
        });
        let w = &stored.wire;
        let key = format!("kept:{}:{}", stored.addon_id, w.url);
        let Some(url) = slot.add_fetched(&key, &w.lang, fetch) else {
            return;
        };
        let t = track(w, &stored.source, &stored.addon_id, url, title_forced);
        tracks.push((t, stored.position, stored.rank));
    }
    let mut s = lock(state);
    if !current(&s, run) {
        return;
    }
    for (t, position, rank) in tracks {
        s.order.entry(t.url.clone()).or_insert((position, rank));
        if !s.snapshot.subtitles.iter().any(|k| k.origin == t.origin) {
            s.snapshot.subtitles.push(t);
        }
    }
    reorder(&mut s, wanted);
    snapshot.set(s.snapshot.clone());
}

fn extra_value(name: &str, value: String) -> ExtraValue {
    ExtraValue {
        name: name.into(),
        value,
    }
}

/// The languages wanted most, first, as language tags: the profile's
/// subtitle languages, then the audio languages the pick was ranked with
/// (the profile's, else the device's, then English, as for audio), or the
/// profile's audio languages without a pick.
fn preferred_languages(core: &Core, state: &Mutex<State>, device: Option<&str>) -> Vec<String> {
    let prefs = core.prefs();
    let picked = lock(state).languages.clone();
    let audio = if picked.is_empty() {
        prefs.streams.languages
    } else {
        picked
    };
    let mut tags: Vec<String> = Vec::new();
    for code in subtitle_wants(&prefs.subtitle_languages, device)
        .iter()
        .chain(&audio)
    {
        let tag = crate::languages::language(code).tag;
        if !tags.contains(&tag) {
            tags.push(tag);
        }
    }
    tags
}

/// Tracks grouped by language: the preferred languages first in their
/// order (a regional one, "pt-BR", counts with its language), then the
/// others by English name. Within a language, by the release match against
/// the playing release (`fit::misses`, plans/player-polish.md 2g: forced
/// and split files last, then the file's own hash, the group, a capture, a
/// PAL rate, the cut, the source family, a track for the hard of hearing
/// after a plain one, the same rate), then by the source's place in the
/// installed list (the stream's own first), then the source's own rank,
/// whenever each answered. Then each track's `name`: two that would read
/// the same in one language are numbered in that order. A track `fits`
/// when it names the playing group.
fn reorder(s: &mut State, preferred: &[String]) {
    let State {
        snapshot,
        order,
        playing,
        delay,
        ..
    } = s;
    let playing = playing.get();
    let rank = |tag: &str| {
        let primary = crate::languages::primary(tag);
        preferred.iter().position(|p| p == tag).or_else(|| {
            preferred
                .iter()
                .position(|p| crate::languages::primary(p) == primary)
        })
    };
    snapshot.subtitles.sort_by_cached_key(|t| {
        (
            rank(&t.language).unwrap_or(usize::MAX),
            t.language_name.to_lowercase(),
            t.language.clone(),
            fit::misses(&t.made(), &playing),
            order.get(&t.url).copied().unwrap_or((usize::MAX, 0)),
        )
    });
    let base = |t: &SubtitleTrack| t.base.clone();
    let mut seen: HashMap<(String, String), usize> = HashMap::new();
    let mut total: HashMap<(String, String), usize> = HashMap::new();
    for t in &snapshot.subtitles {
        *total.entry((t.language.clone(), base(t))).or_default() += 1;
    }
    for t in &mut snapshot.subtitles {
        let key = (t.language.clone(), base(t));
        let n = seen.entry(key.clone()).or_default();
        *n += 1;
        t.name = if total[&key] > 1 {
            format!("{} {}", key.1, n)
        } else {
            key.1
        };
        t.fits = fit::same_group(&t.made.text, playing.group);
        t.hash_match = t.made.hash;
        t.same_source = (t.made.family)
            .filter(|f| Some(*f) == fit::family(playing.source))
            .map(SourceFamily::from);
        (t.ratio, t.delay_ms) = applied(delay, t);
        t.made_for_fps = fit::misses(&t.made(), &playing)
            .rate
            .then_some(t.made.fps)
            .flatten();
    }
}

/// The episode after this one in season and episode order, skipping
/// specials (season 0) unless a special is playing and episodes not out yet.
async fn next_episode(core: &Core, target: &PlayTarget) -> Option<NextEpisode> {
    target.season?;
    // With no meta (offline, past the addon cache), the next downloaded
    // episode (plans/offline-downloads.md 4.12.5, code review r1 M3).
    let meta = match core.fetch_meta(&target.kind, &target.item_id).await {
        Ok((meta, _)) => meta,
        Err(_) => core
            .downloads()
            .downloaded_meta(&target.kind, &target.item_id)?,
    };
    next_after(&meta, &target.video_id)
}

/// The released episode after `video_id` in `meta`, shared with Home's
/// Next Up. An episode not out yet ends the search: the ones after it are
/// not out either, whatever their dates say.
pub(crate) fn next_after(meta: &mq_protocol::MetaItem, video_id: &str) -> Option<NextEpisode> {
    let now = mq_library::hlc::now_ms() as i64;
    following(meta, video_id)
        .filter(|(v, _)| aired(v, now))
        .map(|(v, s)| NextEpisode {
            video_id: v.id.clone(),
            title: v.title.clone(),
            season: s.season,
            episode: s.episode,
            thumbnail: v.thumbnail.clone(),
        })
}

/// The episode after `video_id` in season and episode order, out or not,
/// skipping specials (season 0) unless a special is the current one. Shared
/// by Next Up, the player's Up Next and the title page's Play.
pub(crate) fn following<'a>(
    meta: &'a mq_protocol::MetaItem,
    video_id: &str,
) -> Option<(
    &'a stremio_core::types::resource::Video,
    &'a stremio_core::types::resource::SeriesInfo,
)> {
    let current = meta
        .videos
        .iter()
        .find(|v| v.id == video_id)?
        .series_info
        .clone()?;
    meta.videos
        .iter()
        .filter_map(|v| Some((v, v.series_info.as_ref()?)))
        .filter(|(_, s)| s.season > 0 || current.season == 0)
        .filter(|(_, s)| (s.season, s.episode) > (current.season, current.episode))
        .min_by_key(|(_, s)| (s.season, s.episode))
}

/// Out by `now_ms`: no date counts as out.
pub(crate) fn aired(video: &stremio_core::types::resource::Video, now_ms: i64) -> bool {
    video
        .released
        .is_none_or(|r| r.timestamp_millis() <= now_ms)
}

/// Where this play reached: the last position the player reported, when it
/// is one to resume at (`resume_point`) in a file of the title's runtime.
fn played_to(s: &State) -> Option<u64> {
    let (pos, dur) = s.last.filter(|&(_, dur)| !off_runtime(s.runtime_s, dur))?;
    resume_point(Some((pos as i64, dur as i64)))
}

/// Where a play of a video resumes, from its saved `(position, duration)`:
/// none at its start or once it is finished.
pub(crate) fn resume_point(progress: Option<(i64, i64)>) -> Option<u64> {
    progress
        .filter(|&(pos, dur)| pos > 0 && (dur == 0 || (pos as f64) < dur as f64 * FINISHED_RATIO))
        .map(|(pos, _)| pos as u64)
}

/// The name a stream's file goes by: its file name, else the addon's.
fn stream_name(stream: &ParsedStream) -> &str {
    stream.filename.as_deref().unwrap_or(&stream.raw_name)
}

/// Keeps the stream that started playing for this title, so Versions for its
/// next episode prefers the same release line; for a torrent, the file it
/// played (`played`: its index and length) and the video, for "On this
/// device" (`kept_start`).
fn remember_stream(
    core: &Core,
    target: &PlayTarget,
    stream: &ParsedStream,
    played: Option<(usize, u64)>,
) {
    let mut memory = serde_json::json!({
        "key": stream.key,
        "addonId": stream.addon_id,
        "release": stream_name(stream),
    });
    if let (Some((file, len)), Source::Torrent { info_hash, .. }) = (played, &stream.source) {
        memory["torrent"] = serde_json::json!({
            "hash": info_hash.to_ascii_lowercase(),
            "file": file,
            "len": len,
            "videoId": target.video_id,
        });
    }
    let old = stream_memory(core, target).unwrap_or_default();
    // The user's subtitle choice for the title stays,
    if let Some(choice) = old.get("subtitle") {
        memory["subtitle"] = choice.clone();
    }
    // and the subtitle delays (one per line) while the version and the
    // video are the same.
    for name in [DELAY, DELAY_BEFORE] {
        let delay = &old[name];
        if delay["key"].as_str() == Some(&stream.key)
            && delay["videoId"].as_str() == Some(&target.video_id)
        {
            memory[name] = delay.clone();
        }
    }
    if let Err(e) = core.library().set_stream_memory(
        core.profile(),
        &target.item_id,
        stream.binge_group.as_deref(),
        &memory.to_string(),
        core.clock(),
    ) {
        tracing::warn!("stream memory write failed: {e}");
    }
}

/// The core's words for a version, or a title, that starts from what this
/// device keeps (plans/player-polish.md 2b).
pub(crate) const ON_DEVICE: &str = "On this device";

/// The core's words for a version an offline download keeps
/// (plans/offline-downloads.md 4.12).
pub(crate) const DOWNLOADED: &str = "Downloaded";

/// The key of the stream `item_id` last played for `video_id`, when it is a
/// torrent whose start at the video's resume point this device holds: its
/// details and what Ready waits on there are on disk (`Engine::cached`), so
/// it starts with no peer. Starts no engine: with none running, the data
/// folder answers alone (`mq_engine::cached_on_disk`).
#[cfg(feature = "torrent")]
pub(crate) async fn kept_start(core: &Core, item_id: &str, video_id: &str) -> Option<String> {
    let kept = kept_torrent(core, item_id, video_id)?;
    held_here(core, &kept).await?.then_some(kept.key).flatten()
}

/// The torrent `item_id`'s stream memory keeps for `video_id` and the byte
/// its resume starts at.
#[cfg(feature = "torrent")]
#[derive(Clone)]
pub(crate) struct KeptTorrent {
    pub(crate) hash: String,
    pub(crate) file: usize,
    pub(crate) at: u64,
    pub(crate) key: Option<String>,
}

/// The torrent the last play of `item_id` used, when it played `video_id`.
#[cfg(feature = "torrent")]
pub(crate) fn kept_torrent(core: &Core, item_id: &str, video_id: &str) -> Option<KeptTorrent> {
    let memory = core
        .library()
        .stream_memory(core.profile(), item_id)
        .ok()??;
    let memory: serde_json::Value = serde_json::from_str(&memory).ok()?;
    let kept = &memory["torrent"];
    if kept["videoId"].as_str() != Some(video_id) {
        return None;
    }
    let (hash, file, len) = (
        kept["hash"].as_str()?,
        kept["file"].as_u64()?,
        kept["len"].as_u64()?,
    );
    let progress = core.library().progress(core.profile(), video_id).ok()?;
    // As the playback places it; its head with the duration unknown.
    let at = resume_point(progress)
        .zip(progress.map(|(_, dur)| dur.max(0) as u64))
        .and_then(|(pos, dur)| resume_offset(pos, dur, len))
        .unwrap_or(0);
    Some(KeptTorrent {
        hash: torrent_id(hash),
        file: file as usize,
        at,
        key: memory["key"].as_str().map(str::to_owned),
    })
}

/// Whether this device holds what Ready waits on at `kept`'s resume;
/// `None` when the torrent's details are not here. A running engine
/// answers for what it has loaded; else the data folder answers alone,
/// and no engine starts (no DHT or trackers at a launch).
#[cfg(feature = "torrent")]
pub(crate) async fn held_here(core: &Core, kept: &KeptTorrent) -> Option<bool> {
    let (file, at) = (kept.file, kept.at);
    let cached = match core.running_engine() {
        Some(engine) => engine.cached(&kept.hash, file, at).await?,
        None => {
            let (dir, hash) = (core.torrent_dir().to_owned(), kept.hash.clone());
            mq_rt::spawn_blocking(move || mq_engine::cached_on_disk(&dir, &hash, file, at))
                .await
                .ok()??
        }
    };
    Some(cached.ready)
}

/// The stream `key` names in `item_id`'s stream memory, built from what
/// the memory keeps (the torrent, its file and release), so it starts with
/// no addon: "Play from this device" when every source failed.
#[cfg(feature = "torrent")]
pub(crate) fn kept_stream(core: &Core, item_id: &str, key: &str) -> Option<ParsedStream> {
    let memory = core
        .library()
        .stream_memory(core.profile(), item_id)
        .ok()??;
    let memory: serde_json::Value = serde_json::from_str(&memory).ok()?;
    if memory["key"].as_str() != Some(key) {
        return None;
    }
    let kept = &memory["torrent"];
    let release = memory["release"].as_str().unwrap_or_default();
    let body = serde_json::json!({ "streams": [{
        "infoHash": kept["hash"].as_str()?,
        "fileIdx": kept["file"].as_u64()?,
        "name": release,
        "behaviorHints": { "filename": release },
    }]});
    let wire = mq_protocol::decode_streams(body.to_string().as_bytes()).ok()?;
    let addon = memory["addonId"].as_str().unwrap_or_default();
    let mut stream = mq_streams::normalize(wire.streams.first()?, addon, ON_DEVICE, 0, 0);
    stream.key = key.to_owned();
    // From this device's engine, an account connected or not.
    stream.cached = Some(false);
    Some(stream)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A stutter too short for a report between its stalls: a drop then opens
    /// the source again where it stopped, and what it played counts once.
    #[test]
    fn a_reopen_after_unreported_play_goes_on_from_the_last_stall() {
        let mut s = State::new(Vec::new(), None);
        s.reported_ms = Some(12_000);
        s.playhead = Instant::now()
            .checked_sub(Duration::from_secs(7))
            .map(|at| (12_000, at));
        assert!(!s.stalls_at(15_000), "nothing said it played on before");
        assert_eq!((s.advancing, s.played_ms), (true, 3_000));
        assert!(s.stalls_at(15_500));
        assert_eq!(s.played_ms, 3_500);
        begin_reopen(&mut s, 0, true, "network");
        assert_eq!(s.snapshot.resume_ms, Some(15_500));
    }

    /// plans/telemetry-v2-2026-12-13.md 3: a drop that a reopen played on
    /// leaves a session that says so, in listed words, with its source.
    #[test]
    fn a_reopen_that_played_on_is_in_the_session() {
        let mut s = State::new(Vec::new(), None);
        s.play = PlaySession::on();
        s.play.tried(0, "http", None);
        s.play.plays();
        s.play.stall(true);
        s.play.stall(false);
        s.play.note("drop", None, Some("network"), None);
        begin_reopen(&mut s, 0, true, "network");
        s.play.note("reopened", None, None, None);
        end_reopen(&mut s, false);
        begin_reopen(&mut s, 0, true, "network");
        end_reopen(&mut s, true);
        let (session, generation) = captured(&mut s);
        assert_ne!(generation, 0, "reports are on");
        assert_eq!(
            (session.reopens, session.recovered, session.stalls),
            (2, 1, 1)
        );
        assert_eq!(session.startup.as_deref(), Some("under2s"));
        let link = &session.chain[0];
        assert_eq!(link.class.as_deref(), Some("http"));
        assert_eq!(
            (link.outcome.as_deref(), link.reopens),
            (Some("recovered"), 2)
        );
        let events: Vec<&str> = session.timeline.iter().map(|e| e.e.as_str()).collect();
        assert_eq!(
            events,
            [
                "try",
                "firstPlay",
                "stall",
                "stallEnd",
                "drop",
                "reopen",
                "reopened",
                "unrecovered",
                "reopen",
                "recovered"
            ]
        );
        // What it says survives the wire's own check unchanged.
        let mut cleaned = session.clone();
        cleaned.clean();
        assert_eq!(
            serde_json::to_value(&cleaned).unwrap(),
            serde_json::to_value(&session).unwrap()
        );
    }

    /// A drop's report names the swarm at the drop and leaves the session's
    /// `upstream` as the play gathered it: not the engine's rate now, and
    /// none for a file whole on disk.
    #[cfg(feature = "torrent")]
    #[test]
    fn a_drops_swarm_leaves_the_sessions_upstream_alone() {
        let busy = mq_engine::TorrentStats {
            peers: 12,
            down_bytes_per_s: 800_000,
            ..Default::default()
        };
        let drop = |upstream: Option<&str>, stats| {
            let mut report = drop_report(Some("stall"), None, None, 60_000, None, "");
            report.session = Some(Box::new(mq_reports::Session {
                upstream: upstream.map(str::to_owned),
                ..Default::default()
            }));
            with_swarm(report, stats)
        };
        let unknown = drop(Some("unknown"), Some(&busy));
        assert_eq!(
            unknown.session.as_ref().unwrap().upstream.as_deref(),
            Some("unknown")
        );
        assert!(
            unknown
                .message
                .as_deref()
                .unwrap()
                .ends_with("swarm fast with some peers"),
            "{:?}",
            unknown.message
        );
        let whole = drop(None, Some(&busy));
        assert_eq!(whole.session.as_ref().unwrap().upstream, None);
        assert!(drop(None, None).message.unwrap().ends_with("swarm unknown"));
    }

    /// A drop's swarm in closed words with no digits
    /// (plans/firetv-midplay-failure-2026-12-12.md 4.4).
    #[test]
    fn a_drops_swarm_is_said_in_closed_words() {
        assert_eq!(swarm_words(None), "swarm unknown");
        assert_eq!(swarm_words(Some((0, 0, false))), "swarm idle with no peers");
        assert_eq!(
            swarm_words(Some((3, 200_000, false))),
            "swarm slow with few peers"
        );
        assert_eq!(
            swarm_words(Some((12, 800_000, false))),
            "swarm fast with some peers"
        );
        assert_eq!(
            swarm_words(Some((40, 12_499, false))),
            "swarm idle with many peers"
        );
        // Our own pause or space stop is no silent swarm.
        assert_eq!(swarm_words(Some((0, 0, true))), "swarm held");
        for words in [swarm_words(Some((7, 5_000_000, true))), swarm_words(None)] {
            assert!(!words.contains(|c: char| c.is_ascii_digit() || c == ':' || c == '='));
        }
    }

    /// Only the moment's failures of a source that played reopen it, and a
    /// debrid link takes any status (its link is asked for anew).
    #[test]
    fn only_a_passing_failure_reopens() {
        assert!(passing(Some("timeout"), None, false));
        assert!(passing(Some("network"), None, false));
        assert!(passing(Some("http"), None, false));
        assert!(passing(Some("http"), Some(503), false));
        assert!(passing(Some("http"), Some(403), false));
        assert!(!passing(Some("http"), Some(404), false));
        assert!(passing(Some("http"), Some(404), true));
        assert!(!passing(Some("decode"), None, true));
        assert!(!passing(None, None, false));
        let mut s = State::new(Vec::new(), None);
        assert!(!may_reopen(&s, 0), "never played");
        s.progressed = true;
        assert!(may_reopen(&s, 0));
        s.local_open = true;
        assert!(!may_reopen(&s, 0), "a download's own file");
    }

    /// The prepare lane reads a play's point only once it plays on past its
    /// start; a seek, a stall or a new start hide it until it plays on.
    #[test]
    fn the_play_point_shows_only_while_it_plays_on() {
        let mut s = State::new(Vec::new(), None);
        assert!(!plays_on(&s), "nothing plays");
        s.last = Some((30_000, 100_000));
        s.snapshot.phase = PlaybackPhase::Ready;
        assert!(!plays_on(&s), "still in its start");
        s.progressed = true;
        s.advancing = true;
        assert!(plays_on(&s));
        s.advancing = false;
        assert!(!plays_on(&s), "a seek");
        s.paused = true;
        assert!(plays_on(&s), "a pause keeps its point");
        s.paused = false;
        s.advancing = true;
        s.stall_on = Some(s.stall);
        assert!(!plays_on(&s), "a stall");
        s.stall_on = None;
        s.last = Some((30_000, 0));
        assert!(!plays_on(&s), "its duration unknown");
        s.last = Some((30_000, 100_000));
        s.snapshot.phase = PlaybackPhase::Resolving;
        assert!(!plays_on(&s), "another start");
    }

    /// A drop in the middle of a play is a `playback` report with a closed
    /// kind and bucketed numbers, never the player's own words, so two
    /// drops that differ in seconds are one group
    /// (plans/player-reports-picker.md R1 to R4).
    #[test]
    fn a_drop_report_holds_a_closed_kind_and_buckets() {
        let drop = |kind, played_ms, stalled| {
            drop_report(kind, None, None, played_ms, stalled, "")
                .message
                .expect("a drop says what happened")
        };
        let report = drop_report(Some("timeout"), None, None, 7 * 60_000, None, "");
        assert_eq!(report.kind, mq_reports::Kind::Playback);
        let context = report.context.expect("a context");
        assert_eq!(context.failure_kind.as_deref(), Some("timeout"));
        // A kind outside the closed set (a client's own words) becomes `other`.
        let report = drop_report(Some("Boom at The Matrix.mkv"), None, None, 0, None, "");
        assert_eq!(
            report.context.and_then(|c| c.failure_kind).as_deref(),
            Some("other")
        );
        assert_eq!(drop(None, 90_000, None), "dropped after 1 to 5 min played");
        // The same bucket for 8 s and 14 s of stall, another for 31 s.
        let short = drop(Some("stall"), 600_000, Some(Duration::from_secs(8)));
        assert_eq!(
            short,
            drop(Some("stall"), 600_000, Some(Duration::from_secs(14)))
        );
        assert_ne!(
            short,
            drop(Some("stall"), 600_000, Some(Duration::from_secs(31)))
        );
        assert!(short.ends_with("stalled 8 to 15 s"));
    }

    /// A play with nothing tried says why: the card's empty kind is the
    /// report's `failureKind`, so a budget that ran out and a title with no
    /// source group apart; a source the budget cut while it opened is named
    /// (nightly 2026-12-13, group ddd57ea32ceb183e).
    #[test]
    fn a_failure_with_nothing_tried_says_why() {
        let kind = |r: &mq_reports::Report| r.context.as_ref().and_then(|c| c.failure_kind.clone());
        let mut s = State::new(Vec::new(), None);
        let (none, _) = failed_report(&mut s, EmptyKind::NoResults);
        assert!(none.attempts.is_empty());
        assert_eq!(kind(&none).as_deref(), Some("noResults"));
        let torrent = stream(&format!(
            r#"{{"infoHash":"{}","fileIdx":0}}"#,
            "e".repeat(40)
        ));
        report_unopened(&mut s, &torrent, "timeout", None);
        let (cut, _) = failed_report(&mut s, EmptyKind::NotStarted);
        assert_eq!(kind(&cut).as_deref(), Some("notStarted"));
        assert_eq!(cut.attempts.len(), 1);
        assert_eq!(cut.attempts[0].source.as_deref(), Some("torrent"));
        assert_eq!(cut.attempts[0].failure.as_deref(), Some("timeout"));
        assert_ne!(none.merge_key(), cut.merge_key());
        assert!(s.report_attempts.is_empty(), "a report takes what it sends");
    }

    /// Of what a player writes only the Media3 error name and the cause's
    /// class name reach a report: a title or a link in the same text does not.
    #[test]
    fn a_report_keeps_only_the_players_closed_tokens() {
        let said = "ERROR_CODE_IO_NETWORK_CONNECTION_TIMEOUT cause=SocketTimeoutException \
                    reading https://host/The.Matrix.1999.1080p.mkv";
        let words = drop_report(Some("timeout"), None, None, 0, None, said)
            .message
            .expect("words");
        assert!(words.ends_with(
            "player ERROR_CODE_IO_NETWORK_CONNECTION_TIMEOUT cause SocketTimeoutException"
        ));
        assert!(!words.contains("Matrix") && !words.contains("http"));
        assert_eq!(player_code("no tokens here, The Matrix"), None);
        // A cause that is not a class name is not sent.
        assert_eq!(player_code("cause=PrivateScreening"), None);
    }

    /// A stall is a report from `STALL_REPORT` on, and never a pause's wall
    /// time.
    #[test]
    fn only_a_long_unpaused_stall_is_a_report() {
        assert!(!stall_is_reportable(
            STALL_REPORT - Duration::from_millis(1),
            false
        ));
        assert!(stall_is_reportable(STALL_REPORT, false));
        assert!(!stall_is_reportable(STALL_MOVE, true));
    }

    /// A stutter through `State::stall_begins` and `stall_ends` on a
    /// synthetic clock: `stalls` stalls of `stall` after each `play_ms` of
    /// playback, and a `pause` (after which stall, how much wall time). The
    /// stall that outlasts its wait, with the playback it began after.
    fn trips(
        play_ms: u64,
        stall: Duration,
        stalls: u32,
        pause: Option<(u32, Duration)>,
    ) -> Option<(u32, u64)> {
        let mut s = State::new(Vec::new(), None);
        let mut now = Instant::now();
        for n in 1..=stalls {
            now += Duration::from_millis(play_ms);
            s.played_ms += play_ms;
            if s.stall_begins(now) <= stall {
                return Some((n, s.played_ms));
            }
            now += stall;
            s.stall_ends(now);
            if let Some((after, wall)) = pause
                && after == n
            {
                now += wall;
            }
        }
        None
    }

    /// Plans/stream-ranking.md 10, tests 1, 2 and 5 on the production
    /// window: Tears of Steel (4.67 s stalls after each 5.7 s of play)
    /// trips at its 7th stall, 39.9 s of play, with or without a 5 minute
    /// pause after the 3rd; Sintel (5.78 s after 7.5 s) at its 6th, 45 s;
    /// the slow line (7 s after 4 s) at its 5th, 20 s. On a wall-clock
    /// window none of them trips, and the pause empties it.
    #[test]
    fn a_stutter_trips_on_playback_progress_not_wall_time() {
        let ms = Duration::from_millis;
        assert_eq!(trips(5_700, ms(4_670), 21, None), Some((7, 39_900)));
        let pause = Some((3, Duration::from_secs(300)));
        assert_eq!(trips(5_700, ms(4_670), 21, pause), Some((7, 39_900)));
        assert_eq!(trips(7_500, ms(5_780), 16, None), Some((6, 45_000)));
        assert_eq!(trips(4_000, ms(7_000), 8, None), Some((5, 20_000)));
    }

    /// One unbroken stall waits `STALL_MOVE`; a stall counts for at most
    /// that (a pause inside one is wall time); one long stall that ended is
    /// no stutter, two held stalls of `STALL_MOVE` are; a minute of clean
    /// playback lets them go.
    #[test]
    fn stalls_held_within_a_minute_of_playback_shorten_the_wait() {
        let mut s = State::new(Vec::new(), None);
        let now = Instant::now();
        assert_eq!(s.stall_begins(now), STALL_MOVE);
        assert!(!s.stall_ends(now + Duration::from_secs(600)), "one stall");
        assert_eq!(s.stutter, vec![(0, STALL_MOVE)]);
        s.played_ms += 1_000;
        assert_eq!(s.stall_begins(now), Duration::ZERO);
        assert!(s.stall_ends(now + Duration::from_secs(1)), "a stutter");
        assert!(s.stall_ends(now), "no stall on: still a stutter");
        assert_eq!(s.stutter.len(), 2);
        s.played_ms += 60_000;
        assert!(!s.stall_ends(now), "the first stall is a minute behind");
        assert_eq!(s.stutter, vec![(1_000, Duration::from_secs(1))]);
        s.played_ms += 1;
        assert!(!s.stall_ends(now) && s.stutter.is_empty());
    }

    /// A stutter's last stall reports the whole episode: the held stalls and
    /// its own wait, so one episode is one duration bucket (it used to say
    /// only the wait left, 8 to 15 s for a viewer who sat 30 s). A steady
    /// stall still reports `STALL_MOVE`.
    #[test]
    fn a_stutters_stall_reports_the_whole_episode() {
        let words = |d| drop_words(0, Some(d));
        let now = Instant::now();
        let mut s = State::new(Vec::new(), None);
        for i in 0..2 {
            s.played_ms = i * 1_000;
            assert_eq!(
                s.stall_begins(now),
                STALL_MOVE - Duration::from_secs(i * 10)
            );
            s.stall_ends(now + Duration::from_secs(10));
        }
        // The stall watched now waits the 10 s the held ones left.
        s.played_ms = 2_000;
        let wait = s.stall_begins(now);
        assert_eq!(wait, Duration::from_secs(10));
        assert!(
            words(wait.max(STALL_REPORT)).ends_with("8 to 15 s"),
            "the old report"
        );
        assert!(words(s.episode(wait)).ends_with("30 s or more"));
        // One steady stall: nothing held, the wait is the whole episode.
        let mut steady = State::new(Vec::new(), None);
        let wait = steady.stall_begins(now);
        assert_eq!(steady.episode(wait), STALL_MOVE);
        // Never under the least a stall reports.
        assert_eq!(steady.episode(Duration::ZERO), STALL_REPORT);
    }

    /// R7, once per stall (nightly 2026-12-19): a steady stall the button
    /// already reported is not reported again when it ends or the view
    /// closes at its frozen frame, and a source left during a stall takes
    /// that stall with it (a close after the next version failed reported
    /// the first one's stall, 30 s or more, beside the failure).
    #[test]
    fn a_stall_is_one_report() {
        let now = Instant::now();
        let long = STALL_MOVE;
        let mut s = State::new(Vec::new(), None);
        s.stall_begins(now);
        assert!(s.stall_report_due(long), "a stall nobody reported");
        // What `watch_stall` does with the button's report.
        s.stall_told = true;
        assert!(!s.stall_report_due(long), "reported at the button");
        s.stall_ends(now + long);
        // The next stall is a stall of its own.
        s.stall_begins(now + long);
        assert!(s.stall_report_due(long));
        // A paused stall is wall time, never a report.
        s.paused = true;
        assert!(!s.stall_report_due(long));
        s.paused = false;
        // The source is left mid-stall (a failover, a move, a reopen).
        release_all(&mut s);
        assert_eq!(s.stall_from, None, "the left source's stall");
    }

    /// A play record keeps the addon's poster for Continue Watching, never
    /// RPDB's cover the app sent back: that link carries the user's key
    /// (review 2026-10-23, P2), and the band is drawn again from the key in use.
    #[test]
    fn a_play_record_never_keeps_rpdbs_cover() {
        let core = Core::temporary("default").unwrap();
        for (id, poster, kept) in [
            (
                "tt0111161",
                "https://api.ratingposterdb.com/t1-paid/imdb/poster-default/tt0111161.jpg?fallback=true",
                None,
            ),
            (
                "tt0068646",
                "https://img.example/godfather.jpg",
                Some("https://img.example/godfather.jpg"),
            ),
        ] {
            let target = PlayTarget {
                kind: "movie".into(),
                item_id: id.into(),
                video_id: id.into(),
                name: Some(id.into()),
                poster: Some(poster.into()),
                ..PlayTarget::default()
            };
            save_progress(&core, &target, 60_000, 6_000_000, true, None).unwrap();
            let row = core
                .library()
                .continue_watching("default", 10)
                .unwrap()
                .into_iter()
                .find(|i| i.item_id == id)
                .expect("the play is in Continue Watching");
            assert_eq!(row.poster.as_deref(), kept, "{id}");
        }
    }

    /// A start probe that never read the head knows no container: the
    /// reference reads the file again, as ffmpeg and mkvmerge (the common
    /// muxer; subtitled-mkvmerge.mkv is subtitled.mkv remuxed by mkvmerge
    /// v104.0) write it. One that read another container does not.
    #[tokio::test]
    async fn the_reference_reads_again_when_the_start_probe_knew_no_container() {
        let blind = Probed {
            stream: Some(Arc::new(mq_media::StreamProbe::default())),
            ..Probed::default()
        };
        for file in ["subtitled.mkv", "subtitled-mkvmerge.mkv"] {
            let path = format!("{}/tests/fixtures/{file}", env!("CARGO_MANIFEST_DIR"));
            let reader = mq_media::FileRangeReader::new(path);
            let found = in_file_reference(Some(&reader), &blind).await;
            let found = found.map(|(s, reason, live)| (s.len(), reason, live));
            assert_eq!(
                found,
                Ok((447, mq_media::ReferenceReason::InFileText, true)),
                "{file}"
            );
        }
        let reader = mq_media::FileRangeReader::new(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/fixtures/subtitled.mkv"
        ));
        let mut mov = mq_media::StreamProbe::default();
        mov.container.value = Some(mq_media::Container::QuickTime);
        let other = Probed {
            stream: Some(Arc::new(mov)),
            ..Probed::default()
        };
        assert_eq!(
            in_file_reference(Some(&reader), &other).await,
            Err(mq_media::ReferenceReason::NotMatroska)
        );
    }

    /// Code review r2: a step is the play going on when it is what the
    /// rate the player said covers in the wall time: 20 s in 5 s at 4x,
    /// not 20 s in 5 s at 1x; with no rate said, 15 s as before.
    #[test]
    fn a_step_plays_on_at_the_rate_the_player_said() {
        let five = Duration::from_secs(5);
        assert!(steps_on(20_000, five, Some(4.0)));
        assert!(!steps_on(20_000, five, Some(1.0)));
        assert!(steps_on(5_400, five, Some(1.0)), "report jitter");
        assert!(steps_on(15_000, five, None));
        assert!(!steps_on(16_000, five, None));
        // A long pause before the report covers no more than 15 s.
        assert!(!steps_on(40_000, Duration::from_secs(600), Some(2.0)));
    }

    /// Code review r1: a stall holds the playhead where the picture stands,
    /// so a late change never takes a gap the frozen frame did not reach.
    #[tokio::test]
    async fn a_stall_holds_the_subtitle_playhead() {
        let http = mq_http::HttpClient::new(mq_http::ClientConfig::default()).unwrap();
        let server = mq_server::StreamServer::start(http).await.unwrap();
        let upstream = Upstream::Http {
            url: "http://127.0.0.1:9/v.mkv".into(),
            headers: Vec::new(),
            addon_url: None,
        };
        let mut s = State::new(Vec::new(), None);
        let run = s.run;
        assert!(adopt(&mut s, run, server.register(upstream, "v.mkv")));
        let slot = s.lease.as_ref().unwrap().subtitles();
        slot.report_playhead(10_500, true, None);
        hold_playhead(&s, 10_600);
        assert_eq!(slot.playhead(), Some((10_600, false)));
    }

    /// Code review r1: a late change waits for a gap in what the player
    /// draws: the viewer's exact pair, or a legacy offset with the new
    /// automatic ratio, else the automatic timing itself.
    #[test]
    fn a_late_change_is_checked_against_the_map_the_player_draws() {
        use mq_server::Timing;
        let mut s = State::new(Vec::new(), None);
        let mut t = SubtitleTrack::new("a".into(), "eng", None, "Subs", None);
        t.origin = "o".into();
        s.snapshot.subtitles = vec![t];
        let auto = Timing {
            ratio: 25.0 / 24.0,
            offset_ms: 300,
        };
        let pal = Some(auto);
        let kept = |offset_ms, exact| Kept {
            origin: "o".into(),
            ratio: 1.0,
            offset_ms,
            exact,
        };
        assert_eq!(drawn(&s, "a", pal), auto, "no pair of the viewer's");
        s.delay = vec![kept(-20_000, false)];
        let legacy = Timing {
            ratio: 25.0 / 24.0,
            offset_ms: -20_000,
        };
        assert_eq!(drawn(&s, "a", pal), legacy, "a legacy offset");
        s.delay = vec![kept(1_500, true)];
        let exact = Timing {
            ratio: 1.0,
            offset_ms: 1_500,
        };
        assert_eq!(drawn(&s, "a", pal), exact, "the viewer's exact pair");
        assert_eq!(drawn(&s, "b", None), drawn_as_is(None), "another track");
    }

    /// Decision 5: a late timing is applied only to a track still on the
    /// line it was on when decided, whose timing the viewer has not set
    /// since; one reported at once is never held.
    #[test]
    fn a_late_timing_is_dropped_when_its_line_changed_or_was_edited() {
        let mut s = State::new(Vec::new(), None);
        s.snapshot.auto_subtitle = Some("a".into());
        let stage = |s: &mut State, url: &str| {
            let stamp = stamp(s, url);
            s.staged.insert(url.into(), stamp);
        };
        assert!(unchanged(&mut s, "a"), "nothing staged");
        stage(&mut s, "a");
        assert!(unchanged(&mut s, "a"));
        stage(&mut s, "a");
        *s.edits.entry("a".into()).or_default() += 1;
        assert!(!unchanged(&mut s, "a"), "edited since");
        assert!(unchanged(&mut s, "a"), "a stamp counts once");
        stage(&mut s, "a");
        s.subtitle_picked = true;
        s.chosen[0] = Some("b".into());
        assert!(!unchanged(&mut s, "a"), "another track on its line");
        s.second_picked = true;
        s.chosen[1] = Some("a".into());
        stage(&mut s, "a");
        s.chosen = [Some("a".into()), None];
        assert!(
            !unchanged(&mut s, "a"),
            "moved from the second line to the first"
        );
        stage(&mut s, "b");
        *s.edits.entry("a".into()).or_default() += 1;
        s.chosen[1] = Some("c".into());
        assert!(unchanged(&mut s, "b"), "another track's edit or line");
    }

    /// Code review r1: a commit keeps a growing source on only for a track
    /// the player still shows on a line, in this run.
    #[test]
    fn a_track_shows_while_it_is_on_a_line_of_this_run() {
        let mut s = State::new(Vec::new(), None);
        let run = s.run;
        s.snapshot.auto_subtitle = Some("a".into());
        assert!(on_a_line(&s, run, "a"));
        assert!(!on_a_line(&s, run + 1, "a"), "another run");
        s.subtitle_picked = true;
        s.chosen[0] = Some("b".into());
        assert!(!on_a_line(&s, run, "a"), "the viewer left it");
        s.second_picked = true;
        s.chosen[1] = Some("a".into());
        assert!(on_a_line(&s, run, "a"), "on the second line");
    }

    /// The phase 1 gate of 2026-12-11 (`LIVE_PICTURES`): VobSub passed and
    /// applies; PGS and DVB failed and stay in shadow on the Cues. Their
    /// shows read from streamed blocks passed (`LIVE_STREAMED_PICTURES`).
    #[test]
    fn only_vobsub_pictures_apply() {
        use mq_media::SubtitleCodec::{DvbSub, Pgs, VobSub};
        assert!(LIVE_PICTURES.contains(&VobSub));
        assert!(!LIVE_PICTURES.contains(&Pgs) && !LIVE_PICTURES.contains(&DvbSub));
        assert_eq!(LIVE_STREAMED_PICTURES, [VobSub, Pgs, DvbSub]);
    }

    /// Streamed blocks stand in only for a Matroska file's subtitle tracks
    /// that its index leaves out, or for a picture track in shadow; every
    /// other outcome goes on to audio.
    #[test]
    fn streamed_blocks_stand_in_only_for_tracks_the_index_leaves_out() {
        use mq_media::ReferenceReason::*;
        let probed = |container: mq_media::Container, tracks: usize| {
            let mut probe = mq_media::StreamProbe::default();
            probe.container.value = Some(container);
            probe.subtitles = vec![mq_media::SubtitleTrack::default(); tracks];
            Probed {
                stream: Some(Arc::new(probe)),
                ..Probed::default()
            }
        };
        let mkv = probed(mq_media::Container::Matroska, 2);
        let pgs = InFilePicture {
            codec: mq_media::SubtitleCodec::Pgs,
            lines: 30,
        };
        let shadow: InFileReference = Ok((vec![1; 30], pgs.clone(), false));
        let eligible = [
            Err(NoIndex),
            Err(TextNotIndexed(1)),
            Err(PictureNotIndexed(2)),
            shadow.clone(),
        ];
        for why in &eligible {
            let tracks = streamed_tracks(&mkv, why).map(|t| t.len());
            assert_eq!(tracks, Some(2), "{why:?}");
        }
        let refused = [
            Ok((vec![1; 30], InFileText, true)),
            Ok((vec![1; 30], pgs, true)),
            Err(TooFewLines),
            Err(NoSubtitleTrack),
            Err(IndexUnread),
            Err(NotMatroska),
            Err(NoReader),
            Err(PicturesDisagree),
        ];
        for why in &refused {
            assert_eq!(streamed_tracks(&mkv, why), None, "{why:?}");
        }
        let bare = probed(mq_media::Container::Matroska, 0);
        assert_eq!(streamed_tracks(&bare, &Err(NoIndex)), None);
        let mp4 = probed(mq_media::Container::Mp4, 2);
        assert_eq!(streamed_tracks(&mp4, &Err(NoIndex)), None);
        assert_eq!(streamed_tracks(&Probed::default(), &shadow), None);
    }

    /// Core backlog C35: the playing file's probe marks it described when
    /// one of its audio tracks is (Matroska's FlagVisualImpaired here), and
    /// not otherwise.
    #[tokio::test]
    async fn a_described_audio_track_marks_the_file() {
        struct Mem(bytes::Bytes);
        impl mq_media::RangeReader for Mem {
            fn len(
                &self,
            ) -> futures_util::future::BoxFuture<'_, Result<u64, mq_media::ProbeError>>
            {
                Box::pin(async move { Ok(self.0.len() as u64) })
            }
            fn read_at(
                &self,
                offset: u64,
                len: u64,
            ) -> futures_util::future::BoxFuture<'_, Result<bytes::Bytes, mq_media::ProbeError>>
            {
                let start = (offset as usize).min(self.0.len());
                let end = start.saturating_add(len as usize).min(self.0.len());
                Box::pin(async move { Ok(self.0.slice(start..end)) })
            }
        }
        // EBML elements, each with an 8-byte size.
        fn el(id: u32, body: &[u8]) -> Vec<u8> {
            let mut v: Vec<u8> = id
                .to_be_bytes()
                .into_iter()
                .skip_while(|b| *b == 0)
                .collect();
            v.push(0x01);
            v.extend_from_slice(&(body.len() as u64).to_be_bytes()[1..]);
            v.extend_from_slice(body);
            v
        }
        let eu = |id: u32, x: u64| el(id, &x.to_be_bytes());
        let es = |id: u32, x: &str| el(id, x.as_bytes());
        let mkv = |described: bool| {
            let mut audio = vec![
                eu(0xD7, 1),
                eu(0x83, 2),
                es(0x86, "A_AAC"),
                es(0x22_B59C, "eng"),
            ];
            if described {
                audio.push(eu(0x55AC, 1));
            }
            let header = el(
                0x1A45_DFA3,
                &[eu(0x4286, 1), es(0x4282, "matroska")].concat(),
            );
            let info = el(0x1549_A966, &eu(0x2A_D7B1, 1_000_000));
            let tracks = el(0x1654_AE6B, &el(0xAE, &audio.concat()));
            let cluster = el(0x1F43_B675, &[eu(0xE7, 0), el(0xA3, &[0x55; 64])].concat());
            let segment = el(0x1853_8067, &[info, tracks, cluster].concat());
            bytes::Bytes::from([header, segment].concat())
        };
        assert!(probe_video(Some(&Mem(mkv(true)))).await.described);
        assert!(!probe_video(Some(&Mem(mkv(false)))).await.described);
    }

    /// The words for a move: the version left and why, or "another" when
    /// both versions read the same.
    /// A torrent pack's file names its container: an mkv in a release
    /// listed as mp4 is an mkv; without a file name, what an earlier play
    /// opened; then the release's; else nothing.
    #[test]
    fn the_playing_container_follows_the_opened_file() {
        let none = || None;
        assert_eq!(
            playing_container(Some("Pack/Movie.2010.1080p.mkv"), none, Some("mp4")).as_deref(),
            Some("mkv")
        );
        assert_eq!(
            playing_container(None, || Some("avi".into()), Some("mp4")).as_deref(),
            Some("avi")
        );
        assert_eq!(
            playing_container(Some("stream"), none, Some("mp4")).as_deref(),
            Some("mp4")
        );
        assert_eq!(playing_container(None, none, None), None);
    }

    #[test]
    fn moved_words_name_both_versions_and_why() {
        assert_eq!(
            moved_words("720p WEB", "1080p Blu-ray", "did not start here"),
            "Playing 720p WEB: the 1080p Blu-ray did not start here"
        );
        assert_eq!(
            moved_words("720p WEB", "1080p WEB", "did not play on this device"),
            "Playing 720p WEB: the 1080p WEB did not play on this device"
        );
        assert_eq!(
            moved_words("1080p WEB", "1080p WEB", "did not start here"),
            "Playing another 1080p WEB: the first one did not start here"
        );
    }

    pub(super) fn stream(json: &str) -> ParsedStream {
        let body = format!(r#"{{"streams":[{json}]}}"#);
        let wire = mq_protocol::decode_streams(body.as_bytes()).unwrap();
        mq_streams::normalize(&wire.streams[0], "a", "A", 0, 0)
    }

    #[test]
    fn debrid_requests_follow_the_stream() {
        let resolve = stream(
            r#"{"clientResolve":{"type":"debrid","service":"torbox","infoHash":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","fileIdx":3,"filename":"Show.S01E02.mkv","episode":2}}"#,
        );
        let (service, req) = debrid_request(&resolve, Some(1), Some(9)).unwrap();
        assert_eq!(service.as_deref(), Some("torbox"));
        assert_eq!(req.file_idx, Some(3));
        assert_eq!(req.filename_hint.as_deref(), Some("Show.S01E02.mkv"));
        // The addon's own episode wins; the season falls back to the target.
        assert_eq!((req.season, req.episode), (Some(1), Some(2)));

        let torrent = stream(
            r#"{"infoHash":"bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb","fileIdx":1,"behaviorHints":{"service":"realdebrid"}}"#,
        );
        let (service, req) = debrid_request(&torrent, Some(4), Some(5)).unwrap();
        assert_eq!(service.as_deref(), Some("realdebrid"));
        assert_eq!(req.info_hash, "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb");
        assert_eq!((req.season, req.episode), (Some(4), Some(5)));

        assert!(
            debrid_request(&stream(r#"{"url":"https://x.example/a.mkv"}"#), None, None).is_none()
        );
        let no_hash = stream(r#"{"clientResolve":{"type":"debrid","service":"torbox"}}"#);
        assert!(debrid_request(&no_hash, None, None).is_none());
    }

    #[tokio::test]
    async fn a_stale_resolve_never_replaces_a_newer_one() {
        let slot = Mutex::new(None);
        let task = || mq_rt::spawn(std::future::pending::<()>());
        let (older, newer, newest) = (task(), task(), task());
        let ends = [&older, &newer, &newest].map(|t| t.abort_handle());
        // Caller B installs run 2 before caller A, paused after spawning,
        // installs run 1.
        install(&slot, 2, newer);
        install(&slot, 1, older);
        mq_rt::sleep(Duration::from_millis(10)).await;
        assert_eq!(
            ends.each_ref().map(|t| t.is_finished()),
            [true, false, false]
        );
        // A newer run still replaces it.
        install(&slot, 3, newest);
        mq_rt::sleep(Duration::from_millis(10)).await;
        assert_eq!(
            ends.each_ref().map(|t| t.is_finished()),
            [true, true, false]
        );
    }

    /// Code review r2: a failover ends the old source's listening, and
    /// its late speech (any op at or below its last `gen`, `unavailable`
    /// too) never reaches the new source. A late timing's recheck sees
    /// another audio track (decision 11).
    #[test]
    fn a_failover_drops_the_old_sources_speech_and_listening() {
        use mq_server::speech::{Op, Unavailable};
        let mut s = State::new(Vec::new(), None);
        let reset = |generation, track: &str| Op::Reset {
            generation,
            track: track.into(),
        };
        assert!(admit_speech(&mut s, &reset(1, "a")));
        assert!(admit_speech(&mut s, &reset(3, "a")));
        s.listened.insert("u".into());
        s.snapshot.listen = true;
        let staged = stamp(&s, "u");
        release_all(&mut s);
        assert!(!s.snapshot.listen && s.listened.is_empty());
        let late = Op::Unavailable {
            generation: 3,
            track: "a".into(),
            why: Unavailable::NoTap,
        };
        assert!(!admit_speech(&mut s, &late), "the old source's unavailable");
        assert!(!admit_speech(&mut s, &reset(2, "a")));
        assert_eq!(stamp(&s, "u"), staged);
        assert!(admit_speech(&mut s, &reset(4, "b")));
        assert_ne!(stamp(&s, "u"), staged, "another audio track");
    }

    #[tokio::test]
    async fn a_late_lease_is_never_adopted() {
        let http = mq_http::HttpClient::new(mq_http::ClientConfig::default()).unwrap();
        let server = mq_server::StreamServer::start(http).await.unwrap();
        let lease = || {
            let upstream = Upstream::Http {
                url: "http://127.0.0.1:9/v.mkv".into(),
                headers: Vec::new(),
                addon_url: None,
            };
            server.register(upstream, "v.mkv")
        };
        let mut s = State::new(Vec::new(), None);
        // A failover moved the view on while run 1 was opening.
        s.run = 2;
        assert!(!adopt(&mut s, 1, lease()), "a run that moved on");
        assert_eq!(server.playbacks(), 0);
        assert!(adopt(&mut s, 2, lease()));
        assert_eq!(server.playbacks(), 1);
        // The view closed while run 2's task still ran.
        s.closed = true;
        release_all(&mut s);
        assert!(!adopt(&mut s, 2, lease()), "a closed view");
        assert_eq!(server.playbacks(), 0);
        assert_eq!(s.snapshot.url, None);
    }

    /// A resolve that runs on after its view closed (one the abort did not
    /// reach in time) takes no other candidate.
    #[tokio::test]
    async fn a_closed_view_opens_no_source() {
        let core = Core::temporary("default").unwrap();
        let mut s = State::new(vec![stream(r#"{"url":"http://127.0.0.1:9/v.mkv"}"#)], None);
        s.closed = true;
        let snapshot = SharedObservable::new(s.snapshot.clone());
        let state = Arc::new(Mutex::new(s));
        let target = Arc::new(PlayTarget::default());
        resolve_next(core, target, Arc::from([]), state.clone(), snapshot, 0).await;
        let s = lock(&state);
        assert_eq!(s.next, 0, "no candidate taken");
        assert_eq!(s.snapshot.phase, PlaybackPhase::Resolving);
    }

    /// Code review r1 P1: the stall rule reads received payload, so a
    /// swarm whose 16 MiB pieces verify late (the first at 20 s) while
    /// blocks arrive every second is never cut.
    #[tokio::test(start_paused = true)]
    async fn received_payload_not_verified_pieces_keeps_a_swarm_alive() {
        // `at` gives received bytes: 128 KiB a second from the unchoke.
        let (started, _) = watch(Some(Duration::from_secs(25)), |t| (t * 128 * KIB, 3), true).await;
        assert!(matches!(started, Started::Ready(())));
    }

    /// Code review r1 P2-5, P3: a metadata timeout is remembered once the
    /// chain proves the connection works, and an outage marks nothing.
    #[test]
    fn dead_swarms_wait_for_proof_the_connection_works() {
        let mut dead = Dead::default();
        assert!(dead.failed("AAAA", false).is_empty(), "no proof yet");
        assert!(dead.failed("bbbb", false).is_empty());
        assert_eq!(dead.reached(), ["aaaa", "bbbb"], "a source opened");
        assert_eq!(dead.failed("cccc", false), ["cccc"], "proof already in");
        let mut outage = Dead::default();
        assert!(outage.failed("dddd", false).is_empty());
        assert!(
            outage.pending.len() == 1 && !outage.reached,
            "dropped with the view"
        );
        let mut own = Dead::default();
        assert_eq!(
            own.failed("eeee", true),
            ["eeee"],
            "its own unchoke proves it"
        );
    }

    /// A torrent file's rate before the player's duration: its resolution
    /// and quality, or its size over 3 h (a film) or 1 h (an episode),
    /// whichever is larger (plans/streaming-window.md 2.2).
    #[test]
    fn a_torrent_rate_is_guessed_from_its_release_and_size() {
        let named = |title: &str| {
            stream(&format!(
                r#"{{"name":"x","title":"{title}","infoHash":"{}"}}"#,
                "a".repeat(40)
            ))
        };
        let gib = 1u64 << 30;
        let web = named("Film.2020.1080p.WEB-DL.x264-G");
        assert_eq!(guessed_rate(&web, gib, false), 1_250_000);
        let remux = named("Film.2020.2160p.UHD.BluRay.REMUX.HEVC-G");
        assert_eq!(guessed_rate(&remux, gib, false), 7_500_000);
        // 40 GiB over 3 h is 32 Mbit/s, over a 1080p's 10.
        assert_eq!(guessed_rate(&web, 40 * gib, false), 40 * gib / 10_800);
        // An episode: its size over 1 h.
        assert_eq!(guessed_rate(&web, 8 * gib, true), 8 * gib / 3600);
        assert_eq!(guessed_rate(&named("Film.2020.720p"), gib, false), 625_000);
    }

    /// The window's rate (review P2-2): the file over a known duration (the
    /// last session's, else the meta runtime), as the ranking sizes the row;
    /// the guess only when none is known; never under the size over 3 h.
    #[test]
    fn a_window_rate_comes_from_the_duration_before_the_guess() {
        let web = stream(&format!(
            r#"{{"name":"x","title":"Film.2020.1080p.WEB-DL.x264-G","infoHash":"{}"}}"#,
            "a".repeat(40)
        ));
        let len = 2_500_000_000;
        assert_eq!(window_rate(&web, len, false, Some(7200)), len / 7200);
        assert_eq!(window_rate(&web, len, false, None), 1_250_000);
        assert_eq!(window_rate(&web, len, false, Some(0)), 1_250_000);
        assert_eq!(window_rate(&web, len, false, Some(100_000)), len / 10_800);
    }

    /// Code review r1 P2-1: one capacity sample per torrent and network.
    #[test]
    fn a_torrent_is_sampled_once_per_network() {
        use crate::speed::Network;
        let hash = "f".repeat(40);
        assert!(first_sample(&hash, Network::Wifi));
        assert!(!first_sample(&hash.to_uppercase(), Network::Wifi));
        assert!(first_sample(&hash, Network::Cellular));
    }

    /// Code review r1 P2-2: a torrent our check found uncached plays
    /// through the engine, never the service first.
    #[test]
    fn an_uncached_swarm_row_goes_to_the_engine() {
        let mut torrent = stream(&format!(r#"{{"infoHash":"{}"}}"#, "a".repeat(40)));
        assert!(by_engine(&torrent, false, true), "no account");
        assert!(
            !by_engine(&torrent, true, true),
            "unknown: the service first"
        );
        torrent.cached = Some(false);
        assert!(by_engine(&torrent, true, true));
        assert!(!by_engine(&torrent, true, false), "no engine: the service");
        torrent.cached = Some(true);
        assert!(!by_engine(&torrent, true, true));
    }

    /// Code review 2026-10-20 r3 P3-11: a "Try again" run has one budget
    /// for all its sources (3 minutes): every wait is cut to what is left,
    /// and once it is spent the card comes back, however many sources are
    /// left.
    #[tokio::test]
    async fn a_retry_gives_up_after_its_budget() {
        let core = Core::temporary("default").unwrap();
        // Loopback links from no install are refused at once.
        let dead = |i: usize| stream(&format!(r#"{{"url":"http://127.0.0.1:9/v{i}.mkv"}}"#));
        let view = PlaybackView::open(&core, (0..5).map(dead).collect(), PlayTarget::default());
        let failed = || async {
            for _ in 0..3000 {
                if view.snapshot().phase == PlaybackPhase::Failed {
                    return;
                }
                mq_rt::sleep(Duration::from_millis(10)).await;
            }
            panic!("never failed: {:?}", view.snapshot());
        };
        failed().await;
        assert_eq!(view.snapshot().attempts.len(), 5);
        view.retry();
        {
            let s = lock(&view.state);
            let left = budget_left(&s).unwrap();
            assert!(left > RETRY_BUDGET - Duration::from_secs(5), "{left:?}");
        }
        let soon = mq_rt::Instant::now() + Duration::from_secs(2);
        lock(&view.state).retry_until = Some(soon);
        assert!(within_budget(&view.state, PROBE_TIMEOUT) <= Duration::from_secs(2));
        // The budget is spent before the resolve reaches a source.
        lock(&view.state).retry_until = Some(mq_rt::Instant::now());
        failed().await;
        let s = view.snapshot();
        let errors: Vec<&str> = s.attempts.iter().map(|a| a.error.as_str()).collect();
        assert_eq!(errors, [RETRY_GAVE_UP]);
    }

    /// Pixel walk 2026-11-09 L27: Sintel opened at a saved 0:13, played to
    /// 1:05 and failed; Try again went back to 0:13. It starts where the
    /// play reached; with nothing played it keeps the saved point, and a
    /// file off the title's runtime (another title) moves nothing.
    #[tokio::test]
    async fn try_again_starts_where_the_play_reached() {
        let core = Core::temporary("default").unwrap();
        let dead = stream(r#"{"url":"http://127.0.0.1:9/v.mkv"}"#);
        let view = PlaybackView::open(&core, vec![dead], PlayTarget::default());
        lock(&view.state).snapshot.resume_ms = Some(13_000);
        let failed = || async {
            for _ in 0..3000 {
                if view.snapshot().phase == PlaybackPhase::Failed {
                    return;
                }
                mq_rt::sleep(Duration::from_millis(10)).await;
            }
            panic!("never failed: {:?}", view.snapshot());
        };
        failed().await;
        view.retry();
        assert_eq!(view.snapshot().resume_ms, Some(13_000), "nothing played");
        failed().await;
        view.report_progress(65_000, 888_000, false);
        view.retry();
        assert_eq!(view.snapshot().resume_ms, Some(65_000));
        failed().await;
        lock(&view.state).runtime_s = Some(60);
        view.report_progress(70_000, 888_000, false);
        view.retry();
        assert_eq!(
            view.snapshot().resume_ms,
            Some(65_000),
            "another title's file"
        );
    }

    /// "Try again" restarts the same versions from the first, patiently
    /// (no early cut), and only once the playback failed.
    #[tokio::test]
    async fn try_again_restarts_the_same_versions_patiently() {
        let core = Core::temporary("default").unwrap();
        // A loopback link from no install is refused at once.
        let dead = stream(r#"{"url":"http://127.0.0.1:9/v.mkv"}"#);
        let view = PlaybackView::open(&core, vec![dead], PlayTarget::default());
        view.retry();
        assert!(!lock(&view.state).patient, "not failed yet: ignored");
        let failed = || async {
            for _ in 0..3000 {
                if view.snapshot().phase == PlaybackPhase::Failed {
                    return;
                }
                mq_rt::sleep(Duration::from_millis(10)).await;
            }
            panic!("never failed: {:?}", view.snapshot());
        };
        failed().await;
        assert_eq!(view.snapshot().attempts.len(), 1);
        view.retry();
        {
            let s = lock(&view.state);
            assert!(s.patient);
            assert_eq!(s.snapshot.phase, PlaybackPhase::Resolving);
            assert!(s.snapshot.attempts.is_empty());
        }
        failed().await;
        assert_eq!(
            view.snapshot().attempts.len(),
            1,
            "the same version tried again"
        );
    }

    /// The true floor (plans/no-space-warnings.md): a write that met a full
    /// disk, as the engine or the torrent wraps it, reads as a start that
    /// failed; other errors, and anyone else's words about storage, stay as
    /// they are.
    #[cfg(feature = "torrent")]
    #[test]
    fn a_full_disk_reads_as_a_start_that_failed() {
        use mq_engine::EngineError;
        let enospc = || std::io::Error::from_raw_os_error(28);
        assert!(disk_full(&EngineError::Io(enospc())));
        // librqbit's fatal write error keeps the cause in its text only
        // ("fatal error: {e:?}"); anyhow's Debug of a bare io error prints
        // its Display, which this builds.
        let fatal = std::io::Error::other(format!("fatal error: {}", enospc()));
        assert!(disk_full(&EngineError::Torrent(fatal.into())));
        assert!(disk_full(&EngineError::Torrent(enospc().into())));
        assert!(!disk_full(&EngineError::Io(std::io::Error::other(
            "no peer sent"
        ))));
        assert!(!disk_full(&EngineError::NoFile));
        // A service's words about its storage are not said either (the
        // owner's rule, review of 2026-10-27), nor an older core's line;
        // other words stay.
        let link = stream(r#"{"url":"https://cdn.example/v.mkv"}"#);
        for text in [
            "Your storage is full, the torrent was not added",
            "This device needs a little free space to play this",
        ] {
            assert_eq!(attempt(&link, text).error, NOT_STARTED, "{text}");
        }
        let other = "No peer sent the torrent's details in time";
        assert_eq!(attempt(&link, other).error, other);
        // It reads notStarted, beside swarms that did not start too; with a
        // source that could not be reached, unreachable (review 2026-10-23
        // P3-2).
        let fail = |s: &mut State, error: &str, why: Option<&'static str>| {
            s.snapshot.attempts.push(attempt(&link, error));
            s.version_failed = why;
            note_failure(s);
        };
        let mut s = State::new(Vec::new(), None);
        fail(&mut s, NOT_STARTED, Some(NOT_STARTED));
        assert_eq!(s.failed_as, Some(EmptyKind::NotStarted));
        fail(&mut s, "the swarm sent almost nothing", Some(NOT_STARTED));
        assert_eq!(s.failed_as, Some(EmptyKind::NotStarted));
        fail(&mut s, "The source could not be reached", None);
        assert_eq!(s.failed_as, Some(EmptyKind::Unreachable));
    }

    /// The owner's rule: a system's own words (the engine, the library, the
    /// stream server) never reach an attempt line; the log keeps them, and a
    /// full disk keeps its own way to "did not start here".
    #[test]
    fn no_attempt_line_carries_a_systems_words() {
        let link = stream(r#"{"url":"https://cdn.example/v.mkv"}"#);
        for raw in [
            "connection reset by peer (os error 54)",
            "database is locked",
            "local stream server did not start: Address already in use (os error 48)",
        ] {
            assert_eq!(attempt(&link, &unsaid(raw)).error, NOT_STARTED, "{raw}");
        }
        let full = "No space left on device (os error 28)";
        assert!(
            names_full_disk(&unsaid(full)),
            "a full disk is still told apart"
        );
        assert_eq!(attempt(&link, &unsaid(full)).error, NOT_STARTED);
    }

    /// Review r3 P1: every way a full disk reaches an attempt line (the
    /// torrent's add or claim stringified, an io error that only says it in
    /// its text, the stream server, the engine's own words) reads as a
    /// start that failed; no line carries the system's words.
    #[cfg(feature = "torrent")]
    #[test]
    fn no_attempt_line_carries_the_full_disks_words() {
        use mq_engine::EngineError;
        let enospc = || std::io::Error::from_raw_os_error(28);
        let link = stream(r#"{"url":"https://cdn.example/v.mkv"}"#);
        let raw = [
            // add_magnet and claim: `.map_err(|e| e.to_string())`.
            EngineError::Torrent(
                std::io::Error::other(format!("fatal error: {}", enospc())).into(),
            )
            .to_string(),
            EngineError::Io(enospc()).to_string(),
            // An io error whose kind is lost, its text kept.
            EngineError::Io(std::io::Error::other(format!("writing: {}", enospc()))).to_string(),
            format!("local stream server did not start: {}", enospc()),
            format!("{:?}", std::io::ErrorKind::StorageFull),
            "No space left on device".to_owned(),
        ];
        for text in raw {
            let line = attempt(&link, &text).error;
            assert_eq!(line, NOT_STARTED, "{text}");
            let lower = line.to_ascii_lowercase();
            for banned in [
                "os error 28",
                "no space left",
                "storage",
                "disk",
                "free space",
            ] {
                assert!(!lower.contains(banned), "{text}: {line}");
            }
        }
        // The Io arm by its text too.
        assert!(disk_full(&EngineError::Io(std::io::Error::other(format!(
            "writing: {}",
            enospc()
        )))));
    }

    /// The engine's verified bytes and connected peers, one per second
    /// (`at(t)` gives second `t`'s).
    fn fake(
        at: impl Fn(u64) -> (u64, usize),
    ) -> impl FnMut() -> std::future::Ready<Option<Progress>> {
        let mut t = 0;
        move || {
            let (bytes, peers) = at(t);
            t += 1;
            std::future::ready(Some(Progress {
                received: bytes,
                unchoked: peers > 0,
                peer: peers > 0,
                need: 0,
            }))
        }
    }

    const KIB: u64 = 1 << 10;
    const DEADLINE: Duration = Duration::from_secs(60);

    /// Attempt `tries` of a start begun `start_s` seconds ago, added now,
    /// watched with the swarm `at` and Ready after `ready_after`: how it
    /// ended, and when.
    async fn attempt_at(
        start_s: u64,
        tries: u32,
        more: bool,
        ready_after: Option<Duration>,
        at: impl Fn(u64) -> (u64, usize),
    ) -> (Started<()>, Duration) {
        let added = mq_rt::Instant::now();
        let start = added - Duration::from_secs(start_s);
        let policy = attempting(start, tries, added, more);
        let ready = async move {
            match ready_after {
                Some(d) => mq_rt::sleep(d).await,
                None => std::future::pending::<()>().await,
            }
        };
        let started = watch_policy(ready, fake(at), policy, move || more).await;
        (started, added.elapsed())
    }

    const fn secs(s: u64) -> Option<Duration> {
        Some(Duration::from_secs(s))
    }

    /// Plans/play-every-version.md 2e, paused clock: a first attempt with
    /// no unchoke still waits at 19 s and ends at 20 s; a later one still
    /// waits at 11 s and ends at 12 s.
    #[tokio::test(start_paused = true)]
    async fn a_dead_swarm_ends_at_20s_first_then_12s() {
        let dead = |_| (0, 0);
        let (started, _) = attempt_at(0, 1, true, secs(19), dead).await;
        assert!(matches!(started, Started::Ready(())), "19 s: still waiting");
        let (started, took) = attempt_at(0, 1, true, secs(21), dead).await;
        assert!(matches!(started, Started::Late { unchoked: false }));
        assert_eq!(took.as_secs(), 20);
        let (started, _) = attempt_at(20, 2, true, secs(11), dead).await;
        assert!(matches!(started, Started::Ready(())), "11 s: still waiting");
        let (started, took) = attempt_at(20, 2, true, secs(13), dead).await;
        assert!(matches!(started, Started::Late { unchoked: false }));
        assert_eq!(took.as_secs(), 12);
    }

    /// A swarm that unchoked but sends too slowly to bring what the start
    /// waits on before the budget's end is cut at 30 s when another version
    /// can play; the last attempt waits on, and one that picks up is kept.
    #[tokio::test(start_paused = true)]
    async fn a_trickling_swarm_is_cut_at_30s_when_another_can_play() {
        const MIB: u64 = 1 << 20;
        async fn run(
            more: bool,
            ready_s: u64,
            at: impl Fn(u64) -> (u64, u64),
        ) -> (Started<()>, u64) {
            let added = tokio::time::Instant::now();
            let policy = attempting(added, 1, added, more);
            let mut t = 0;
            let progress = move || {
                let (received, need) = at(t);
                t += 1;
                std::future::ready(Some(Progress {
                    received,
                    unchoked: true,
                    peer: true,
                    need,
                }))
            };
            let ready = tokio::time::sleep(Duration::from_secs(ready_s));
            let started = watch_policy(ready, progress, policy, move || more).await;
            (started, added.elapsed().as_secs())
        }
        // 20 KiB/s toward 16 MiB: 60 s left at 30 s brings 1.2 MiB.
        let trickle = |t| (t * 20 * KIB, 16 * MIB - t * 20 * KIB);
        let (started, took) = run(true, 999, trickle).await;
        assert!(matches!(started, Started::Late { unchoked: true }));
        assert_eq!(took, 30);
        // The last attempt waits on to the budget's end.
        let (started, took) = run(false, 999, trickle).await;
        assert!(matches!(started, Started::Late { unchoked: true }));
        assert_eq!(took, 90);
        // Nothing known to wait on: never cut on pace.
        let (_, took) = run(true, 999, |t| (t * 20 * KIB, 0)).await;
        assert_eq!(took, 90);
        // Picks up to 1 MiB/s at 25 s toward 24 MiB: its last 5 s carry it.
        let ramp = |t: u64| {
            let r = t.min(25) * 20 * KIB + t.saturating_sub(25) * MIB;
            (r, (24 * MIB).saturating_sub(r))
        };
        let (started, took) = run(true, 50, ramp).await;
        assert!(matches!(started, Started::Ready(())), "kept");
        assert_eq!(took, 50);
        // Flat: the stall rule answers first.
        let (started, took) = run(true, 999, |_| (0, 16 * MIB)).await;
        assert!(matches!(started, Started::Stalled { nothing: true }));
        assert_eq!(took, 30);
    }

    /// 2e: a swarm that unchoked runs to 30 s, then on only while what it
    /// received rose in the last 5 s. A healthy but slow first swarm, Ready
    /// at 25 s, plays.
    #[tokio::test(start_paused = true)]
    async fn a_live_swarm_runs_to_30s_then_while_its_window_grows() {
        let slow = |t| (t * 100 * KIB, 3);
        let (started, _) = attempt_at(0, 1, true, secs(25), slow).await;
        assert!(matches!(started, Started::Ready(())));
        // Growing all along: on past 30 s, Ready at 45 s.
        let (started, _) = attempt_at(0, 2, true, secs(45), slow).await;
        assert!(matches!(started, Started::Ready(())));
        // Flat from 20 s: cut at 30 s.
        let (started, took) = attempt_at(0, 2, true, None, |t| (t.min(20) * KIB, 3)).await;
        assert!(matches!(started, Started::Stalled { nothing: false }));
        assert_eq!(took.as_secs(), 30);
        // Flat from 28 s: it grew within 5 s at 30 s, not at 33 s.
        let (started, took) = attempt_at(0, 2, true, None, |t| (t.min(28) * KIB, 3)).await;
        assert!(matches!(started, Started::Stalled { nothing: false }));
        assert_eq!(took.as_secs(), 33);
        // Unchoked, nothing ever sent.
        let (started, took) = attempt_at(0, 2, true, None, |_| (0, 3)).await;
        assert!(matches!(started, Started::Stalled { nothing: true }));
        assert_eq!(took.as_secs(), 30);
    }

    /// 2e: the last attempt that fits (under 30 s of the budget left, or
    /// nothing after it) runs to the budget's end, and nothing runs past it.
    #[tokio::test(start_paused = true)]
    async fn the_last_attempt_runs_to_the_budgets_end() {
        let (started, took) = attempt_at(68, 6, true, None, |_| (0, 0)).await;
        assert!(matches!(started, Started::Late { unchoked: false }));
        assert_eq!(took.as_secs(), 22);
        let (started, took) = attempt_at(0, 1, false, None, |_| (0, 0)).await;
        assert!(matches!(started, Started::Late { unchoked: false }));
        assert_eq!(took.as_secs(), 90);
        let (started, took) = attempt_at(50, 3, true, None, |t| (t * KIB, 3)).await;
        assert!(matches!(started, Started::Late { unchoked: true }));
        assert_eq!(took.as_secs(), 40, "growing, cut at the budget's end");
    }

    /// Play pressed while the Versions list was still loading (South Park,
    /// 2026-11-07): the first attempt began as the last, with nothing else
    /// listed. Once a next version is listed (here at 10 s) it is cut like
    /// any other, so the start can still move on within its budget: a swarm
    /// that unchoked and sent nothing ends at 30 s and a silent one at 20 s,
    /// not at the budget's end. With nothing listed it stays the last.
    #[tokio::test(start_paused = true)]
    async fn a_version_listed_after_play_cuts_the_first_attempt() {
        let run = |at: fn(u64) -> (u64, usize), listed_at: u64| async move {
            let added = mq_rt::Instant::now();
            let policy = attempting(added, 1, added, false);
            let listed = move || added.elapsed() >= Duration::from_secs(listed_at);
            let never = std::future::pending::<()>();
            let started = watch_policy(never, fake(at), policy, listed).await;
            (started, added.elapsed().as_secs())
        };
        let (started, took) = run(|_| (0, 3), 10).await;
        assert!(matches!(started, Started::Stalled { nothing: true }));
        assert_eq!(took, 30);
        let (started, took) = run(|_| (0, 0), 10).await;
        assert!(matches!(started, Started::Late { unchoked: false }));
        assert_eq!(took, 20);
        let (started, took) = run(|_| (0, 3), 1000).await;
        assert!(matches!(started, Started::Late { unchoked: true }));
        assert_eq!(took, 90, "nothing listed: the last attempt");
    }

    /// The same for the torrent's details: the wait of a start begun as the
    /// last shrinks to its dead window once a next version is listed.
    #[tokio::test(start_paused = true)]
    async fn the_details_wait_shrinks_once_a_version_is_listed() {
        let added = mq_rt::Instant::now();
        let policy = attempting(added, 1, added, false);
        let window = || policy.window_now(|| added.elapsed() >= Duration::from_secs(10));
        let ended = within_live(std::future::pending::<()>(), added, window).await;
        assert_eq!(ended, Err(DEAD_FIRST));
        assert_eq!(added.elapsed().as_secs(), 20);
        let ended = within_live(std::future::pending::<()>(), added, || {
            policy.window_now(|| false)
        })
        .await;
        assert_eq!(
            ended,
            Err(START_BUDGET),
            "nothing listed: to the budget's end"
        );
    }

    /// 2e: the loading screen offers "Choose another version" 20 s into a
    /// start, and not before.
    #[tokio::test(start_paused = true)]
    async fn choose_another_shows_20s_into_a_loading_screen() {
        let mut s = State::new(Vec::new(), None);
        begin_start(&mut s, StartStage::Details);
        assert!(!s.snapshot.choose_another);
        tokio::time::advance(Duration::from_secs(19)).await;
        show_start(&mut s, Sample::default());
        assert!(!s.snapshot.choose_another, "19 s");
        tokio::time::advance(Duration::from_secs(1)).await;
        show_start(&mut s, Sample::default());
        assert!(s.snapshot.choose_another, "20 s");
        // The next source of the same start keeps it.
        begin_start(&mut s, StartStage::Connecting);
        assert!(s.snapshot.choose_another);
    }

    /// 2e: a source that played past its start ends the start: a later
    /// move (a decode failure, a stall) begins a budget of its own.
    #[tokio::test]
    async fn playing_past_the_start_ends_its_budget() {
        let core = Core::temporary("default").unwrap();
        let view = PlaybackView::open(&core, Vec::new(), PlayTarget::default());
        {
            let mut s = lock(&view.state);
            s.start_at = Some(mq_rt::Instant::now());
            s.tries = 3;
            s.snapshot.start_budget_ends_at = Some(1);
            s.snapshot.phase = PlaybackPhase::Ready;
        }
        for at in (0..=30_000).step_by(10_000) {
            view.report_progress(at, 600_000, false);
        }
        let s = lock(&view.state);
        assert!(s.start_at.is_none() && s.snapshot.start_budget_ends_at.is_none());
        // The next move's first attempt is a first one: 20 s, not 12 s
        // (review 2026-10-23 P2-1).
        assert_eq!(s.tries, 0);
        let now = mq_rt::Instant::now();
        assert_eq!(attempting(now, s.tries + 1, now, true).dead, DEAD_FIRST);
    }

    /// 2e: the last attempt the trackers counted empty before Play ends at
    /// its 20 s dead window with no peer and no unchoke; a peer that
    /// connects keeps it to the budget's end, as does no count at all.
    #[tokio::test(start_paused = true)]
    async fn a_last_attempt_counted_empty_ends_at_20s_unless_a_peer_comes() {
        let run = |none_counted: bool, peer: bool| async move {
            let added = mq_rt::Instant::now();
            let policy = Attempting {
                none_counted,
                ..attempting(added, 1, added, false)
            };
            assert_eq!(
                policy.window_now(|| false),
                if none_counted {
                    DEAD_FIRST
                } else {
                    START_BUDGET
                }
            );
            let progress = move || {
                std::future::ready(Some(Progress {
                    received: 0,
                    unchoked: false,
                    peer,
                    need: 0,
                }))
            };
            let never = std::future::pending::<()>();
            let started = watch_policy(never, progress, policy, || false).await;
            (
                matches!(started, Started::Late { unchoked: false }),
                added.elapsed().as_secs(),
            )
        };
        assert_eq!(run(true, false).await, (true, 20));
        assert_eq!(run(true, true).await, (true, 90), "a peer came");
        assert_eq!(run(false, false).await, (true, 90), "no count: as before");
    }

    /// 2e: every swarm dead, the attempts begin at 0, 20, 32, 44, 56 and 68
    /// s, six tries, and the last ends at 90 s.
    #[tokio::test(start_paused = true)]
    async fn every_swarm_dead_gives_six_tries_in_90s() {
        let start = mq_rt::Instant::now();
        let mut begun = Vec::new();
        for tries in 1.. {
            let added = mq_rt::Instant::now();
            if added >= start + START_BUDGET {
                break;
            }
            begun.push((added - start).as_secs());
            let policy = attempting(start, tries, added, true);
            let never = std::future::pending::<()>();
            watch_policy(never, fake(|_| (0, 0)), policy, || true).await;
        }
        assert_eq!(begun, [0, 20, 32, 44, 56, 68]);
        assert_eq!((mq_rt::Instant::now() - start).as_secs(), 90);
    }

    async fn watch(
        ready_after: Option<Duration>,
        at: impl Fn(u64) -> (u64, usize),
        others: bool,
    ) -> (Started<()>, Duration) {
        let rule = Rule {
            windows: others,
            elsewhere: others,
            deadline: DEADLINE,
            cap: 3 * DEADLINE,
        };
        watch_rule(ready_after, at, rule).await
    }

    async fn watch_rule(
        ready_after: Option<Duration>,
        at: impl Fn(u64) -> (u64, usize),
        rule: Rule,
    ) -> (Started<()>, Duration) {
        let begun = mq_rt::Instant::now();
        let ready = async move {
            match ready_after {
                Some(d) => mq_rt::sleep(d).await,
                None => std::future::pending::<()>().await,
            }
        };
        let started = watch_start(ready, fake(at), STALL, rule).await;
        (started, begun.elapsed())
    }

    /// Code review 2026-10-20 r3 P3-3, P3-4: a file larger than the version
    /// listed is kept for the episode it played for, and only that one.
    #[test]
    fn a_wrong_file_is_kept_for_its_episode() {
        let core = Core::temporary("default").unwrap();
        let mut pack = stream(&format!(r#"{{"infoHash":"{}"}}"#, "c".repeat(40)));
        pack.size_bytes = Some(1 << 30);
        let fifth = PlayTarget {
            season: Some(1),
            episode: Some(5),
            ..PlayTarget::default()
        };
        let path = "Show/Show.S01E05.1080p.WEB.mkv";
        assert!(judge_file(&core, &pack, &fifth, path, 3 << 30, false).is_some());
        let kept = crate::speed::wrong_file(core.library(), mq_library::hlc::now_ms());
        let digest = |e| mq_streams::target_digest(&pack.key, Some(1), Some(e));
        assert_eq!(kept, [digest(5)]);
        assert!(!kept.contains(&digest(6)), "another episode of the pack");
        assert!(judge_file(&core, &pack, &fifth, path, 1 << 30, false).is_none());
    }

    /// Code review 2026-10-20 r4 P3-7: a film's key without a file index
    /// can stand for every film of a collection, so its wrong file is not
    /// kept; with a file index, or for an episode, it is.
    #[test]
    fn a_wrong_file_is_kept_only_where_it_names_one_file() {
        let core = Core::temporary("default").unwrap();
        let film = PlayTarget::default();
        let mut collection = stream(&format!(r#"{{"infoHash":"{}"}}"#, "c".repeat(40)));
        collection.size_bytes = Some(1 << 30);
        let path = "Trilogy/Film.3.1080p.mkv";
        assert!(judge_file(&core, &collection, &film, path, 3 << 30, false).is_some());
        let kept = || crate::speed::wrong_file(core.library(), mq_library::hlc::now_ms());
        assert!(kept().is_empty(), "{}: no file index", collection.key);
        let mut one = stream(&format!(
            r#"{{"infoHash":"{}","fileIdx":2}}"#,
            "c".repeat(40)
        ));
        one.size_bytes = Some(1 << 30);
        assert!(judge_file(&core, &one, &film, path, 3 << 30, false).is_some());
        assert_eq!(kept().len(), 1, "{}: a file index", one.key);
    }

    /// Code review 2026-10-20 r4 P3-3: when a "Try again" run of a hand pick
    /// runs out of budget, the card keeps offering the next version.
    #[tokio::test]
    async fn a_hand_pick_keeps_its_offer_when_the_budget_runs_out() {
        let core = Core::temporary("default").unwrap();
        let versions = crate::views::versions::VersionsView::open(
            &core,
            crate::views::versions::film_params(),
        );
        // Loopback links from no install are refused at once.
        let link = |name: &str, n: u32| {
            stream(&format!(
                r#"{{"title":"{name}","url":"http://127.0.0.1:9/{n}.mkv"}}"#
            ))
        };
        let rows = crate::views::versions::rank_for_tests(vec![
            link("Movie.2020.1080p.WEB-DL.x264-HAND", 1),
            link("Movie.2020.1080p.BluRay.x264-NEXT", 2),
        ]);
        assert!(rows.len() == 2 && rows.iter().all(|r| r.key.viable));
        let (hand, next) = (rows[0].stream.key.clone(), rows[1].stream.key.clone());
        while !versions.snapshot().done {
            mq_rt::sleep(Duration::from_millis(10)).await;
        }
        versions.rows_for_tests(rows);
        let view =
            PlaybackView::open_picked(&core, versions.pick(&hand), PlayTarget::default(), &[]);
        let failed = || async {
            for _ in 0..3000 {
                if view.snapshot().phase == PlaybackPhase::Failed {
                    return;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            panic!("never failed: {:?}", view.snapshot());
        };
        failed().await;
        view.retry();
        {
            // As when the hand pick's source failed for a reason of its own
            // (no picture) just as the 3 minutes ran out.
            let mut s = lock(&view.state);
            s.version_failed = Some(NOT_HERE);
            s.retry_until = Some(mq_rt::Instant::now());
        }
        failed().await;
        let s = view.snapshot();
        assert_eq!(s.attempts.last().unwrap().error, RETRY_GAVE_UP);
        assert_eq!(s.offer.map(|o| o.key), Some(next));
    }

    /// Plans/pace-at-ready.md v2: a torrent the player starved on did not
    /// start, its swarm is skipped and the next version follows; any other
    /// fault leaves the version alone.
    #[cfg(feature = "torrent")]
    #[tokio::test]
    async fn a_starved_torrent_moves_on_as_one_that_did_not_start() {
        let core = Core::temporary("default").unwrap();
        let versions = crate::views::versions::VersionsView::open(
            &core,
            crate::views::versions::film_params(),
        );
        let link = |name: &str, n: u32| {
            stream(&format!(
                r#"{{"title":"{name}","url":"http://127.0.0.1:9/{n}.mkv"}}"#
            ))
        };
        let rows = crate::views::versions::rank_for_tests(vec![
            link("Movie.2020.1080p.WEB-DL.x264-FIRST", 1),
            link("Movie.2020.720p.WEB-DL.x264-NEXT", 2),
        ]);
        let first = rows[0].stream.key.clone();
        while !versions.snapshot().done {
            mq_rt::sleep(Duration::from_millis(10)).await;
        }
        versions.rows_for_tests(rows);
        versions.recommend_first_for_tests();
        let hash = "AB".repeat(20);

        let mut s = State::new(Vec::new(), None);
        s.network = Some(Some(hash.clone()));
        s.progressed = true;
        s.reported_ms = Some(178_000);
        let starved = swarm_starved(&mut s, Some(("timeout", None)));
        assert_eq!(starved, Some(hash.clone()));
        assert_eq!(s.version_failed, Some(STALLED), "after play: a stall");
        assert_eq!(s.snapshot.resume_ms, Some(178_000), "from where it stood");
        (s.version_failed, s.progressed, s.reported_ms) = (None, false, None);
        s.failed_hashes.clear();
        s.snapshot.resume_ms = None;
        swarm_starved(&mut s, Some(("network", None)));
        swarm_starved(&mut s, None);
        assert_eq!((s.version_failed, s.failed_hashes.len()), (None, 0));
        let slow = swarm_starved(&mut s, Some(("timeout", None)));
        assert_eq!(slow, Some(hash.clone()), "remembered as slow");
        assert_eq!(s.version_failed, Some(NOT_STARTED));
        assert_eq!(s.failed_hashes, [hash.to_ascii_lowercase()]);
        s.pick = Some(versions.pick(&first).handle);
        s.tried = vec![first];
        assert!(move_on(&mut s), "the next version follows");
    }

    /// Nightly 2026-12-22 (d112333dd6c570c0): a source that stutters plays
    /// less than `PLAYED_PAST_START` in the start's 90 s. The stall that
    /// leaves it opens the next version with a budget of its own, and does
    /// not end the play as one that did not start.
    #[tokio::test]
    async fn a_stall_move_after_the_starts_budget_opens_the_next_version() {
        let core = Core::temporary("default").unwrap();
        let versions = crate::views::versions::VersionsView::open(
            &core,
            crate::views::versions::film_params(),
        );
        let link = |name: &str, n: u32| {
            stream(&format!(
                r#"{{"title":"{name}","url":"http://127.0.0.1:9/{n}.mkv"}}"#
            ))
        };
        let rows = crate::views::versions::rank_for_tests(vec![
            link("Movie.2020.1080p.WEB-DL.x264-FIRST", 1),
            link("Movie.2020.720p.WEB-DL.x264-NEXT", 2),
        ]);
        let (first, next) = (rows[0].stream.clone(), rows[1].stream.key.clone());
        while !versions.snapshot().done {
            mq_rt::sleep(Duration::from_millis(10)).await;
        }
        versions.rows_for_tests(rows);
        versions.recommend_first_for_tests();

        let view = PlaybackView::open(&core, Vec::new(), PlayTarget::default());
        let stall = {
            let mut s = lock(&view.state);
            // Any resolve of the empty view stands down.
            s.run += 1;
            s.pick = Some(versions.pick(&first.key).handle);
            s.tried = vec![first.key.clone()];
            s.candidates = vec![first];
            s.next = 1;
            s.snapshot.phase = PlaybackPhase::Ready;
            s.snapshot.empty = None;
            s.start_at = Some(mq_rt::Instant::now() - START_BUDGET - Duration::from_secs(1));
            s.tries = 1;
            s.snapshot.start_budget_ends_at = Some(1);
            s.played_ms = 25_000;
            Stalled {
                generation: s.stall,
                at: 25_000,
                steady: true,
                wait: Duration::from_secs(4),
            }
        };
        let mover = Mover {
            core: view.core.clone(),
            target: view.target.clone(),
            plays: view.plays.clone(),
            state: Arc::downgrade(&view.state),
            snapshot: view.snapshot.clone(),
            task: view.task.clone(),
        };
        move_stalled(&mover, &view.state, stall);
        let begun = mq_rt::Instant::now();
        while view.snapshot().phase != PlaybackPhase::Failed && begun.elapsed().as_secs() < 30 {
            mq_rt::sleep(Duration::from_millis(10)).await;
        }
        // Its link answers nothing, so the play ends on that version's own
        // failure.
        let s = view.snapshot();
        assert!(
            s.attempts.iter().any(|a| a.key == next),
            "the next version was not tried: {:?} {:?}",
            s.empty,
            s.attempts
        );
    }

    /// Nightly 2026-12-22 (f7f56107, 9eef3f87): a source that played, if
    /// only for seconds, and dropped after the start's 90 s is followed by
    /// the next one. One that never played keeps the start's budget.
    #[tokio::test]
    async fn a_drop_after_the_starts_budget_goes_on_only_from_a_source_that_played() {
        let core = Core::temporary("default").unwrap();
        let link = |n: u32| stream(&format!(r#"{{"url":"http://127.0.0.1:9/{n}.mkv"}}"#));
        for (played_ms, goes_on) in [(5_000, true), (0, false)] {
            let view = PlaybackView::open(&core, Vec::new(), PlayTarget::default());
            let next = link(2).key.clone();
            {
                let mut s = lock(&view.state);
                // Any resolve of the empty view stands down.
                s.run += 1;
                s.candidates = vec![link(1), link(2)];
                s.next = 1;
                s.snapshot.phase = PlaybackPhase::Ready;
                s.snapshot.empty = None;
                s.start_at = Some(mq_rt::Instant::now() - START_BUDGET - Duration::from_secs(1));
                s.tries = 1;
                s.played_ms = played_ms;
            }
            view.fail_over(None, Some("timeout"), None, "timeout");
            let begun = mq_rt::Instant::now();
            while view.snapshot().phase != PlaybackPhase::Failed && begun.elapsed().as_secs() < 30 {
                mq_rt::sleep(Duration::from_millis(10)).await;
            }
            let s = view.snapshot();
            assert_eq!(
                s.attempts.iter().any(|a| a.key == next),
                goes_on,
                "played {played_ms} ms: {:?} {:?}",
                s.empty,
                s.attempts
            );
            assert_eq!(s.empty == Some(EmptyKind::NotStarted), !goes_on);
        }
    }

    /// Nightly 2026-12-22 (16dc6947, cc493577): Android's player gives a
    /// starved torrent up as `timeout` in its own words after about 35 s.
    /// The next version follows, as when the core sees the swarm starve.
    #[cfg(feature = "torrent")]
    #[tokio::test]
    async fn a_torrent_the_player_timed_out_on_moves_to_the_next_version() {
        let core = Core::temporary("default").unwrap();
        let versions = crate::views::versions::VersionsView::open(
            &core,
            crate::views::versions::film_params(),
        );
        let link = |name: &str, n: u32| {
            stream(&format!(
                r#"{{"title":"{name}","url":"http://127.0.0.1:9/{n}.mkv"}}"#
            ))
        };
        let rows = crate::views::versions::rank_for_tests(vec![
            link("Movie.2020.1080p.WEB-DL.x264-FIRST", 1),
            link("Movie.2020.720p.WEB-DL.x264-NEXT", 2),
        ]);
        let (first, next) = (rows[0].stream.clone(), rows[1].stream.key.clone());
        while !versions.snapshot().done {
            mq_rt::sleep(Duration::from_millis(10)).await;
        }
        versions.rows_for_tests(rows);
        versions.recommend_first_for_tests();

        let view = PlaybackView::open(&core, Vec::new(), PlayTarget::default());
        {
            let mut s = lock(&view.state);
            // Any resolve of the empty view stands down.
            s.run += 1;
            s.pick = Some(versions.pick(&first.key).handle);
            s.tried = vec![first.key.clone()];
            s.candidates = vec![first];
            s.next = 1;
            s.network = Some(Some("AB".repeat(20)));
            s.snapshot.phase = PlaybackPhase::Ready;
            s.snapshot.empty = None;
        }
        view.fail_over(None, Some("timeout"), None, "timeout");
        let begun = mq_rt::Instant::now();
        while view.snapshot().phase != PlaybackPhase::Failed && begun.elapsed().as_secs() < 30 {
            mq_rt::sleep(Duration::from_millis(10)).await;
        }
        let s = view.snapshot();
        assert!(
            s.attempts.iter().any(|a| a.key == next),
            "the next version was not tried: {:?} {:?}",
            s.empty,
            s.attempts
        );
    }

    /// Plans/swarm-speed.md v2: a start that ran `LIVE` from its add marks
    /// its swarm slow; one the budget cut sooner says nothing of it.
    #[cfg(feature = "torrent")]
    #[tokio::test(start_paused = true)]
    async fn only_a_start_that_ran_30s_marks_its_swarm_slow() {
        let core = Core::temporary("default").unwrap();
        let now = || mq_library::hlc::now_ms();
        let added = tokio::time::Instant::now();
        tokio::time::advance(LIVE - Duration::from_secs(1)).await;
        remember_slow(&core, "AAAA", added);
        assert!(crate::speed::slow_swarms(core.library(), now()).is_empty());
        tokio::time::advance(Duration::from_secs(1)).await;
        remember_slow(&core, "AAAA", added);
        assert_eq!(crate::speed::slow_swarms(core.library(), now()), ["aaaa"]);
    }

    /// A swarm that did not start reads "did not start here", unless the
    /// version already did not play here: that reason stays, and the first
    /// move keeps it as why the announced version was left.
    #[cfg(feature = "torrent")]
    #[tokio::test]
    async fn a_reason_it_did_not_play_here_outlasts_a_swarm_failure() {
        let core = Core::temporary("default").unwrap();
        let versions = crate::views::versions::VersionsView::open(
            &core,
            crate::views::versions::film_params(),
        );
        let link = |name: &str, n: u32| {
            stream(&format!(
                r#"{{"title":"{name}","url":"http://127.0.0.1:9/{n}.mkv"}}"#
            ))
        };
        let rows = crate::views::versions::rank_for_tests(vec![
            link("Movie.2020.1080p.WEB-DL.x264-FIRST", 1),
            link("Movie.2020.720p.WEB-DL.x264-NEXT", 2),
        ]);
        let first = rows[0].stream.key.clone();
        while !versions.snapshot().done {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        versions.rows_for_tests(rows);
        versions.recommend_first_for_tests();

        let mut s = State::new(Vec::new(), None);
        failed_to_start(&mut s);
        assert_eq!(s.version_failed, Some(NOT_STARTED));
        s.version_failed = Some(NOT_HERE);
        failed_to_start(&mut s);
        assert_eq!(s.version_failed, Some(NOT_HERE), "kept over the swarm");
        s.pick = Some(versions.pick(&first).handle);
        s.tried = vec![first];
        assert!(move_on(&mut s));
        assert_eq!(s.left_because, Some(NOT_HERE));
        assert_eq!((s.version_failed, s.hops), (None, 1));
    }

    /// A run that ended on the budget never reached `move_on`, so the
    /// version's failure and its words are still held: Try again drops them
    /// with the rest, so a later failure that is not the version's never
    /// moves on in their name.
    #[tokio::test]
    async fn try_again_drops_a_version_failure_left_held() {
        let core = Core::temporary("default").unwrap();
        let view = PlaybackView::open(&core, Vec::new(), PlayTarget::default());
        while view.snapshot().phase != PlaybackPhase::Failed {
            mq_rt::sleep(Duration::from_millis(10)).await;
        }
        lock(&view.state).version_failed = Some(NOT_HERE);
        view.retry();
        assert_eq!(lock(&view.state).version_failed, None);
    }

    /// Code review 2026-10-20 r4 P3-8: in a "Try again" run with 20 s left,
    /// the metadata wait, the deadline and the cap are cut to 20 s.
    #[cfg(feature = "torrent")]
    #[tokio::test(start_paused = true)]
    async fn a_retry_cuts_each_limit_to_what_is_left() {
        let core = Core::temporary("default").unwrap();
        let view = PlaybackView::open(&core, Vec::new(), PlayTarget::default());
        let left = Duration::from_secs(20);
        lock(&view.state).retry_until = Some(mq_rt::Instant::now() + left);
        let rule = start_rule(&lock(&view.state));
        assert_eq!((rule.deadline, rule.cap), (left, left));
        assert_eq!(within_budget(&view.state, METADATA_TIMEOUT), left);
    }

    /// Plans/play-every-version.md 2e: a first play whose only swarm never
    /// answers runs to the budget's end and fails then, never later, with
    /// "This didn't start".
    #[cfg(feature = "torrent")]
    #[tokio::test(start_paused = true)]
    async fn a_first_play_fails_at_90s_as_not_started() {
        let core = Core::temporary("default").unwrap();
        // An engine of its own: two tests starting the shared one at once
        // made this one flaky (review 2026-10-23 P2-3).
        let (engine, _dir) = own_engine().await;
        core.set_torrent_engine(engine);
        let silent = silent_tracker();
        let swarm = dead_torrent(&silent);
        let begun = mq_rt::Instant::now();
        let view = PlaybackView::open(&core, vec![swarm], PlayTarget::default());
        while view.snapshot().phase != PlaybackPhase::Failed && begun.elapsed().as_secs() < 200 {
            mq_rt::sleep(Duration::from_millis(100)).await;
        }
        let s = view.snapshot();
        assert_eq!(s.phase, PlaybackPhase::Failed, "{s:?}");
        assert!(
            (90..92).contains(&begun.elapsed().as_secs()),
            "{:?} {:?}",
            begun.elapsed(),
            s.attempts
        );
        assert_eq!(s.empty, Some(EmptyKind::NotStarted), "{:?}", s.attempts);
        assert!(!s.choose_another && s.start_budget_ends_at.is_none());
    }

    /// Review 2026-10-23 P3-1, P3-2: two sources of one dead swarm run out
    /// before the budget (the second is skipped at once): the card reads
    /// notStarted, not unreachable, and a swarm let go before the full 30 s
    /// details wait is not remembered as dead. The budget's end shows while
    /// it runs.
    #[cfg(feature = "torrent")]
    #[tokio::test(start_paused = true)]
    async fn dead_swarms_that_run_out_before_90s_read_not_started() {
        let core = Core::temporary("default").unwrap();
        let (engine, _dir) = own_engine().await;
        core.set_torrent_engine(engine);
        let silent = silent_tracker();
        let (dead, mut again) = (dead_torrent(&silent), dead_torrent(&silent));
        again.addon_id = "another".into();
        let begun = mq_rt::Instant::now();
        let view = PlaybackView::open(&core, vec![dead, again], PlayTarget::default());
        // A peer was reached before in the chain.
        lock(&view.state).dead.reached = true;
        let mut ends = None;
        while view.snapshot().phase != PlaybackPhase::Failed && begun.elapsed().as_secs() < 200 {
            ends = ends.or(view.snapshot().start_budget_ends_at);
            mq_rt::sleep(Duration::from_millis(100)).await;
        }
        let s = view.snapshot();
        assert!(
            (20..22).contains(&begun.elapsed().as_secs()),
            "{:?} {:?}",
            begun.elapsed(),
            s.attempts
        );
        assert_eq!(s.empty, Some(EmptyKind::NotStarted), "{:?}", s.attempts);
        let ends = ends.expect("the budget's end while it ran");
        let now = mq_library::hlc::now_ms();
        assert!(ends > now && ends <= now + 90_000, "{ends} {now}");
        let dead = crate::speed::dead_swarms(core.library(), now);
        assert!(dead.is_empty(), "{dead:?}");
    }

    /// Review 2026-10-23 P2-1: "Try again" begins with a first attempt.
    #[tokio::test]
    async fn try_again_begins_with_a_first_attempt() {
        let core = Core::temporary("default").unwrap();
        let view = PlaybackView::open(&core, Vec::new(), PlayTarget::default());
        for _ in 0..100 {
            if view.snapshot().phase == PlaybackPhase::Failed {
                break;
            }
            mq_rt::sleep(Duration::from_millis(10)).await;
        }
        lock(&view.state).tries = 3;
        view.retry();
        assert_eq!(lock(&view.state).tries, 0);
    }

    /// The budget's end on a streaming service's resolve, in any build: a
    /// service that takes the request and never answers ends the playback
    /// as notStarted when the budget runs out, not when its own request
    /// gives up. The budget starts 87 s in, so the test takes seconds.
    #[tokio::test]
    async fn a_silent_service_ends_with_the_budget() {
        let core = Core::temporary("default").unwrap();
        // Takes every request and never answers.
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        mq_rt::spawn(async move {
            let mut held = Vec::new();
            while let Ok((socket, _)) = listener.accept().await {
                held.push(socket);
            }
        });
        core.set_debrid_origin(&base);
        core.set_debrid_keys(&[(StoreId::RealDebrid, "rd".into())]);
        let torrent = stream(&format!(
            r#"{{"infoHash":"{}","fileIdx":0}}"#,
            "e".repeat(40)
        ));
        let view = PlaybackView::open(&core, vec![torrent], PlayTarget::default());
        // Before the resolve runs (this test's one thread): 3 s left.
        let moved = mq_rt::Instant::now();
        lock(&view.state).start_at = Some(moved - START_BUDGET + Duration::from_secs(3));
        while view.snapshot().phase != PlaybackPhase::Failed && moved.elapsed().as_secs() < 60 {
            mq_rt::sleep(Duration::from_millis(50)).await;
        }
        let s = view.snapshot();
        let ended = moved.elapsed();
        assert_eq!(s.phase, PlaybackPhase::Failed, "{s:?}");
        assert!(
            (Duration::from_millis(2500)..Duration::from_millis(8000)).contains(&ended),
            "{ended:?} {:?}",
            s.attempts
        );
        assert_eq!(s.empty, Some(EmptyKind::NotStarted), "{:?}", s.attempts);
    }

    /// A source whose open failed is named in the report, as one the player
    /// dropped is (nightly 2026-12-13): a play whose every source failed to
    /// open sent a report that named none.
    #[tokio::test]
    async fn a_source_that_did_not_open_is_in_the_report() {
        let core = Core::temporary("default").unwrap();
        // The second source goes through a service that takes every request
        // and never answers, so the play is still opening it.
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        mq_rt::spawn(async move {
            let mut held = Vec::new();
            while let Ok((socket, _)) = listener.accept().await {
                held.push(socket);
            }
        });
        core.set_debrid_origin(&base);
        core.set_debrid_keys(&[(StoreId::RealDebrid, "rd".into())]);
        // The first: a link the stream server refuses (a private address).
        let refused = stream(r#"{"url":"http://127.0.0.1:1/a.mkv"}"#);
        let slow = stream(&format!(
            r#"{{"infoHash":"{}","fileIdx":0}}"#,
            "e".repeat(40)
        ));
        let view = PlaybackView::open(&core, vec![refused, slow], PlayTarget::default());
        let started = mq_rt::Instant::now();
        while lock(&view.state).report_attempts.is_empty() && started.elapsed().as_secs() < 30 {
            mq_rt::sleep(Duration::from_millis(50)).await;
        }
        let s = lock(&view.state);
        assert_eq!(s.report_attempts.len(), 1, "{:?}", s.snapshot.attempts);
        assert_eq!(s.report_attempts[0].source.as_deref(), Some("http"));
        assert_eq!(s.report_attempts[0].failure.as_deref(), Some("private"));
        assert_eq!(s.report_attempts[0].status, None);
    }

    /// A player's own `kind` is a free string at the bridge: only a listed
    /// word reaches an attempt's failure, anything else is `other`, and every
    /// word the runtime writes itself is listed.
    #[test]
    fn an_attempts_failure_is_a_closed_word() {
        let link = stream(r#"{"url":"http://127.0.0.1:1/a.mkv"}"#);
        let said = |kind: &str| report_attempt(&link, Some(kind), None).failure;
        for hostile in ["private.example", "holiday.mkv", "", "HTTP", "a b"] {
            assert_eq!(said(hostile).as_deref(), Some("other"), "{hostile}");
        }
        assert_eq!(report_attempt(&link, None, None).failure, None);
        let own = [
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
            "disk",
            "engine",
            "refused",
            "claim",
            "noDetails",
            "noPeers",
            "noUnchoke",
            "stalled",
            "held",
            "same",
        ];
        let opened = [
            None,
            Some(OpenWhy::Status(403)),
            Some(OpenWhy::Silent),
            Some(OpenWhy::Private),
            Some(OpenWhy::Playlist),
            Some(OpenWhy::Format),
            Some(OpenWhy::Protected),
            Some(OpenWhy::Page),
        ]
        .map(|why| open_kind(why).0);
        let reached = mq_http::REACH.map(|reach| open_kind(Some(OpenWhy::Unreachable(reach))).0);
        for word in own.into_iter().chain(opened).chain(reached) {
            assert_eq!(said(word).as_deref(), Some(word), "{word}");
        }
    }

    /// The report of a link that did not open says why: the origin's status,
    /// or a closed word for a connection that never came to be. No address,
    /// host or body goes with it.
    #[tokio::test]
    async fn a_link_that_did_not_open_says_why_in_the_report() {
        let core = Core::temporary("default").unwrap();
        // A last source that never answers keeps the play, and so its
        // report's attempts, from ending.
        let held = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        core.set_debrid_origin(&format!("http://{}", held.local_addr().unwrap()));
        core.set_debrid_keys(&[(StoreId::RealDebrid, "rd".into())]);
        mq_rt::spawn(async move {
            let mut kept = Vec::new();
            while let Ok((socket, _)) = held.accept().await {
                kept.push(socket);
            }
        });
        // A local origin answering 403, and a port nothing listens on; their
        // addon is local too, so the server may reach them.
        let origin = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let denied_port = origin.local_addr().unwrap().port();
        mq_rt::spawn(async move {
            while let Ok((mut socket, _)) = origin.accept().await {
                let mut buf = [0u8; 4096];
                let _ = tokio::io::AsyncReadExt::read(&mut socket, &mut buf).await;
                let _ = tokio::io::AsyncWriteExt::write_all(
                    &mut socket,
                    b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                )
                .await;
            }
        });
        // A playlist this player does not play: it asks for no formats.
        let playlist = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let playlist_port = playlist.local_addr().unwrap().port();
        mq_rt::spawn(async move {
            while let Ok((mut socket, _)) = playlist.accept().await {
                let mut buf = [0u8; 4096];
                let _ = tokio::io::AsyncReadExt::read(&mut socket, &mut buf).await;
                let body = "#EXTM3U\n#EXT-X-TARGETDURATION:4\n#EXTINF:4,\nseg.ts\n#EXT-X-ENDLIST\n";
                let reply = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/vnd.apple.mpegurl\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = tokio::io::AsyncWriteExt::write_all(&mut socket, reply.as_bytes()).await;
            }
        });
        // Bound to the end of the test without listening: a freed port can go
        // to another test's server, which then answers.
        let dead = tokio::net::TcpSocket::new_v4().unwrap();
        dead.bind("127.0.0.1:0".parse().unwrap()).unwrap();
        let dead_port = dead.local_addr().unwrap().port();
        let local = |port: u16| {
            let mut link = stream(&format!(r#"{{"url":"http://127.0.0.1:{port}/v.mkv"}}"#));
            link.addon_url = url::Url::parse("http://127.0.0.1:9/manifest.json").ok();
            link
        };
        let slow = stream(&format!(
            r#"{{"infoHash":"{}","fileIdx":0}}"#,
            "e".repeat(40)
        ));
        let view = PlaybackView::open_for(
            &core,
            vec![
                local(denied_port),
                local(dead_port),
                local(playlist_port),
                slow,
            ],
            PlayTarget::default(),
            &[],
        );
        let started = mq_rt::Instant::now();
        while lock(&view.state).report_attempts.len() < 3 && started.elapsed().as_secs() < 30 {
            mq_rt::sleep(Duration::from_millis(50)).await;
        }
        let s = lock(&view.state);
        let seen: Vec<_> = s
            .report_attempts
            .iter()
            .map(|a| (a.failure.as_deref(), a.status))
            .collect();
        assert_eq!(
            seen,
            [
                (Some("open"), Some(403)),
                (Some("refused"), None),
                (Some("format"), None),
            ],
            "{:?}",
            s.snapshot.attempts
        );
    }

    /// Review 2026-10-23 P2-2, in any build: a link opening slowly gets
    /// "Choose another version" 20 s into the loading screen, and fails as
    /// notStarted when the budget ends, by the one clock every kind of
    /// source shares (the clocks start 19 s and 87 s in, so the test takes
    /// seconds). A link's probe is cut to the budget too, so here the
    /// button is what only the clock gives.
    #[tokio::test]
    async fn a_slow_link_gets_the_button_and_ends_with_the_budget() {
        let core = Core::temporary("default").unwrap();
        // Accepts and never answers: the probe waits its 8 s.
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        mq_rt::spawn(async move {
            let mut held = Vec::new();
            while let Ok((socket, _)) = listener.accept().await {
                held.push(socket);
            }
        });
        let mut link = stream(&format!(r#"{{"url":"{base}/v.mp4"}}"#));
        link.addon_url = Some(url::Url::parse(&format!("{base}/manifest.json")).unwrap());
        let view = PlaybackView::open(&core, vec![link], PlayTarget::default());
        // Before the resolve runs (this test's one thread): the loading
        // screen up 19 s, 3 s of the budget left.
        let moved = mq_rt::Instant::now();
        {
            let mut s = lock(&view.state);
            s.snapshot.start = Some(StartProgress {
                stage: StartStage::Connecting,
                peers: 0,
                have_bytes: 0,
                need_bytes: 0,
                bytes_per_s: 0,
                source: 0,
                sources: 1,
                progress: 0.0,
                caption: None,
            });
            s.loading_since = moved - Duration::from_secs(19);
            s.start_at = Some(moved - START_BUDGET + Duration::from_secs(3));
        }
        let mut button = None;
        while view.snapshot().phase != PlaybackPhase::Failed && moved.elapsed().as_secs() < 15 {
            if view.snapshot().choose_another && button.is_none() {
                button = Some(moved.elapsed());
            }
            mq_rt::sleep(Duration::from_millis(50)).await;
        }
        let s = view.snapshot();
        let button = button.unwrap_or_else(|| panic!("no button: {s:?}"));
        assert!(button < Duration::from_millis(1500), "{button:?}");
        let ended = moved.elapsed();
        assert!(
            ended < Duration::from_millis(4500),
            "{ended:?} {:?}",
            s.attempts
        );
        assert_eq!(s.phase, PlaybackPhase::Failed);
        assert_eq!(s.empty, Some(EmptyKind::NotStarted), "{:?}", s.attempts);
    }

    /// Code review 2026-10-20 r4 P3-1: a metadata wait a "Try again" budget
    /// cut short is not taken for a dead swarm, though a peer was reached
    /// before in the chain.
    #[cfg(feature = "torrent")]
    #[tokio::test(start_paused = true)]
    async fn a_metadata_wait_the_budget_cut_short_is_not_a_dead_swarm() {
        let core = Core::temporary("default").unwrap();
        let hash = "e".repeat(40);
        let swarm = stream(&format!(r#"{{"infoHash":"{hash}","fileIdx":0}}"#));
        let view = PlaybackView::open(&core, vec![swarm], PlayTarget::default());
        {
            let mut s = lock(&view.state);
            // A "Try again" run, as `retry` starts it.
            s.retry_until = Some(mq_rt::Instant::now() + Duration::from_secs(5));
            s.patient = true;
            s.dead.reached = true;
        }
        for _ in 0..600 {
            if view.snapshot().phase == PlaybackPhase::Failed {
                break;
            }
            mq_rt::sleep(Duration::from_millis(100)).await;
        }
        let s = view.snapshot();
        assert_eq!(s.phase, PlaybackPhase::Failed, "{s:?}");
        let dead = crate::speed::dead_swarms(core.library(), mq_library::hlc::now_ms());
        assert!(dead.is_empty(), "{dead:?}");
    }

    /// A swarm with peers that sends nothing is cut once its first window
    /// (30 s from the first peer) ends, when another candidate can play,
    /// and is remembered: nothing came.
    #[tokio::test(start_paused = true)]
    async fn a_dead_swarm_is_cut_after_its_first_window() {
        let (started, took) = watch(None, |_| (0, 3), true).await;
        assert!(matches!(started, Started::Stalled { nothing: true }));
        assert!((30..33).contains(&took.as_secs()), "{took:?}");
    }

    /// A healthy swarm that is slow to start (the Android bare-hash runs
    /// spent most of their first 19 s finding peers): no peer for 15 s, the
    /// first bytes 18 s after it, Ready at 42 s. Never cut: its first window
    /// starts at its first peer and lasts 30 s.
    #[tokio::test(start_paused = true)]
    async fn a_slow_starting_healthy_swarm_is_never_cut() {
        let at = |t: u64| {
            let peers = if t < 15 { 0 } else { 4 };
            (t.saturating_sub(33) * 300 * KIB, peers)
        };
        let (started, took) = watch(Some(Duration::from_secs(42)), at, true).await;
        assert!(matches!(started, Started::Ready(())), "{took:?}");
    }

    /// With no other candidate a dead swarm gets the whole deadline; so does
    /// one where no peer ever connects.
    #[tokio::test(start_paused = true)]
    async fn the_deadline_holds_with_no_other_candidate_or_no_peer() {
        let (started, took) = watch(None, |_| (0, 3), false).await;
        assert!(matches!(started, Started::Late { .. }));
        assert!(took >= DEADLINE, "{took:?}");
        let (started, took) = watch(None, |_| (0, 0), true).await;
        assert!(matches!(started, Started::Late { .. }));
        assert!(took >= DEADLINE, "{took:?}");
    }

    /// After its first 256 KiB a swarm gets 15 s for each next 256 KiB: one
    /// that stops is cut, but not remembered, since it sent something.
    #[tokio::test(start_paused = true)]
    async fn a_swarm_that_stops_is_cut_but_not_remembered() {
        let (started, took) = watch(None, |t| ((t.min(6)) * 60 * KIB, 2), true).await;
        assert!(matches!(started, Started::Stalled { nothing: false }));
        assert!((19..23).contains(&took.as_secs()), "{took:?}");
    }

    /// A swarm that keeps sending and is the only thing that can play is
    /// kept past the deadline: a slow head ready at 90 s plays. A ready
    /// head wins at once.
    #[tokio::test(start_paused = true)]
    async fn a_swarm_that_keeps_sending_alone_is_kept_past_the_deadline() {
        let sending = |t| (t * 30 * KIB, 5);
        let (started, took) = watch(Some(Duration::from_secs(90)), sending, false).await;
        assert!(matches!(started, Started::Ready(())), "{took:?}");
        let (started, _) = watch(Some(Duration::from_secs(20)), |t| (t * 300 * KIB, 5), true).await;
        assert!(matches!(started, Started::Ready(())));
    }

    /// Code review 2026-10-20 r2 P2-1: a trickle never holds the start. With
    /// another candidate it is cut at the deadline; alone, at three.
    #[tokio::test(start_paused = true)]
    async fn a_trickle_is_cut_at_the_deadline_or_three() {
        let trickle = |t| (t * 30 * KIB, 5);
        let (started, took) = watch(None, trickle, true).await;
        assert!(matches!(started, Started::Late { unchoked: true }));
        assert!((60..62).contains(&took.as_secs()), "{took:?}");
        let (started, took) = watch(None, trickle, false).await;
        assert!(matches!(started, Started::Late { unchoked: true }));
        assert!((180..182).contains(&took.as_secs()), "{took:?}");
    }

    /// 3.4: the engine's file must be the version listed; only larger
    /// fails (a pack's file is smaller), and another episode fails.
    #[test]
    fn the_engines_file_must_be_the_version_listed() {
        let episode = PlayTarget {
            season: Some(1),
            episode: Some(5),
            ..PlayTarget::default()
        };
        let gb = 1u64 << 30;
        let file = "Show/Show.S01E05.1080p.WEB.mkv";
        assert_eq!(
            wrong_file(file, 2 * gb, Some(2 * gb), &episode, false),
            None
        );
        assert_eq!(
            wrong_file(file, 2 * gb, Some(40 * gb), &episode, false),
            None,
            "a pack's size listed"
        );
        assert!(
            wrong_file(file, 3 * gb, Some(2 * gb), &episode, false).is_some(),
            "larger"
        );
        // Code review r1 P2-3: an absolute episode number with no season
        // is not judged against the per-season episode.
        let anime = PlayTarget {
            season: Some(21),
            episode: Some(1),
            ..PlayTarget::default()
        };
        assert_eq!(
            wrong_file(
                "[SubsPlease] One Piece - 1071 (1080p).mkv",
                gb,
                Some(gb),
                &anime,
                false
            ),
            None
        );
        let other = "Show/Show.S01E06.1080p.WEB.mkv";
        assert!(wrong_file(other, gb, Some(gb), &episode, false).is_some());
        assert_eq!(
            wrong_file(other, gb, Some(gb), &episode, true),
            None,
            "found by the episode"
        );
        assert_eq!(
            wrong_file(
                "Movie.2020.1080p.mkv",
                gb,
                None,
                &PlayTarget::default(),
                false
            ),
            None
        );
    }

    #[test]
    fn a_link_names_its_live_megabytes_and_speed() {
        assert_eq!(
            downloading_words(4_100_000, 2 << 20),
            "Downloading, 4.1 MB, 2.1 MB/s"
        );
        assert_eq!(downloading_words(8_000_000, 0), "Downloading, 8 MB");
    }

    /// Plans/player-polish.md 1.3: one start's progress never goes back,
    /// not when its peers and speed drop, nor when the next source starts;
    /// it stays under 1 with all of the start in; each stage gets its words
    /// once the source has taken 3 s.
    #[tokio::test(start_paused = true)]
    async fn a_start_never_goes_back_and_names_its_stage() {
        let link = |n: u32| stream(&format!(r#"{{"url":"http://127.0.0.1:9/{n}.mkv"}}"#));
        let mut s = State::new(vec![link(1), link(2)], None);
        s.next = 1;
        begin_start(&mut s, StartStage::Details);
        let at = |stage, peers, have, rate| Sample {
            stage,
            peers,
            have,
            need: 8_400_000,
            rate,
        };
        use StartStage::{Buffering, Connecting, Details};
        let steps = [
            (0, at(Details, 0, 0, 0), None),
            (4, at(Details, 0, 0, 0), Some("Getting the file's details")),
            (1, at(Connecting, 3, 0, 0), Some("Finding peers, 3 so far")),
            (
                1,
                at(Buffering, 6, 4_100_000, 2 << 20),
                Some("Buffering, 4.1 of 8.4 MB, 2.1 MB/s"),
            ),
            (
                1,
                at(Buffering, 1, 4_100_000, 0),
                Some("Buffering, 4.1 of 8.4 MB"),
            ),
            (
                1,
                at(Buffering, 20, 8_400_000, 9 << 20),
                Some("Buffering, 8.4 of 8.4 MB, 9.4 MB/s"),
            ),
        ];
        let mut seen: Vec<f32> = Vec::new();
        for (wait, x, words) in steps {
            tokio::time::advance(Duration::from_secs(wait)).await;
            show_start(&mut s, x);
            let start = s.snapshot.start.clone().unwrap();
            assert_eq!(start.caption.as_deref(), words, "{x:?}");
            assert_eq!(start.stage, x.stage);
            seen.push(start.progress);
        }
        assert!(seen.windows(2).all(|w| w[0] <= w[1]), "{seen:?}");
        assert_eq!(seen[4], seen[3], "fewer peers and no speed: held");
        // Only real bytes move the bar: details, peers and speed do not.
        assert!(seen[..3].iter().all(|p| *p == 0.0), "{seen:?}");
        assert!(seen[3] > seen[2], "{seen:?}");
        let last = seen[5];
        assert!(last > 0.9 && last < 1.0, "{last}");
        // The next source goes on from there and says which it is.
        s.next = 2;
        begin_start(&mut s, Details);
        let start = s.snapshot.start.clone().unwrap();
        assert_eq!((start.source, start.sources, start.progress), (2, 2, last));
        assert_eq!(start.caption.as_deref(), Some("Trying source 2 of 2"));
        show_start(&mut s, Sample::default());
        let start = s.snapshot.start.clone().unwrap();
        assert_eq!(start.progress, last, "never back");
        assert_eq!(start.caption.as_deref(), Some("Trying source 2 of 2"));
        // A later start of a file that was Ready once: the engine counts
        // nothing, and the words say no numbers.
        tokio::time::advance(Duration::from_secs(4)).await;
        show_start(&mut s, at(Buffering, 4, 0, 0).with_need(0));
        let start = s.snapshot.start.clone().unwrap();
        assert_eq!(start.caption.as_deref(), Some("Buffering"));
        assert_eq!(start.progress, last, "never back");
    }

    /// Plans/player-polish.md 2.2: a track is named by what tells its
    /// release apart, the group then source and resolution; by the text
    /// itself when it names none of them. A "-hi", ".HI." or "SDH" mark is
    /// for the hard of hearing, and never read as the group.
    #[test]
    fn a_track_is_named_by_what_its_release_says() {
        for (text, name) in [
            ("Show.S01E01.1080p.WEB.h264-CAKES", Some("CAKES, WEB 1080p")),
            (
                "Show.S01E01.1080p.WEBRip.x265.10bit-PSA",
                Some("PSA, WEBRip 1080p 10 bit"),
            ),
            ("Show.S01E01.DVDRip.XviD-ORPHEUS", Some("ORPHEUS, DVD")),
            (
                "Movie.2020.2160p.UHD.BluRay.REMUX.HEVC-FGT",
                Some("FGT, Remux 2160p"),
            ),
            ("TOPAZ", None),
        ] {
            assert_eq!(
                short_name(&mq_relparse::parse(text)).as_deref(),
                name,
                "{text}"
            );
        }
        let track = |release: &str| {
            SubtitleTrack::new("u".into(), "eng", None, "Subs", Some(release.into()))
        };
        let hi = track("Sintel.2010.1080p.WEB-DL.DDP5.1.H.264-FLUX-hi");
        assert_eq!(
            (hi.name.as_str(), hi.hearing_impaired),
            ("FLUX, WEB 1080p", true)
        );
        assert_eq!(
            hi.release.as_deref(),
            Some("Sintel.2010.1080p.WEB-DL.DDP5.1.H.264-FLUX-hi"),
            "the text kept for the detail line"
        );
        let wire = serde_json::to_value(&hi).unwrap();
        assert_eq!(
            wire["release"],
            hi.release.as_deref().unwrap(),
            "on the wire"
        );
        for marked in [
            "Film.2020.1080p.WEB-FLUX.HI",
            "Film 2020 SDH",
            "Film.2020-HI",
            "Film.2020.1080p.WEB-GRP [HI]",
            "Film.2020.hi.1080p.WEB-GRP",
            // Round 2 N1: the sidecar naming, the track's own language first.
            "Film.2020.1080p.WEB-GRP.en.hi",
        ] {
            assert!(track(marked).hearing_impaired, "{marked}");
        }
        // Round 2 N2: a bracketed mark goes with both its brackets, so the
        // group survives in the name.
        for marked in [
            "Film.2020.1080p.WEB-GRP [HI]",
            "Film.2020.1080p.WEB-GRP (SDH)",
            "Film.2020.1080p.WEB-GRP.en.hi",
        ] {
            assert_eq!(track(marked).name, "GRP, WEB 1080p", "{marked}");
        }
        // Review P3-2: beside a language "HI" is Hindi; a title's "Hi" is
        // no mark.
        for plain in [
            "Hi.Score.Girl.S01E01.1080p.WEB-GRP",
            "Say.Hi.2020.1080p.WEB-GRP",
            "Film.2020.1080p.WEB-HIGH",
            "Movie.2020.1080p.WEB-DL.EN-HI",
            "Movie.2020.1080p.WEB.DD5.1.HI.TA-GRP",
        ] {
            assert!(!track(plain).hearing_impaired, "{plain}");
        }
        assert_eq!(track("TOPAZ").name, "TOPAZ", "nothing parses: the text");
        // Review P3-3: a language or a title word is no group, and with no
        // source or resolution beside it nothing is.
        for text in ["Sintel (2010) - English", "The.Amazing.Spider-Man"] {
            assert_eq!(track(text).name, text, "{text}");
        }
        let bare = SubtitleTrack::new("u".into(), "eng", None, "Subs", None);
        // No text at all: its language, never its source.
        assert_eq!((bare.name.as_str(), bare.release), ("English", None));
    }

    /// Review P3-3: the playing release's "group" is no language or title
    /// word, so no subtitle fits by naming it.
    #[test]
    fn the_playing_group_is_a_release_group() {
        let group = |name: &str| OwnedPlaying::of(&mq_relparse::parse(name)).group;
        assert_eq!(group("Sintel (2010) - English"), None);
        assert_eq!(group("Movie.2020.1080p.WEB-DL.Hindi-English"), None);
        assert_eq!(group("The.Amazing.Spider-Man"), None);
        assert_eq!(
            group("Sintel.2010.1080p.WEB-DL-FLUX").as_deref(),
            Some("FLUX")
        );
    }

    /// Review P3-4: a label that only names the language gives way to the
    /// file name.
    #[test]
    fn a_language_label_gives_way_to_the_file_name() {
        let body = br#"{"subtitles":[{"id":"1","lang":"eng","label":"English",
            "url":"https://subs.test/1.srt","subtitleFileName":"Film.2020.1080p.WEB.h264-CAKES.srt"}]}"#;
        let w = &decode_subtitles(body).unwrap().subtitles[0];
        assert_eq!(
            release(w).as_deref(),
            Some("Film.2020.1080p.WEB.h264-CAKES")
        );
        assert_eq!(
            track(w, "Subs", "", "u".into(), false).name,
            "CAKES, WEB 1080p"
        );
    }

    /// A label that is a file name, SubSense's "provider · [format] · file",
    /// reads as that file; a label of plain words stays the addon's, parted
    /// or not.
    #[test]
    fn a_label_that_names_a_file_reads_as_the_file() {
        assert_eq!(
            labelled_file("OpenSubtitles · [SRT] · sintel.he.srt").as_deref(),
            Some("sintel.he.srt")
        );
        assert_eq!(
            labelled_file("[SRT] sintel_en.srt").as_deref(),
            Some("sintel_en.srt")
        );
        // Parts alone are an addon's own words, not a file.
        assert_eq!(labelled_file("English | SDH"), None);
        assert_eq!(labelled_file("Spanish · Latin America"), None);
        assert_eq!(
            labelled_file("OpenSubtitles · [SRT] · Sintel").as_deref(),
            Some("Sintel")
        );
        assert_eq!(labelled_file("English (Forced)"), None);
        assert_eq!(labelled_file("Mr. Robot"), None);
        let w: mq_protocol::WireSubtitle = serde_json::from_value(serde_json::json!({
            "id": "4", "lang": "eng", "url": "https://subs.test/4.srt",
            "label": "OpenSubtitles · [SRT] · sintel.he.srt",
        }))
        .unwrap();
        let t = track(&w, "SubSense", "subsense", "u".into(), false);
        assert_eq!((t.language.as_str(), t.name.as_str()), ("he", "Hebrew"));
        assert_eq!(t.release, None);
        // A plain label with no file marks stays the addon's words, its forced word still read.
        let plain: mq_protocol::WireSubtitle = serde_json::from_value(serde_json::json!({
            "id": "5", "lang": "eng", "url": "https://subs.test/5.srt", "label": "English (Forced)",
        }))
        .unwrap();
        let t = track(&plain, "Subs", "subs", "u".into(), false);
        assert_eq!(
            (t.language.as_str(), t.name.as_str()),
            ("en", "English (Forced)")
        );
        assert!(t.forced);
        assert_eq!(t.release.as_deref(), Some("English (Forced)"));
    }

    /// A file name's last word wins over the addon's code when it names
    /// another language the core knows and the code's language is named
    /// nowhere before it. Real names from OpenSubtitles v3's answer for
    /// Sintel (tests/fixtures/opensubtitles-sintel.json, 2026-10-23), and
    /// two made up for the English-word and hard-of-hearing guards.
    #[test]
    fn a_file_name_s_language_wins_over_a_wrong_code() {
        let cases = [
            ("eng", "sintel.he.srt", "he"),
            ("eng", "Sintel (2010).eng.srt", "en"),
            ("eng", "sintel_en.srt", "en"),
            ("heb", "sintel-2048-surround.hebrew.srt", "he"),
            ("fin", "sintel_fi_ps.srt", "fi"),
            ("zho", "2010.Sintel.UTF-8.tw.srt", "zh"),
            ("zho", "sintel_utf8.chs.srt", "zh"),
            ("bos", "Sintel.2010.SURROUND.x264-VODO.lat.srt", "bs"),
            ("ukr", "Sintel.ru.srt", "ru"),
            ("srp", "Sintel.2010.1080p-hrv.srt", "hr"),
            (
                "tur",
                "Sintel.4K.UHD.ENG.FLAC.ITA.ENG.Sub.DMRip.1744p.X264_ZMachine-tur.srt",
                "tr",
            ),
            ("eng", "Stephen.Kings.It.srt", "en"),
            ("eng", "Back.to.srt", "en"),
            ("eng", "Life.of.Pi.srt", "en"),
            ("eng", "Ever.So.srt", "en"),
            // Review P3-1: a two-letter code only after a dot.
            ("eng", "sintel_he.srt", "en"),
            ("eng", "Movie.en.hi.srt", "en"),
        ];
        for (lang, file, tag) in cases {
            let body = serde_json::json!({"subtitles": [
                {"id": "1", "lang": lang, "url": "https://subs.test/1.srt", "subtitleFileName": file}
            ]})
            .to_string();
            let w = &decode_subtitles(body.as_bytes()).unwrap().subtitles[0];
            let t = track(w, "Subs", "", "u".into(), false);
            assert_eq!(crate::languages::primary(&t.language), tag, "{file}");
        }
    }

    /// Review P3-8: while the first byte is read through the server the
    /// start says so, its numbers kept, instead of sitting at the last
    /// count's words.
    #[tokio::test(start_paused = true)]
    async fn the_first_read_shows_as_opening() {
        let mut st = State::new(vec![stream(r#"{"url":"http://127.0.0.1:9/a.mkv"}"#)], None);
        st.next = 1;
        begin_start(&mut st, StartStage::Details);
        tokio::time::advance(Duration::from_secs(4)).await;
        let full = Sample {
            stage: StartStage::Buffering,
            peers: 6,
            have: 8_400_000,
            need: 8_400_000,
            rate: 2 << 20,
        };
        show_start(&mut st, full);
        let before = st.snapshot.start.clone().unwrap();
        let snapshot = SharedObservable::new(st.snapshot.clone());
        let state = Mutex::new(st);
        show_opening(&state, &snapshot, 0);
        let start = lock(&state).snapshot.start.clone().unwrap();
        assert_eq!(
            (start.stage, start.caption.as_deref()),
            (StartStage::Opening, Some("Opening the video"))
        );
        assert_eq!(
            (start.have_bytes, start.need_bytes, start.peers),
            (before.have_bytes, before.need_bytes, before.peers)
        );
        assert!(start.progress >= before.progress && start.progress < 1.0);
    }

    /// Review P1-1: a resume lands at its saved share of the file, whatever
    /// rate would size the window; none with the duration unknown, at the
    /// end, or past it.
    #[test]
    fn a_resume_lands_at_its_share_of_the_file() {
        let len: u64 = 2_500_000_000;
        // 40 of 80 minutes is half way; an hour's rate floor says 2/3.
        assert_eq!(resume_offset(2_400_000, 4_800_000, len), Some(len / 2));
        assert_eq!(resume_offset(0, 4_800_000, len), Some(0));
        assert_eq!(resume_offset(1_000, 0, len), None, "duration unknown");
        assert_eq!(resume_offset(4_800_000, 4_800_000, len), None, "the end");
        assert_eq!(resume_offset(u64::MAX, 1, len), None, "an absurd position");
    }

    /// A torrent's fill is the engine's count of what Ready waits on, not
    /// the payload received; it buffers once a peer unchoked or sent.
    #[cfg(feature = "torrent")]
    #[test]
    fn a_torrents_start_is_the_engines_ready_set() {
        let mut stats = mq_engine::TorrentStats {
            peers: 3,
            start_need: 3 << 20,
            start_have: 1 << 20,
            received_bytes: 9 << 20,
            down_bytes_per_s: 5,
            ..Default::default()
        };
        let x = sample(&stats);
        assert_eq!(
            (x.stage, x.peers, x.have, x.need, x.rate),
            (StartStage::Buffering, 3, 1 << 20, 3 << 20, 5)
        );
        stats.received_bytes = 0;
        assert_eq!(sample(&stats).stage, StartStage::Connecting);
        stats.unchoked_ms = Some(1);
        assert_eq!(sample(&stats).stage, StartStage::Buffering);
    }

    /// Start-latency 4.1: a torrent that did not start is not waited on
    /// again from another source in the same view: the second is skipped
    /// at once, with no second 30 s for its details.
    #[cfg(feature = "torrent")]
    #[tokio::test(start_paused = true)]
    async fn a_torrent_that_did_not_start_is_skipped_from_another_source() {
        let ((engine, _dir), silent) = (own_engine().await, silent_tracker());
        let core = Core::temporary("default").unwrap();
        core.set_torrent_engine(engine);
        let dead = dead_torrent(&silent);
        let view = PlaybackView::open(&core, vec![dead.clone(), dead], PlayTarget::default());
        let begun = mq_rt::Instant::now();
        for _ in 0..1200 {
            if view.snapshot().phase == PlaybackPhase::Failed {
                break;
            }
            mq_rt::sleep(Duration::from_millis(100)).await;
        }
        let s = view.snapshot();
        let errors: Vec<&str> = s.attempts.iter().map(|a| a.error.as_str()).collect();
        assert_eq!(
            errors,
            ["No peer sent the torrent's details in time", SAME_TORRENT]
        );
        let took = begun.elapsed();
        assert!(took < METADATA_TIMEOUT + Duration::from_secs(5), "{took:?}");
        assert_eq!(s.start, None, "cleared at the failure");
    }

    /// An HTTP tracker's answer naming `peer` (on IPv6), or no one.
    #[cfg(feature = "torrent")]
    fn announce(peer: Option<std::net::SocketAddr>) -> Vec<u8> {
        let mut body = b"d8:intervali1800e5:peers0:".to_vec();
        if let Some(std::net::SocketAddr::V6(peer)) = peer {
            body.extend(b"6:peers618:");
            body.extend(peer.ip().octets());
            body.extend(peer.port().to_be_bytes());
        }
        body.push(b'e');
        let head = format!(
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            body.len()
        );
        [head.into_bytes(), body].concat()
    }

    /// A tracker on `[::1]` that names no one.
    #[cfg(feature = "torrent")]
    fn silent_tracker() -> super::engine_support::HttpTracker {
        super::engine_support::HttpTracker::start(announce(None), false)
    }

    /// An engine of its own that reaches `[::1]` only, with no DHT.
    #[cfg(feature = "torrent")]
    async fn own_engine() -> (mq_engine::Engine, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap();
        let http = mq_http::HttpClient::new(mq_http::ClientConfig::default()).unwrap();
        let scope = http.torrent_scope(&[std::net::Ipv6Addr::LOCALHOST.into()]);
        let config = mq_engine::EngineConfig {
            discovery: false,
            ..mq_engine::EngineConfig::new(dir.path(), scope)
        };
        (mq_engine::Engine::start(config).await.unwrap(), dir)
    }

    /// A torrent whose one tracker names no one: its details never come.
    #[cfg(feature = "torrent")]
    fn dead_torrent(silent: &super::engine_support::HttpTracker) -> ParsedStream {
        stream(&format!(
            r#"{{"infoHash":"{}","fileIdx":0,"sources":["tracker:{}"]}}"#,
            "d".repeat(40),
            silent.url
        ))
    }

    /// Start-latency 4.1: while the first torrent waits for its details,
    /// the next torrent candidate's come in from its own tracker, so they
    /// are known the moment the first fails; when the view closes, the
    /// torrent no start took is removed.
    #[cfg(feature = "torrent")]
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn the_next_torrents_details_come_while_the_first_waits() {
        let s = super::engine_support::swarm_on(std::net::Ipv6Addr::LOCALHOST.into(), true).await;
        let silent = silent_tracker();
        let tracker =
            super::engine_support::HttpTracker::start(announce(Some(s.seeder_addr)), false);
        let core = Core::temporary("default").unwrap();
        core.set_torrent_engine(s.leecher.clone());
        let dead = dead_torrent(&silent);
        let next = stream(&format!(
            r#"{{"infoHash":"{}","sources":["tracker:{}"]}}"#,
            s.info_hash, tracker.url
        ));
        let mut st = State::new(vec![dead, next], None);
        // The first gets 6 s for its details, then the run's budget is spent.
        st.retry_until = Some(mq_rt::Instant::now() + Duration::from_secs(6));
        let snapshot = SharedObservable::new(st.snapshot.clone());
        let state = Arc::new(Mutex::new(st));
        let target = Arc::new(PlayTarget::default());
        let run = mq_rt::spawn(resolve_next(
            core,
            target,
            Arc::from([]),
            state.clone(),
            snapshot,
            0,
        ));
        // Review P2-2: nothing is asked of the next swarm in the first 3 s.
        mq_rt::sleep(Duration::from_millis(1500)).await;
        assert_eq!(tracker.requests(), 0, "the next torrent was asked at once");
        run.await.unwrap();
        let errors: Vec<String> = lock(&state)
            .snapshot
            .attempts
            .iter()
            .map(|a| a.error.clone())
            .collect();
        assert_eq!(
            errors,
            ["No peer sent the torrent's details in time", RETRY_GAVE_UP]
        );
        assert!(
            tracker.requests() > 0,
            "the next torrent's tracker was asked"
        );
        assert_eq!(
            lock(&state).snapshot.start,
            None,
            "cleared as the budget ran out"
        );
        let known = mq_rt::timeout(
            Duration::from_millis(200),
            s.leecher.add_magnet(&s.info_hash, &[], &[]),
        )
        .await;
        let torrent = known
            .expect("the next torrent's details were not fetched ahead")
            .unwrap();
        lock(&state).closing.cancel();
        for _ in 0..100 {
            if s.leecher.files(torrent).is_err() {
                return;
            }
            mq_rt::sleep(Duration::from_millis(50)).await;
        }
        panic!("the torrent fetched ahead outlived the view");
    }

    /// A tracker on `[::1]` that answers each announce with `peer` after
    /// 1.5 s, counting the announces as they come.
    #[cfg(feature = "torrent")]
    fn slow_tracker(peer: std::net::SocketAddr) -> (String, Arc<Mutex<usize>>) {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind((std::net::Ipv6Addr::LOCALHOST, 0)).unwrap();
        let url = format!("http://{}/announce", listener.local_addr().unwrap());
        let asked = Arc::new(Mutex::new(0));
        let count = asked.clone();
        std::thread::spawn(move || {
            for mut socket in listener.incoming().flatten() {
                let count = count.clone();
                std::thread::spawn(move || {
                    let mut buf = [0u8; 2048];
                    let _ = socket.read(&mut buf);
                    *lock(&count) += 1;
                    std::thread::sleep(Duration::from_millis(1500));
                    let _ = socket.write_all(&announce(Some(peer)));
                });
            }
        });
        (url, asked)
    }

    /// Review P2-3, P3-1: a candidate whose details are being fetched ahead
    /// waits for that fetch instead of asking its swarm again, takes the
    /// torrent (the view's close then leaves it), and drops the entry.
    #[cfg(feature = "torrent")]
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn a_candidates_own_turn_waits_for_its_fetch_ahead() {
        let s = super::engine_support::swarm_on(std::net::Ipv6Addr::LOCALHOST.into(), true).await;
        let (url, asked) = slow_tracker(s.seeder_addr);
        let core = Core::temporary("default").unwrap();
        core.set_torrent_engine(s.leecher.clone());
        let next = stream(&format!(
            r#"{{"infoHash":"{}","sources":["tracker:{url}"]}}"#,
            s.info_hash
        ));
        let mut st = State::new(vec![next], None);
        // As when an earlier candidate waited: its fetch is in flight.
        look_ahead(&core, &s.leecher, &mut st, "an earlier one");
        assert_eq!(st.ahead.len(), 1);
        let snapshot = SharedObservable::new(st.snapshot.clone());
        let state = Arc::new(Mutex::new(st));
        let target = Arc::new(PlayTarget::default());
        let run = mq_rt::spawn(resolve_next(
            core,
            target,
            Arc::from([]),
            state.clone(),
            snapshot,
            0,
        ));
        mq_rt::sleep(Duration::from_millis(1000)).await;
        assert_eq!(*lock(&asked), 1, "its own turn asked the swarm again");
        // Once it plays, the run lives on for the playback's subtitles: Ready
        // is what this waits for, never the run's end.
        let began = mq_rt::Instant::now();
        while lock(&state).snapshot.phase == PlaybackPhase::Resolving
            && began.elapsed() < Duration::from_secs(30)
        {
            mq_rt::sleep(Duration::from_millis(20)).await;
        }
        {
            let s2 = lock(&state);
            assert_eq!(s2.snapshot.phase, PlaybackPhase::Ready, "{:?}", s2.snapshot);
            assert!(s2.ahead.is_empty(), "the taken entry stays");
            s2.closing.cancel();
        }
        run.abort();
        mq_rt::sleep(Duration::from_millis(500)).await;
        let torrent = mq_rt::timeout(
            Duration::from_millis(200),
            s.leecher.add_magnet(&s.info_hash, &[], &[]),
        )
        .await
        .expect("the taken torrent was removed at close")
        .unwrap();
        assert!(s.leecher.files(torrent).is_ok());
    }

    /// Review P2-3: "Try again" gives a torrent that did not start its full
    /// wait again: it is not skipped as one that failed in this run.
    #[cfg(feature = "torrent")]
    #[tokio::test(start_paused = true)]
    async fn try_again_waits_on_a_torrent_that_did_not_start_again() {
        let ((engine, _dir), silent) = (own_engine().await, silent_tracker());
        let core = Core::temporary("default").unwrap();
        core.set_torrent_engine(engine);
        let view = PlaybackView::open(&core, vec![dead_torrent(&silent)], PlayTarget::default());
        let failed = || async {
            for _ in 0..1200 {
                if view.snapshot().phase == PlaybackPhase::Failed {
                    return;
                }
                mq_rt::sleep(Duration::from_millis(100)).await;
            }
            panic!("never failed: {:?}", view.snapshot());
        };
        failed().await;
        view.retry();
        failed().await;
        let errors: Vec<String> = view
            .snapshot()
            .attempts
            .iter()
            .map(|a| a.error.clone())
            .collect();
        assert_eq!(errors, ["No peer sent the torrent's details in time"]);
    }

    /// A torrent whose details are known to `engine` and that no peer
    /// has: the hash.
    #[cfg(feature = "torrent")]
    async fn known_unseeded(engine: &mq_engine::Engine, dir: &std::path::Path) -> String {
        let src = dir.join("src");
        std::fs::create_dir_all(&src).unwrap();
        std::fs::write(src.join("movie.mkv"), vec![7u8; 1 << 20]).unwrap();
        let spawner = mq_engine::librqbit::spawn_utils::BlockingSpawner::new(2);
        let options = mq_engine::librqbit::CreateTorrentOptions {
            name: Some("Movie"),
            trackers: vec![],
            piece_length: Some(256 << 10),
        };
        let created = mq_engine::librqbit::create_torrent(&src, options, &spawner)
            .await
            .unwrap();
        let hash = created.info_hash().as_string();
        engine
            .add_torrent_bytes(created.as_bytes().unwrap().to_vec(), &[])
            .await
            .unwrap();
        hash
    }

    /// Review P2-3: a torrent whose details are known but that sends nothing
    /// by the deadline (`Late`) is skipped from another source too.
    #[cfg(feature = "torrent")]
    #[tokio::test]
    async fn a_torrent_late_at_its_deadline_is_skipped_from_another_source() {
        let (engine, dir) = own_engine().await;
        let hash = known_unseeded(&engine, dir.path()).await;
        let core = Core::temporary("default").unwrap();
        core.set_torrent_engine(engine);
        let known = stream(&format!(r#"{{"infoHash":"{hash}","fileIdx":0}}"#));
        tokio::time::pause();
        let view = PlaybackView::open(&core, vec![known.clone(), known], PlayTarget::default());
        for _ in 0..3000 {
            if view.snapshot().phase == PlaybackPhase::Failed {
                break;
            }
            mq_rt::sleep(Duration::from_millis(100)).await;
        }
        let errors: Vec<String> = view
            .snapshot()
            .attempts
            .iter()
            .map(|a| a.error.clone())
            .collect();
        assert_eq!(
            errors,
            [
                "the swarm did not send the start of the video in time",
                SAME_TORRENT
            ]
        );
    }

    /// A sample in flight when the source fails over lands after the next
    /// source's `try`: the watch no longer owns the play, so it writes
    /// nothing into the new session, and a watch of a closed view or of a
    /// session that stopped gathering owns nothing either.
    #[cfg(feature = "torrent")]
    #[tokio::test]
    async fn a_swarm_sample_that_lands_after_a_failover_writes_nothing() {
        let s = super::engine_support::swarm(true).await;
        let t = (s.leecher)
            .add_magnet(&s.info_hash, &[], &[s.seeder_addr])
            .await
            .unwrap();
        let stats = s.leecher.stats(t).await.unwrap();
        let mut st = State::new(Vec::new(), None);
        st.play = PlaySession::on();
        st.run = 5;
        st.snapshot.attempt = 2;
        st.rate_of = Some((t, 0, 1));
        let state = Mutex::new(st);
        let w = SwarmWatch {
            attempt: 2,
            run: 5,
            torrent: t,
            file: 0,
            len: 1,
        };
        let swarm_events = |state: &Mutex<State>| {
            let session = lock(state).play.report(None).0;
            let swarm = session.timeline.iter().filter(|e| e.e == "swarm");
            (swarm.count(), session.upstream)
        };
        assert!(record_swarm(&state, &w, &stats));
        assert_eq!(swarm_events(&state), (1, Some("unknown".into())));
        // The source fails over: the run moves on, the source is released,
        // and the next source is tried; the old sample then lands.
        {
            let mut g = lock(&state);
            g.run += 1;
            release_all(&mut g);
            g.play.tried(1, "http", None);
        }
        assert!(!record_swarm(&state, &w, &stats));
        assert_eq!(
            swarm_events(&state),
            (1, None),
            "no swarm event after the new source's try, and no bytes"
        );
        assert_eq!(
            lock(&state)
                .play
                .report(None)
                .0
                .timeline
                .last()
                .map(|e| e.e.as_str()),
            Some("try")
        );
        // Each of the ways to lose it.
        let mut g = lock(&state);
        g.run = 5;
        g.rate_of = Some((t, 0, 1));
        assert!(watch_owns(&g, &w));
        g.closed = true;
        assert!(!watch_owns(&g, &w));
        g.closed = false;
        g.snapshot.attempt = 3;
        assert!(!watch_owns(&g, &w), "another source adopted");
        g.snapshot.attempt = 2;
        g.play = PlaySession::off();
        assert!(!watch_owns(&g, &w), "reports are off");
    }

    /// A torrent whole on disk needs no peer: its report says nothing of a
    /// swarm and has no `upstream`, so a decode failure is not blamed on one.
    #[cfg(feature = "torrent")]
    #[tokio::test]
    async fn a_torrent_whole_on_disk_says_nothing_of_a_swarm() {
        let s = super::engine_support::swarm(true).await;
        let t = (s.leecher)
            .add_magnet(&s.info_hash, &[], &[s.seeder_addr])
            .await
            .unwrap();
        let movie = (s.leecher.files(t).unwrap().iter())
            .position(|f| f.path.ends_with("movie.mkv"))
            .unwrap();
        let len = s.movie.len() as u64;
        // Whole before the view opens.
        let engine = s.leecher.clone();
        let download = engine.download(t, movie).await.unwrap();
        let begun = mq_rt::Instant::now();
        while engine.held_ahead(t, movie, 0).await < len && begun.elapsed().as_secs() < 30 {
            mq_rt::sleep(Duration::from_millis(100)).await;
        }
        assert!(engine.held_ahead(t, movie, 0).await >= len, "not whole");
        let core = Core::temporary("default").unwrap();
        core.set_torrent_engine(s.leecher.clone());
        let torrent = stream(&format!(
            r#"{{"infoHash":"{}","fileIdx":{movie}}}"#,
            s.info_hash
        ));
        let view = PlaybackView::open(&core, vec![torrent], PlayTarget::default());
        lock(&view.state).play = PlaySession::on();
        let begun = mq_rt::Instant::now();
        while view.snapshot().phase != PlaybackPhase::Ready && begun.elapsed().as_secs() < 30 {
            mq_rt::sleep(Duration::from_millis(50)).await;
        }
        assert_eq!(view.snapshot().phase, PlaybackPhase::Ready);
        // Past two reads of the watch.
        mq_rt::sleep(SWARM_EVERY * 2 + Duration::from_millis(500)).await;
        let session = lock(&view.state).play.report(None).0;
        let swarm = session.timeline.iter().filter(|e| e.e == "swarm").count();
        assert_eq!((swarm, session.upstream.clone()), (0, None), "{session:?}");
        drop(download);
    }

    /// The report's failure words of a play's first `n` unopened sources, read
    /// while a last source (a service that never answers) keeps the play, and
    /// so its report's attempts, from ending.
    #[cfg(feature = "torrent")]
    async fn failures_of_first(
        core: &Core,
        first: Vec<ParsedStream>,
        n: usize,
    ) -> (PlaybackView, Vec<Option<String>>) {
        let held = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        core.set_debrid_origin(&format!("http://{}", held.local_addr().unwrap()));
        core.set_debrid_keys(&[(StoreId::RealDebrid, "rd".into())]);
        mq_rt::spawn(async move {
            let mut kept = Vec::new();
            while let Ok((socket, _)) = held.accept().await {
                kept.push(socket);
            }
        });
        let last = stream(&format!(
            r#"{{"infoHash":"{}","fileIdx":0}}"#,
            "e".repeat(40)
        ));
        let mut sources = first;
        sources.push(last);
        let view = PlaybackView::open(core, sources, PlayTarget::default());
        // Before the resolve runs (this test's one thread).
        lock(&view.state).play = PlaySession::on();
        let begun = mq_rt::Instant::now();
        while lock(&view.state).report_attempts.len() < n && begun.elapsed().as_secs() < 80 {
            mq_rt::sleep(Duration::from_millis(100)).await;
        }
        let failures = (lock(&view.state).report_attempts.iter())
            .map(|a| a.failure.clone())
            .collect();
        (view, failures)
    }

    /// A torrent start that failed says where it died in the report: a magnet
    /// whose details never came, or details and no peer (with the swarm's
    /// own word in the timeline). Nothing but a closed word.
    #[cfg(feature = "torrent")]
    #[tokio::test]
    async fn a_torrent_that_did_not_start_says_where_in_the_report() {
        tokio::time::pause();
        let ((engine, _dir), silent) = (own_engine().await, silent_tracker());
        let core = Core::temporary("default").unwrap();
        core.set_torrent_engine(engine);
        let (_view, failures) = failures_of_first(&core, vec![dead_torrent(&silent)], 1).await;
        assert_eq!(failures, [Some("noDetails".to_owned())]);

        let (engine, dir) = own_engine().await;
        let hash = known_unseeded(&engine, dir.path()).await;
        let core = Core::temporary("default").unwrap();
        core.set_torrent_engine(engine);
        let known = stream(&format!(r#"{{"infoHash":"{hash}","fileIdx":0}}"#));
        // The same torrent again, skipped, says so in a word of its own.
        let (view, failures) = failures_of_first(&core, vec![known.clone(), known], 2).await;
        assert_eq!(
            failures,
            [Some("noPeers".to_owned()), Some("same".to_owned())]
        );
        let session = lock(&view.state).play.report(None).0;
        let swarm: Vec<_> = (session.timeline.iter())
            .filter(|e| e.e == "swarm")
            .map(|e| e.w.as_deref())
            .collect();
        assert_eq!(swarm, [Some("noPeers")]);
    }

    /// A torrent start that ends before its swarm is asked says which step:
    /// the engine not starting or a file choice failing (the add failing and
    /// the others are in `an_instant_stage_is_written_for_the_current_run_only`).
    #[cfg(feature = "torrent")]
    #[tokio::test]
    async fn a_torrent_start_that_ends_at_once_says_which_step() {
        tokio::time::pause();
        // An engine that cannot start: its folder is a file.
        let core = Core::temporary("default").unwrap();
        std::fs::remove_dir_all(core.torrent_dir()).ok();
        std::fs::write(core.torrent_dir(), b"x").unwrap();
        let dead = stream(&format!(
            r#"{{"infoHash":"{}","fileIdx":0}}"#,
            "d".repeat(40)
        ));
        let (_view, failures) = failures_of_first(&core, vec![dead], 1).await;
        assert_eq!(failures, [Some("engine".to_owned())], "engine start");
        // A file choice that fails: details known, no such file.
        let (engine, dir) = own_engine().await;
        let hash = known_unseeded(&engine, dir.path()).await;
        let core = Core::temporary("default").unwrap();
        core.set_torrent_engine(engine);
        let missing = stream(&format!(r#"{{"infoHash":"{hash}","fileIdx":99}}"#));
        let (_view, failures) = failures_of_first(&core, vec![missing], 1).await;
        assert_eq!(failures, [Some("engine".to_owned())], "file choice");
    }

    /// The steps that cannot be driven here (an add the engine refuses, a
    /// library that fails its read, a torrent gone between its add and its
    /// claim) write their word through the one place, for the current run
    /// only.
    #[cfg(feature = "torrent")]
    #[test]
    fn an_instant_stage_is_written_for_the_current_run_only() {
        let state = Mutex::new(State::new(Vec::new(), None));
        let run = lock(&state).run;
        for word in ["engine", "refused", "claim"] {
            lock(&state).open_stage = None;
            stage_at(&state, run, word);
            assert_eq!(lock(&state).open_stage, Some(word));
            lock(&state).open_stage = None;
            stage_at(&state, run + 1, word);
            assert_eq!(lock(&state).open_stage, None, "{word}: another run's");
        }
    }

    /// Review P2-3: a start that ends late or stalled marks its swarm as not
    /// started in this view; a Ready, a wrong file or an error does not.
    #[test]
    fn late_and_stalled_starts_are_swarms_that_did_not_start() {
        assert!(not_started(&Started::<()>::Late { unchoked: true }));
        assert!(not_started(&Started::<()>::Stalled { nothing: false }));
        assert!(!not_started(&Started::Ready(())));
        assert!(!not_started(&Started::<()>::Wrong(
            "another episode".into()
        )));
    }

    /// A start that failed with its details known says where it died, in the
    /// engine's own terms: held by us, peers but no unchoke, an unchoke and
    /// then too little, no peer at all.
    #[cfg(feature = "torrent")]
    #[test]
    fn a_start_that_died_says_where() {
        let stats = |peers, unchoked_ms, paused, stopped_for_space| mq_engine::TorrentStats {
            peers,
            unchoked_ms,
            paused,
            stopped_for_space,
            ..Default::default()
        };
        let said = |s, short| stage_word(&s, false, short);
        assert_eq!(said(stats(0, None, false, false), false), "noPeers");
        assert_eq!(said(stats(4, None, false, false), false), "noUnchoke");
        assert_eq!(said(stats(4, Some(900), false, false), false), "stalled");
        assert_eq!(said(stats(0, Some(900), false, false), false), "stalled");
        assert_eq!(said(stats(0, None, true, false), false), "held");
        assert_eq!(said(stats(4, None, false, true), false), "held");
        assert_eq!(said(stats(4, None, false, false), true), "held");
        // A peer that connected during the start and left again, with no
        // unchoke, is no "no peers".
        let left = stats(0, None, false, false);
        assert_eq!(stage_word(&left, true, false), "noUnchoke");
        assert_eq!(stage_word(&left, false, false), "noPeers");
        // Our own stop wins over what the start saw only while it holds.
        assert_eq!(stage_word(&left, true, true), "held");
        // The swarm sample a report carries: peers, rate, and our own stop.
        assert_eq!(swarm_sample(&stats(3, None, false, false)), (3, 0, false));
        assert_eq!(swarm_sample(&stats(3, None, true, false)), (3, 0, true));
        assert_eq!(swarm_sample(&stats(3, None, false, true)), (3, 0, true));
    }

    /// A torrent that plays reports its swarm as a link does its bytes: the
    /// session has `upstream` and a peers word, so a stall or a drop of a
    /// silent swarm is told from our own stop.
    #[cfg(feature = "torrent")]
    #[tokio::test]
    async fn a_torrent_play_reports_its_swarm() {
        // A file past the window: not whole on disk at its start.
        let s = super::engine_support::swarm_big(64 << 20, 1 << 20).await;
        let t = (s.leecher)
            .add_magnet(&s.info_hash, &[], &[s.seeder_addr])
            .await
            .unwrap();
        let movie = (s.leecher.files(t).unwrap().iter())
            .position(|f| f.path.ends_with("movie.mkv"))
            .unwrap();
        let core = Core::temporary("default").unwrap();
        core.set_torrent_engine(s.leecher.clone());
        let torrent = stream(&format!(
            r#"{{"infoHash":"{}","fileIdx":{movie}}}"#,
            s.info_hash
        ));
        let view = PlaybackView::open(&core, vec![torrent], PlayTarget::default());
        // Before the resolve runs (this test's one thread).
        lock(&view.state).play = PlaySession::on();
        let begun = mq_rt::Instant::now();
        let mut swarm = Vec::new();
        while swarm.is_empty() && begun.elapsed().as_secs() < 30 {
            mq_rt::sleep(Duration::from_millis(50)).await;
            let session = lock(&view.state).play.report(None).0;
            swarm = (session.timeline.iter())
                .filter(|e| e.e == "swarm")
                .map(|e| e.w.clone())
                .collect();
        }
        assert_eq!(view.snapshot().phase, PlaybackPhase::Ready);
        assert_eq!(swarm, [Some("fewPeers".to_owned())]);
        let session = lock(&view.state).play.report(None).0;
        assert!(session.upstream.is_some(), "{session:?}");
    }

    /// Review P3-10: one torrent is one hash however the addon spells it.
    #[cfg(feature = "torrent")]
    #[test]
    fn a_hash_reads_the_same_in_base32_and_hex() {
        let hex = "c12fe1c06bba254a9dc9f519b335aa7c1367a88a";
        let base32 = "YEX6DQDLXISUVHOJ6UM3GNNKPQJWPKEK";
        assert_eq!(torrent_id(base32), hex);
        assert_eq!(torrent_id(&hex.to_uppercase()), hex);
        assert_eq!(torrent_id(" not a hash "), "not a hash");
    }

    /// Review P2-3: a start's tick from a run the view moved on from, or one
    /// that lands after Ready, never touches the start shown.
    #[cfg(feature = "torrent")]
    #[test]
    fn a_late_or_stale_tick_never_shows_a_start() {
        let mut st = State::new(vec![stream(r#"{"url":"http://127.0.0.1:9/a.mkv"}"#)], None);
        st.next = 1;
        begin_start(&mut st, StartStage::Details);
        st.run = 2;
        let shown = st.snapshot.start.clone();
        let snapshot = SharedObservable::new(st.snapshot.clone());
        let state = Mutex::new(st);
        let buffering = Sample {
            stage: StartStage::Buffering,
            peers: 5,
            have: 1 << 20,
            need: 2 << 20,
            rate: 1 << 20,
        };
        publish_start((&state, &snapshot, 1), buffering);
        assert_eq!(lock(&state).snapshot.start, shown, "a stale run");
        lock(&state).snapshot.phase = PlaybackPhase::Ready;
        publish_start((&state, &snapshot, 2), buffering);
        assert_eq!(lock(&state).snapshot.start, shown, "after Ready");
    }

    // A version whose sources are all spent moves on, whatever the reason.

    /// A host that answers by path: `/ok*` plays, `/503*` and `/404*` refuse,
    /// `/hang*` never answers, `/slow*` is a 404 after a while; anything else
    /// is a 404.
    async fn host(bind: &str, name: &str) -> String {
        let listener = tokio::net::TcpListener::bind(bind).await.unwrap();
        let port = listener.local_addr().unwrap().port();
        mq_rt::spawn(async move {
            while let Ok((mut socket, _)) = listener.accept().await {
                mq_rt::spawn(async move {
                    use tokio::io::{AsyncReadExt, AsyncWriteExt};
                    let mut buf = [0u8; 4096];
                    let n = socket.read(&mut buf).await.unwrap_or(0);
                    let head = String::from_utf8_lossy(&buf[..n]).into_owned();
                    let path = head.split(' ').nth(1).unwrap_or("");
                    if path.starts_with("/slow") {
                        mq_rt::sleep(Duration::from_millis(100)).await;
                    }
                    let status = match path {
                        p if p.starts_with("/hang") => return std::future::pending().await,
                        p if p.starts_with("/ok") => {
                            "206 Partial Content\r\nContent-Range: bytes 0-0/10\r\nContent-Length: 1"
                        }
                        p if p.starts_with("/503") => {
                            "503 Service Unavailable\r\nContent-Length: 0"
                        }
                        _ => "404 Not Found\r\nContent-Length: 0",
                    };
                    let body = if status.starts_with("206") { "M" } else { "" };
                    let reply = format!("HTTP/1.1 {status}\r\nConnection: close\r\n\r\n{body}");
                    let _ = socket.write_all(reply.as_bytes()).await;
                });
            }
        });
        format!("http://{name}:{port}")
    }

    async fn local() -> String {
        host("127.0.0.1:0", "127.0.0.1").await
    }

    const DEAD: &str = "http://127.0.0.1:9";

    /// A link of its own release (a group of letters first: the parser reads
    /// no group in `G1`, and rows without one fold into one version), listed
    /// by the addon at `addon`.
    fn listed(res: &str, group: u32, url: &str, addon: &str) -> ParsedStream {
        let mut s = stream(&format!(
            r#"{{"title":"Movie.2020.{res}.WEB-DL.x264-GRP{group}","url":"{url}"}}"#
        ));
        s.addon_url = Some(format!("{addon}/manifest.json").parse().unwrap());
        s
    }

    /// Rows of `base`, one per path, all 1080p.
    fn rows_on(base: &str, paths: impl IntoIterator<Item = String>) -> Vec<ParsedStream> {
        (paths.into_iter().zip(0..))
            .map(|(path, i)| listed("1080p", i, &format!("{base}/{path}"), base))
            .collect()
    }

    struct Picked {
        view: PlaybackView,
        /// The Versions view the pick reads; gone with it.
        _versions: crate::views::versions::VersionsView,
        keys: Vec<String>,
    }

    /// A play of row `picked` of `rows`, in the ranking's order; row 0 is
    /// the recommendation.
    async fn play_row(core: &Core, rows: Vec<ParsedStream>, picked: usize) -> Picked {
        let versions =
            crate::views::versions::VersionsView::open(core, crate::views::versions::film_params());
        while !versions.snapshot().done {
            mq_rt::sleep(Duration::from_millis(10)).await;
        }
        let rows: Vec<_> = (rows.into_iter())
            .map(|r| crate::views::versions::rank_for_tests(vec![r]).remove(0))
            .collect();
        let keys: Vec<String> = rows.iter().map(|r| r.stream.key.clone()).collect();
        versions.rows_for_tests(rows);
        versions.recommend_first_for_tests();
        let view = PlaybackView::open_picked(
            core,
            versions.pick(&keys[picked]),
            PlayTarget::default(),
            &[Format::Hls],
        );
        Picked {
            view,
            _versions: versions,
            keys,
        }
    }

    async fn when(
        view: &PlaybackView,
        what: &str,
        met: impl Fn(&PlaybackSnapshot) -> bool,
    ) -> PlaybackSnapshot {
        for _ in 0..3000 {
            let s = view.snapshot();
            if met(&s) {
                return s;
            }
            mq_rt::sleep(Duration::from_millis(10)).await;
        }
        panic!("never {what}: {:?}", view.snapshot());
    }

    async fn ended(view: &PlaybackView) -> PlaybackSnapshot {
        when(view, "over", |s| s.phase != PlaybackPhase::Resolving).await
    }

    fn tried(s: &PlaybackSnapshot, key: &str) -> bool {
        s.attempts.iter().any(|a| a.key == key)
    }

    #[tokio::test]
    async fn a_refused_link_moves_to_the_next_version() {
        let core = Core::temporary("default").unwrap();
        let base = local().await;
        let rows = rows_on(&base, ["404".into(), "ok".into()]);
        let p = play_row(&core, rows, 0).await;
        let s = ended(&p.view).await;
        assert_eq!(s.phase, PlaybackPhase::Ready, "{s:?}");
        assert_eq!(s.key.as_ref(), Some(&p.keys[1]));
        let moved = s.moved.unwrap();
        assert!(moved.ends_with("did not start here"), "{moved}");
    }

    #[tokio::test]
    async fn a_hand_pick_that_did_not_open_gets_the_offer() {
        let core = Core::temporary("default").unwrap();
        let base = local().await;
        let rows = rows_on(&base, ["ok".into(), "404".into()]);
        let p = play_row(&core, rows, 1).await;
        let s = ended(&p.view).await;
        assert_eq!(s.phase, PlaybackPhase::Failed, "{s:?}");
        assert_eq!(s.offer.map(|o| o.key).as_ref(), Some(&p.keys[0]));
    }

    #[tokio::test]
    async fn offline_shows_the_card_with_no_move() {
        let core = Core::temporary("default").unwrap();
        core.downloads().set_link(crate::downloads::Link {
            offline: true,
            ..Default::default()
        });
        let base = local().await;
        let rows = rows_on(&base, ["404".into(), "ok".into()]);
        let p = play_row(&core, rows, 0).await;
        let s = ended(&p.view).await;
        assert_eq!(s.phase, PlaybackPhase::Failed, "{s:?}");
        assert_eq!(s.empty, Some(EmptyKind::Unreachable));
        assert!(!tried(&s, &p.keys[1]), "{:?}", s.attempts);
    }

    /// The failed link refuses; its addon and the next version's link and
    /// addon answer nothing at all.
    #[tokio::test]
    async fn a_network_that_answers_nothing_gives_the_card() {
        let core = Core::temporary("default").unwrap();
        let hang = local().await;
        let rows = vec![
            listed("1080p", 1, &format!("{DEAD}/a"), &format!("{hang}/hang")),
            listed(
                "720p",
                2,
                &format!("{hang}/hang.mkv"),
                &format!("{hang}/hang"),
            ),
        ];
        let p = play_row(&core, rows, 0).await;
        when(&p.view, "a first failure", |s| !s.attempts.is_empty()).await;
        let begun = mq_rt::Instant::now();
        let s = ended(&p.view).await;
        let took = begun.elapsed();
        assert_eq!(s.phase, PlaybackPhase::Failed, "{s:?}");
        assert_eq!(s.empty, Some(EmptyKind::Unreachable));
        assert!(!tried(&s, &p.keys[1]), "{:?}", s.attempts);
        assert!((4..8).contains(&took.as_secs()), "{took:?}");
    }

    /// The next version is asked through its addon: its answer is a network.
    #[tokio::test]
    async fn a_dead_link_moves_on_when_the_next_addon_answers() {
        let core = Core::temporary("default").unwrap();
        let base = local().await;
        let rows = vec![
            listed("1080p", 1, &format!("{DEAD}/a"), DEAD),
            listed("720p", 2, &format!("{DEAD}/b"), &base),
        ];
        let p = play_row(&core, rows, 0).await;
        let s = ended(&p.view).await;
        assert!(tried(&s, &p.keys[1]), "{:?}", s.attempts);
    }

    /// A dead link and addon, then a torrent whose addon is `addon`: whether
    /// the view moved on to it.
    #[cfg(feature = "torrent")]
    async fn moves_on_to_a_torrent(addon: &str) -> bool {
        let core = Core::temporary("default").unwrap();
        let (engine, _dir) = own_engine().await;
        core.set_torrent_engine(engine);
        let trackers: Vec<String> = (1..4)
            .map(|n| format!(r#""tracker:{DEAD}/announce{n}""#))
            .collect();
        let mut torrent = stream(&format!(
            r#"{{"title":"Movie.2020.720p.WEB-DL.x264-SWARM","infoHash":"{}","fileIdx":0,"sources":[{}]}}"#,
            "e".repeat(40),
            trackers.join(",")
        ));
        torrent.addon_url = Some(addon.parse().unwrap());
        let rows = vec![listed("1080p", 1, &format!("{DEAD}/a"), DEAD), torrent];
        let p = play_row(&core, rows, 0).await;
        for _ in 0..3000 {
            let moved = lock(&p.view.state).tried.contains(&p.keys[1]);
            if moved || p.view.snapshot().phase == PlaybackPhase::Failed {
                return moved;
            }
            mq_rt::sleep(Duration::from_millis(10)).await;
        }
        false
    }

    #[cfg(feature = "torrent")]
    #[tokio::test]
    async fn a_dead_link_moves_on_to_a_torrent_with_dead_trackers() {
        let base = local().await;
        assert!(moves_on_to_a_torrent(&format!("{base}/manifest.json")).await);
    }

    #[cfg(feature = "torrent")]
    #[tokio::test]
    async fn a_dead_link_moves_on_to_a_torrent_with_nothing_to_ask() {
        assert!(moves_on_to_a_torrent("mq-plugin:show").await);
    }

    #[tokio::test]
    async fn eleven_fast_refusals_stop_at_ten_moves() {
        let core = Core::temporary("default").unwrap();
        let base = local().await;
        let rows = rows_on(&base, (0..12).map(|n| format!("404-{n}")));
        let p = play_row(&core, rows, 0).await;
        let s = ended(&p.view).await;
        assert_eq!(s.phase, PlaybackPhase::Failed, "{s:?}");
        assert_eq!(s.attempts.len(), 11, "{:?}", s.attempts);
        // "Try again" has ten moves of its own.
        p.view.retry();
        let s = ended(&p.view).await;
        assert_eq!(s.attempts.len(), 11, "{:?}", s.attempts);
    }

    /// The source playing as attempt `n` is dropped by its host after it
    /// played `played_ms`.
    async fn drop_attempt(view: &PlaybackView, n: u64, played_ms: u64) {
        when(view, "ready", |s| {
            s.phase == PlaybackPhase::Ready && s.attempt == n
        })
        .await;
        // The first report is where it starts.
        for at in (0..=played_ms / 5_000).map(|i| 600_000 + i * 5_000) {
            view.report_progress(at, 3_600_000, false);
        }
        view.fail_over(None, Some("http"), Some(404), "gone");
    }

    #[tokio::test]
    async fn eleven_short_plays_stop_at_ten_moves() {
        let core = Core::temporary("default").unwrap();
        let base = local().await;
        let rows = rows_on(&base, (0..12).map(|n| format!("ok-{n}")));
        let p = play_row(&core, rows, 0).await;
        for n in 1..=11 {
            drop_attempt(&p.view, n, 5_000).await;
        }
        let s = ended(&p.view).await;
        assert_eq!(s.phase, PlaybackPhase::Failed, "{s:?}");
        assert_eq!(s.attempts.len(), 11, "{:?}", s.attempts);
    }

    #[tokio::test]
    async fn thirty_seconds_of_play_give_ten_moves_again() {
        let core = Core::temporary("default").unwrap();
        let base = local().await;
        let rows = rows_on(&base, (0..24).map(|n| format!("ok-{n}")));
        let p = play_row(&core, rows, 0).await;
        for n in 1..=21 {
            drop_attempt(&p.view, n, if n == 11 { 35_000 } else { 5_000 }).await;
        }
        let s = ended(&p.view).await;
        assert_eq!(s.phase, PlaybackPhase::Failed, "{s:?}");
        assert_eq!(s.attempts.len(), 21, "{:?}", s.attempts);
    }

    /// The web player's 5 s report goes on after its source failed: it is no
    /// play of what is tried next.
    #[tokio::test]
    async fn reports_of_a_failed_source_give_no_moves_back() {
        let core = Core::temporary("default").unwrap();
        let base = local().await;
        let slow = (1..14).map(|n| format!("slow-{n}"));
        let rows = rows_on(&base, std::iter::once("ok".to_owned()).chain(slow));
        let p = play_row(&core, rows, 0).await;
        drop_attempt(&p.view, 1, 35_000).await;
        let s = when(&p.view, "over", |s| {
            p.view.report_progress(635_000, 3_600_000, false);
            s.phase == PlaybackPhase::Failed
        })
        .await;
        assert_eq!(s.attempts.len(), 11, "{:?}", s.attempts);
    }

    /// The row after the drop, when the first row's host gave a 503 and the
    /// second played `played_ms`: the first host's other row, or the last.
    async fn after_a_play_of(played_ms: u64) -> usize {
        let core = Core::temporary("default").unwrap();
        let busy = local().await;
        let second = host("127.0.0.1:0", "localhost").await;
        let third = host("[::1]:0", "[::1]").await;
        let rows = vec![
            listed("1080p", 1, &format!("{busy}/503"), &busy),
            listed("1080p", 2, &format!("{second}/ok"), &second),
            listed("720p", 3, &format!("{busy}/ok"), &busy),
            listed("480p", 4, &format!("{third}/ok"), &third),
        ];
        let p = play_row(&core, rows, 0).await;
        drop_attempt(&p.view, 1, played_ms).await;
        let s = when(&p.view, "on the next", |s| s.attempt == 2).await;
        p.keys
            .iter()
            .position(|k| Some(k) == s.key.as_ref())
            .unwrap()
    }

    #[tokio::test]
    async fn a_busy_host_is_asked_again_after_thirty_seconds_of_play() {
        assert_eq!(after_a_play_of(5_000).await, 3);
        assert_eq!(after_a_play_of(35_000).await, 2);
    }

    /// A version that was refused "did not start", whatever played before it.
    #[tokio::test]
    async fn what_is_tried_after_a_play_has_not_played() {
        let core = Core::temporary("default").unwrap();
        let base = local().await;
        let p = play_row(&core, rows_on(&base, ["ok-a".into(), "404".into()]), 0).await;
        drop_attempt(&p.view, 1, 35_000).await;
        let s = ended(&p.view).await;
        assert_eq!(s.phase, PlaybackPhase::Failed, "{s:?}");
        assert!(!lock(&p.view.state).progressed);
    }

    /// Nor has what "Try again" tries, when the run ended with no move.
    #[tokio::test]
    async fn after_try_again_nothing_has_played() {
        let core = Core::temporary("default").unwrap();
        let base = local().await;
        let p = play_row(&core, rows_on(&base, ["ok-a".into(), "ok-b".into()]), 0).await;
        core.downloads().set_link(crate::downloads::Link {
            offline: true,
            ..Default::default()
        });
        drop_attempt(&p.view, 1, 35_000).await;
        let s = ended(&p.view).await;
        assert_eq!(s.phase, PlaybackPhase::Failed, "{s:?}");
        p.view.retry();
        assert!(!lock(&p.view.state).progressed);
    }

    #[tokio::test]
    async fn two_dead_hosts_leave_the_sound_version() {
        let core = Core::temporary("default").unwrap();
        let first = local().await;
        let second = host("127.0.0.1:0", "localhost").await;
        let sound = host("[::1]:0", "[::1]").await;
        let dead = |base: &str, n: u32| listed("1080p", n, &format!("{base}/503-{n}"), base);
        let mut rows: Vec<_> = (0..6).map(|n| dead(&first, n)).collect();
        rows.extend((6..12).map(|n| dead(&second, n)));
        rows.push(listed("480p", 99, &format!("{sound}/ok"), &sound));
        let p = play_row(&core, rows, 0).await;
        let s = ended(&p.view).await;
        assert_eq!(s.phase, PlaybackPhase::Ready, "{s:?}");
        assert_eq!(s.key.as_ref(), Some(&p.keys[12]));
        assert_eq!(s.attempts.len(), 2, "{:?}", s.attempts);
    }

    /// A 404 is the link's own: its host's next row is not passed over.
    #[tokio::test]
    async fn a_404_says_nothing_of_its_host() {
        let core = Core::temporary("default").unwrap();
        let base = local().await;
        let other = host("127.0.0.1:0", "localhost").await;
        let rows = vec![
            listed("1080p", 1, &format!("{base}/404"), &base),
            listed("720p", 2, &format!("{base}/ok"), &base),
            listed("480p", 3, &format!("{other}/ok"), &other),
        ];
        let p = play_row(&core, rows, 0).await;
        let s = ended(&p.view).await;
        assert_eq!(s.key.as_ref(), Some(&p.keys[1]), "{s:?}");
    }

    #[tokio::test]
    async fn a_source_that_failed_after_play_says_stopped_loading() {
        let core = Core::temporary("default").unwrap();
        let base = local().await;
        let rows = rows_on(&base, ["ok-a".into(), "ok-b".into()]);
        let p = play_row(&core, rows, 0).await;
        drop_attempt(&p.view, 1, 35_000).await;
        let s = when(&p.view, "on the next", |s| s.attempt == 2).await;
        let moved = s.moved.unwrap();
        assert!(moved.ends_with(STALLED), "{moved}");
    }

    /// In the last part of a file too, where a new play would begin anew.
    #[tokio::test]
    async fn a_5xx_after_play_resumes_on_the_next_version() {
        for from in [600_000, 3_400_000] {
            let core = Core::temporary("default").unwrap();
            let base = local().await;
            let rows = rows_on(&base, ["ok-a".into(), "ok-b".into()]);
            let p = play_row(&core, rows, 0).await;
            when(&p.view, "ready", |s| s.phase == PlaybackPhase::Ready).await;
            for at in [from, from + 5_000, from + 10_000] {
                p.view.report_progress(at, 3_600_000, false);
            }
            p.view.fail_over(None, Some("http"), Some(503), "busy");
            let s = when(&p.view, "on the next", |s| s.attempt == 2).await;
            assert_eq!(s.key.as_ref(), Some(&p.keys[1]));
            assert_eq!(s.resume_ms, Some(from + 10_000));
        }
    }
}

#[cfg(all(test, feature = "torrent"))]
#[path = "../../../mq-engine/tests/support/mod.rs"]
#[allow(dead_code)]
mod engine_support;

#[cfg(test)]
mod auto_subtitle_tests {
    use super::*;

    fn track(url: &str, lang: &str) -> SubtitleTrack {
        SubtitleTrack::new(url.into(), lang, None, "Subs", None)
    }

    #[test]
    fn the_track_turned_on_at_start() {
        let tracks = [
            track("tr1", "tur"),
            track("tr2", "tur"),
            track("en1", "eng"),
            track("br1", "pob"),
        ];
        let tags = |l: &[&str]| -> Vec<String> { l.iter().map(|s| s.to_string()).collect() };
        let pick = |remembered: Option<&str>, explicit: &[&str], audio: &[&str]| {
            auto_subtitle(remembered, &tags(explicit), &tags(audio), &tracks)
        };
        // (remembered, profile languages, audio) -> the track turned on.
        type Case<'a> = (
            Option<&'a str>,
            &'a [&'a str],
            &'a [&'a str],
            Option<&'a str>,
        );
        let table: &[Case] = &[
            (None, &[], &[], None),
            (None, &[], &["en"], None),
            (None, &["tr"], &[], Some("tr1")),
            (None, &["tr"], &["en"], Some("tr1")),
            (None, &["tr"], &["tr"], None),
            (None, &["en"], &["en"], None),
            (None, &["tr", "en"], &["en"], Some("tr1")),
            (None, &["en", "tr"], &["en"], Some("tr1")),
            (None, &["tr", "en"], &["tr"], Some("en1")),
            (None, &["de", "en"], &["ja"], Some("en1")),
            (None, &["pt"], &["en"], Some("br1")),
            (None, &["de"], &["en"], None),
            (Some(OFF), &["tr"], &["en"], None),
            (Some("en"), &["tr"], &["tr"], Some("en1")),
            (Some("en"), &[], &[], Some("en1")),
        ];
        for (remembered, explicit, audio, expected) in table {
            assert_eq!(
                pick(*remembered, explicit, audio).as_deref(),
                *expected,
                "{remembered:?} {explicit:?} {audio:?}"
            );
        }
    }

    /// A profile with no subtitle languages (it skipped the subtitles step)
    /// still starts with subtitles in the device's language, unless the
    /// audio is in it (the iPhone, 2026-10-26: English and German listed,
    /// none turned on).
    #[test]
    fn no_subtitle_languages_fall_back_to_the_devices() {
        let tracks = [
            track("tr1", "tur"),
            track("en1", "eng"),
            track("de1", "ger"),
        ];
        let tags = |l: &[&str]| -> Vec<String> { l.iter().map(|s| s.to_string()).collect() };
        let start = |set: &[&str], device: Option<&str>, audio: &[&str]| {
            auto_subtitle(
                None,
                &subtitle_wants(&tags(set), device),
                &tags(audio),
                &tracks,
            )
        };
        // An English device: English audio has none, as the onboarding rule.
        assert_eq!(start(&[], Some("en"), &["en"]), None);
        // An English device, German audio: English subtitles.
        assert_eq!(start(&[], Some("en"), &["de"]).as_deref(), Some("en1"));
        // A Turkish device, English audio: Turkish.
        assert_eq!(start(&[], Some("tr"), &["en"]).as_deref(), Some("tr1"));
        // A Turkish device, Turkish audio: none, never English behind it.
        assert_eq!(start(&[], Some("tr"), &["tr"]), None);
        // The profile's own languages win over the device's.
        assert_eq!(start(&["de"], Some("tr"), &["en"]).as_deref(), Some("de1"));
        // Read as the core's tags; no device, no language.
        assert_eq!(subtitle_wants(&[], Some("tur")), ["tr"]);
        assert!(subtitle_wants(&[], None).is_empty());
    }

    /// Review of feat/subtitle-best P2-3: a forced track is never turned
    /// on, even as its language's only one, and a plain regional track
    /// wins over a forced one of the exact tag.
    #[test]
    fn a_forced_track_is_never_turned_on() {
        let forced = |url: &str, lang: &str| SubtitleTrack {
            forced: true,
            ..track(url, lang)
        };
        let tags = |l: &[&str]| -> Vec<String> { l.iter().map(|s| s.to_string()).collect() };
        let only_forced = [forced("trf", "tur"), track("en1", "eng")];
        assert_eq!(auto_subtitle(None, &tags(&["tr"]), &[], &only_forced), None);
        assert_eq!(auto_subtitle(Some("tr"), &[], &[], &only_forced), None);
        let regional = [forced("ptf", "por"), track("br1", "pob")];
        assert_eq!(
            auto_subtitle(None, &tags(&["pt"]), &[], &regional).as_deref(),
            Some("br1")
        );
    }
}

#[cfg(test)]
mod auto_second_subtitle_tests {
    use super::*;

    fn track(url: &str, lang: &str) -> SubtitleTrack {
        SubtitleTrack::new(url.into(), lang, None, "Subs", None)
    }

    /// Plans/dual-subtitles.md 3.2, the table row for row: the profile's
    /// second line, the spoken language and the first line in effect.
    #[test]
    fn the_second_line() {
        let tracks = [
            track("tr1", "tur"),
            track("en1", "eng"),
            track("en2", "eng"),
            track("de1", "ger"),
            track("br1", "pob"),
        ];
        let none = HashSet::new();
        let pick = |wanted: Option<&str>, spoken: Option<&str>, first: Option<&str>| {
            auto_second_subtitle(wanted, spoken, first, &tracks, &none)
        };
        // (secondSubtitle, spoken, first line) -> the second line.
        type Case<'a> = (
            Option<&'a str>,
            Option<&'a str>,
            Option<&'a str>,
            Option<&'a str>,
        );
        let table: &[Case] = &[
            (None, Some("en"), Some("tr"), None),
            (Some(AUDIO), Some("en"), Some("tr"), Some("en1")),
            (Some(AUDIO), None, Some("tr"), None),
            (Some(AUDIO), Some("tr"), None, Some("tr1")),
            (Some(AUDIO), Some("en"), Some("en"), None),
            (Some("de"), Some("en"), Some("tr"), Some("de1")),
            (Some("pt"), Some("en"), Some("tr"), Some("br1")),
            // A first line in English (the region does not count) leaves no English second.
            (Some(AUDIO), Some("en"), Some("en-GB"), None),
            // A first line of no known language never matches.
            (Some(AUDIO), Some("en"), Some("und"), Some("en1")),
            // A language with no track: none.
            (Some("ja"), Some("en"), Some("tr"), None),
        ];
        for (wanted, spoken, first, expected) in table {
            assert_eq!(
                pick(*wanted, *spoken, *first).as_deref(),
                *expected,
                "{wanted:?} {spoken:?} {first:?}"
            );
        }
    }

    /// A forced track never, nor one already tried: the next of the
    /// language takes its place.
    #[test]
    fn a_forced_or_tried_track_is_passed_over() {
        let forced = SubtitleTrack {
            forced: true,
            ..track("enf", "eng")
        };
        let tracks = [forced, track("en1", "eng"), track("en2", "eng")];
        let tried: HashSet<String> = ["en1".to_owned()].into();
        assert_eq!(
            auto_second_subtitle(Some("en"), None, Some("tr"), &tracks, &tried).as_deref(),
            Some("en2")
        );
        let all: HashSet<String> = ["en1".to_owned(), "en2".to_owned()].into();
        assert_eq!(
            auto_second_subtitle(Some("en"), None, Some("tr"), &tracks, &all),
            None
        );
    }
}

#[cfg(test)]
mod subtitle_order_tests {
    use super::*;

    /// One OpenSubtitles v3 or SubSense row as it arrives.
    fn row(addon: &str, n: usize, file: &str, fps: Option<u32>, m: &str) -> SubtitleTrack {
        let mut json = serde_json::json!({
            "id": n.to_string(),
            "url": format!("https://subs.example/{n}"),
            "lang": "eng",
            "m": m,
            "subtitleFileName": file,
        });
        if let Some(fps) = fps {
            json["fpsMilli"] = fps.into();
        }
        let w: mq_protocol::WireSubtitle = serde_json::from_value(json).unwrap();
        track(&w, addon, addon, format!("u{n}"), false)
    }

    fn ordered(playing: &str, fps: f32, rows: Vec<(usize, SubtitleTrack)>) -> Vec<String> {
        let mut s = State::new(Vec::new(), None);
        s.playing = OwnedPlaying {
            fps: Some(fps),
            ..OwnedPlaying::of(&mq_relparse::parse(playing))
        };
        for (position, t) in rows {
            s.order.insert(t.url.clone(), (position, s.order.len()));
            s.snapshot.subtitles.push(t);
        }
        reorder(&mut s, &["en".to_owned()]);
        s.snapshot.subtitles.iter().map(|t| t.url.clone()).collect()
    }

    const V3: &str = OPENSUBTITLES;

    /// Plans/2026-12-18-subtitle-menu-versions-panel.md 2.5: a file made for
    /// a release of the playing one's source family says so (WEB-DL and
    /// WEBRip are one, BluRay and BDRip another); HDTV and an unstated
    /// source say nothing.
    #[test]
    fn a_subtitle_of_the_same_source_family_says_so() {
        let same = |playing: &str, file: &str| {
            let mut s = State::new(Vec::new(), None);
            s.playing = OwnedPlaying::of(&mq_relparse::parse(playing));
            s.snapshot.subtitles.push(row(V3, 1, file, None, "h"));
            reorder(&mut s, &["en".to_owned()]);
            s.snapshot.subtitles[0].same_source
        };
        let web = "Film.2020.1080p.WEB-DL.x264-FLUX";
        assert_eq!(
            same(web, "Film.2020.720p.WEBRip.x264-OTHER.srt"),
            Some(SourceFamily::Web)
        );
        let disc = "Film.2020.1080p.BluRay.x264-GRP";
        assert_eq!(
            same(disc, "Film.2020.720p.BDRip.x264-OTHER.srt"),
            Some(SourceFamily::Disc)
        );
        assert_eq!(same(web, "Film.2020.720p.BluRay.x264-OTHER.srt"), None);
        let tv = "Film.2020.720p.HDTV.x264-GRP";
        assert_eq!(same(tv, "Film.2020.720p.HDTV.x264-OTHER.srt"), None);
        assert_eq!(
            same("Film.2020.1080p.x264-GRP", "Film.2020.1080p.x264-OTHER.srt"),
            None
        );
        assert_eq!(same(web, "Film.2020.srt"), None);
    }

    /// OpenSubtitles marks a forced file in its name, not in the flag: the
    /// word counts on its own, not inside another.
    #[test]
    fn a_forced_file_name_marks_the_track_forced() {
        let named = row(V3, 1, "Film.2020.1080p.WEB-DL-FLUX.forced.srt", None, "h");
        assert!(named.forced);
        assert!(!row(V3, 2, "Forcedly.2020.1080p.WEB-DL-FLUX.srt", None, "h").forced);
        // A film called "Forced Vengeance": the word is its title's, in
        // every file's name; the addon's flag still counts.
        let w: mq_protocol::WireSubtitle = serde_json::from_value(serde_json::json!({
            "id": "3", "url": "https://subs.example/3", "lang": "eng",
            "subtitleFileName": "Forced.Vengeance.1982.1080p.BluRay.x264-GRP.srt",
        }))
        .unwrap();
        assert!(!track(&w, V3, V3, "u3".into(), true).forced);
        assert!(track(&w, V3, V3, "u3".into(), false).forced);
        let flagged = mq_protocol::WireSubtitle { forced: true, ..w };
        assert!(track(&flagged, V3, V3, "u3".into(), true).forced);
    }

    /// Review of feat/subtitle-best P2-1: the built-in source marks the
    /// hard of hearing on its row, not in the release text; that row still
    /// follows a plain one that matches as well.
    #[test]
    fn a_built_in_row_for_the_hard_of_hearing_follows_a_plain_one() {
        let built_in = |altid: u32, hearing_impaired: bool| {
            let row = mq_turkcealtyazi::Row {
                altid,
                path: format!("/sub/{altid}/x.html"),
                lang: mq_turkcealtyazi::Lang::Turkish,
                kind: mq_turkcealtyazi::Kind::Movie { discs: 1 },
                release: "Film.2020.1080p.WEB-DL-OTHER".into(),
                source: None,
                fps: None,
                downloads: 0,
                translator: None,
                hearing_impaired,
            };
            let label = row.release.clone();
            let url = format!("u{altid}");
            built_in_track(
                url,
                format!("turkcealtyazi:{altid}"),
                mq_turkcealtyazi::Track { row, label },
            )
        };
        let mut s = State::new(Vec::new(), None);
        s.playing = OwnedPlaying::of(&mq_relparse::parse("Film.2020.1080p.WEB-DL-FLUX"));
        for t in [built_in(1, true), built_in(2, false)] {
            s.order.insert(t.url.clone(), (1, s.order.len()));
            s.snapshot.subtitles.push(t);
        }
        reorder(&mut s, &["tr".to_owned()]);
        let urls: Vec<&str> = s
            .snapshot
            .subtitles
            .iter()
            .map(|t| t.url.as_str())
            .collect();
        assert_eq!(urls, ["u2", "u1"]);
    }

    /// Plans/research/subtitle-pick.md 5, case A: Inception, v3 only, a
    /// 23.976 BluRay playing. Today a 25 fps CAM led; now the 30 fps rip
    /// (NTSC keeps film time) leads the 23.976 TS, and both lead the 25 fps
    /// captures, which keep the addon's order.
    #[test]
    fn inception_from_v3_puts_film_rates_before_pal_captures() {
        let rows = vec![
            (
                1,
                row(V3, 0, "Inception.2010.CAM.Xvid-LKRG.srt", Some(25000), "i"),
            ),
            (
                1,
                row(
                    V3,
                    1,
                    "Inception.2010.TS.V2.XVID.FEEL-FREE.srt",
                    Some(25000),
                    "i",
                ),
            ),
            (1, row(V3, 2, "Inception.TS.XviD-KiK.srt", Some(23976), "i")),
            (
                1,
                row(
                    V3,
                    3,
                    "Inception.2010.480p.TS.XviD-ViSiON.srt",
                    Some(25000),
                    "i",
                ),
            ),
            (
                1,
                row(
                    V3,
                    4,
                    "Inception.2010.XviD-Ripped By IndrashekharC.srt",
                    Some(30000),
                    "i",
                ),
            ),
        ];
        let order = ordered("Inception.2010.1080p.BluRay.x264-SPARKS.mkv", 23.976, rows);
        assert_eq!(order, ["u4", "u2", "u0", "u1", "u3"]);
    }

    /// Case B: SubSense's BluRay row (no rate) leads every v3 row.
    #[test]
    fn inception_with_subsense_puts_the_bluray_row_first() {
        let rows = vec![
            (1, row(V3, 2, "Inception.TS.XviD-KiK.srt", Some(23976), "i")),
            (
                1,
                row(
                    V3,
                    4,
                    "Inception.2010.XviD-Ripped By IndrashekharC.srt",
                    Some(30000),
                    "i",
                ),
            ),
            (
                2,
                row(
                    "com.subsense",
                    9,
                    "Inception.2010.1080p.BluRay.DTS.x264-CtrlHD.srt",
                    None,
                    "",
                ),
            ),
        ];
        let order = ordered("Inception.2010.1080p.BluRay.x264-SPARKS.mkv", 23.976, rows);
        assert_eq!(order[0], "u9");
    }

    /// Case C: Sintel's VODO 2K release. Today the row naming VODO, 10.5 s
    /// late, led; now the hash rows lead, the one at the playing rate first.
    /// A hash mark from another addon counts for nothing.
    #[test]
    fn sintel_vodo_puts_the_hash_rows_first() {
        let rows = vec![
            (1, row(V3, 0, "", Some(24000), "h")),
            (1, row(V3, 1, "sintel.srt", None, "h")),
            (1, row(V3, 2, "Sintel (2010).srt", None, "i")),
            (1, row(V3, 3, "Sintel.2010.Xvid-VODO.srt", Some(24000), "i")),
            (2, row("other.addon", 4, "Sintel.2010.srt", None, "h")),
        ];
        let order = ordered("Sintel.2010.2K.SURROUND.x264-VODO.mp4", 24.0, rows);
        assert_eq!(order, ["u0", "u1", "u3", "u2", "u4"]);
    }

    /// What the picker shows: "Matches this file" for a trusted hash, "Made
    /// for 25 fps" only on a PAL conflict; a forced row and a CD2 row never
    /// lead their language.
    #[test]
    fn the_flags_the_picker_shows_and_the_rows_that_never_lead() {
        // The addon's own forced flag, read through `track`.
        let forced: mq_protocol::WireSubtitle = serde_json::from_value(serde_json::json!({
            "id": "5", "url": "https://subs.example/5", "lang": "eng", "m": "h",
            "forced": true, "fpsMilli": 23976,
            "subtitleFileName": "Inception.2010.1080p.BluRay.x264-SPARKS.forced.srt",
        }))
        .unwrap();
        let forced = track(&forced, V3, V3, "u5".into(), false);
        let rows = vec![
            (1, forced),
            (
                1,
                row(
                    V3,
                    6,
                    "Inception.2010.1080p.BluRay.x264-SPARKS.CD2.srt",
                    Some(23976),
                    "i",
                ),
            ),
            (
                1,
                row(V3, 7, "Inception.2010.CAM.Xvid-LKRG.srt", Some(25000), "i"),
            ),
            (
                1,
                row(
                    V3,
                    8,
                    "Inception.2010.1080p.BluRay.x264-OTHER.srt",
                    Some(23976),
                    "h",
                ),
            ),
        ];
        let mut s = State::new(Vec::new(), None);
        s.playing = OwnedPlaying {
            fps: Some(23.976),
            ..OwnedPlaying::of(&mq_relparse::parse(
                "Inception.2010.1080p.BluRay.x264-SPARKS.mkv",
            ))
        };
        for (position, t) in rows {
            s.order.insert(t.url.clone(), (position, s.order.len()));
            s.snapshot.subtitles.push(t);
        }
        reorder(&mut s, &["en".to_owned()]);
        let urls: Vec<&str> = s
            .snapshot
            .subtitles
            .iter()
            .map(|t| t.url.as_str())
            .collect();
        assert_eq!(urls, ["u8", "u7", "u6", "u5"]);
        let of = |url: &str| s.snapshot.subtitles.iter().find(|t| t.url == url).unwrap();
        assert!(of("u8").hash_match && of("u8").made_for_fps.is_none());
        assert_eq!(of("u7").made_for_fps, Some(25.0));
        let wire = serde_json::to_value(of("u7")).unwrap();
        assert_eq!(wire["hashMatch"], false);
        assert_eq!(wire["madeForFps"], 25.0);
    }

    #[test]
    fn a_picked_language_goes_first_once() {
        let first = |list: &[&str], tag: &str| {
            let list: Vec<String> = list.iter().map(|s| s.to_string()).collect();
            picked_first(&list, tag)
        };
        let list = |l: &[&str]| Some(l.iter().map(|s| s.to_string()).collect::<Vec<_>>());
        assert_eq!(first(&[], "tr"), list(&["tr"]));
        assert_eq!(first(&["en"], "tr"), list(&["tr", "en"]));
        assert_eq!(first(&["en", "tr"], "tr"), list(&["tr", "en"]));
        // Every spelling of the language gives way to its tag.
        assert_eq!(first(&["eng", "tur", "tr"], "tr"), list(&["tr", "eng"]));
        // A region is its own entry, kept as picked.
        assert_eq!(first(&["pt", "en"], "pt-BR"), list(&["pt-BR", "pt", "en"]));
        assert_eq!(first(&["pt-BR", "en"], "pt"), list(&["pt", "pt-BR", "en"]));
        // First already, or no language: nothing to write.
        assert_eq!(first(&["tr", "en"], "tr"), None);
        assert_eq!(first(&["tr"], "und"), None);
        assert_eq!(first(&["tr"], "xx"), None);
    }

    /// The audio the start subtitle is chosen against is the track the
    /// players start: the first wanted language the file has (the original
    /// over a French default), else the default; the release's languages
    /// when the file names none.
    #[test]
    fn the_start_audio_is_the_wanted_track_the_file_has() {
        let tags = |v: &[&str]| v.iter().map(|t| (*t).to_owned()).collect::<Vec<_>>();
        let probed = |audio: &[&str], tracks: &[&str]| Probed {
            audio: tags(audio),
            tracks: tags(tracks),
            ..Probed::default()
        };
        let multi = super::tests::stream(
            r#"{"url":"http://a/x.mkv","title":"Show.S01E01.MULTi.FRENCH.1080p.WEB\nMulti Audio / 🇫🇷"}"#,
        );
        let plain =
            super::tests::stream(r#"{"url":"http://a/x.mkv","title":"Show.S01E01.1080p.WEB"}"#);
        let french_first = probed(&["fr"], &["fr", "en"]);
        assert_eq!(
            audio_of(french_first.clone(), &multi, &tags(&["en"])),
            ["en"]
        );
        assert_eq!(
            audio_of(french_first.clone(), &multi, &tags(&["de"])),
            ["fr"]
        );
        assert_eq!(audio_of(french_first, &multi, &[]), ["fr"]);
        // A regional tag counts with its language.
        assert_eq!(
            audio_of(probed(&["pt-BR"], &["pt-BR"]), &plain, &tags(&["pt"])),
            ["pt"]
        );
        // Nothing read from the file: the release's languages.
        assert_eq!(audio_of(Probed::default(), &multi, &tags(&["en"])), ["fr"]);
        assert_eq!(audio_of(Probed::default(), &multi, &tags(&["fr"])), ["fr"]);
        assert!(audio_of(Probed::default(), &plain, &tags(&["en"])).is_empty());
    }
}
