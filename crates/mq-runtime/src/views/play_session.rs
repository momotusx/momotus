//! What a play's reports say about how it went (plans/telemetry-v2-2026-12-13.md
//! 2.1, 2.3): a timeline of transitions with whole-second offsets, counters,
//! buckets and the chain of sources tried. Every word is from
//! `mq_reports::WORDS` or `EVENTS`; nothing is gathered while reports are
//! off or in Incognito, and a turn of the switch starts it over.

use mq_reports::{Event, Link, MAX_CHAIN, MAX_EVENTS, Session};
use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

/// The window `upstream` is measured over, and how often it is marked.
const WINDOW: Duration = Duration::from_secs(30);
const MARK_EVERY: Duration = Duration::from_secs(10);
/// A source's swarm word changes are noted at most this often, and this many
/// times.
const SWARM_SPACING: Duration = Duration::from_secs(60);
const SWARM_MAX: u8 = 6;

#[derive(Debug)]
pub(crate) struct PlaySession {
    /// The capture generation the view opened under (0: none). A view that
    /// saw the switch turn gathers and sends nothing more: what it played
    /// while reports were off is never in a report.
    generation: u64,
    /// Where the generation is read: the switch's (a test's own).
    current: fn() -> u64,
    opened: mq_rt::Instant,
    timeline: VecDeque<Event>,
    chain: Vec<Link>,
    /// The chain's link of the source tried last; none past `MAX_CHAIN`.
    link: Option<usize>,
    stalls: u16,
    stalled_ms: u64,
    stall_since: Option<mq_rt::Instant>,
    reopens: u16,
    recovered: u16,
    moves: u16,
    startup_ms: Option<u64>,
    /// The next `played` mark, in minutes played.
    next_mark: u64,
    /// Played time across every source of the view, and the playing
    /// source's own count when last heard (it starts over with a source).
    played_total: u64,
    source_played: u64,
    duration_ms: Option<u64>,
    /// The source's received bytes (a link's, the server's counter; a
    /// torrent's, read from the engine) and marks of
    /// it over the last `WINDOW`, for `upstream`.
    bytes: Option<Arc<AtomicU64>>,
    marks: VecDeque<(mq_rt::Instant, u64)>,
    /// The word of the torrent's swarm last noted.
    swarm: Option<&'static str>,
    /// When it was noted, and how many swarm words this source has had.
    swarm_at: Option<mq_rt::Instant>,
    swarm_noted: u8,
    /// The torrent's received bytes at its first sample: what came in during
    /// the start is not the playback's rate.
    base: Option<u64>,
    /// The app's last `env`, in words.
    buffer: Option<&'static str>,
    memory: Option<&'static str>,
    trim: Option<String>,
    network: Option<String>,
}

/// What the app's player saw, sent with its progress, stall and failure
/// commands (plans/telemetry-v2-2026-12-13.md 2.2).
#[derive(Debug, Default, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppTelemetry {
    /// The snapshot's `attempt` the events came from: another one's are dropped.
    pub attempt: Option<u64>,
    #[serde(default)]
    pub events: Vec<AppEvent>,
    pub env: Option<AppEnv>,
}

#[derive(Debug, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppEvent {
    /// How long ago, capped at 10 minutes.
    pub age_ms: u64,
    pub e: String,
    pub n: Option<u16>,
    pub w: Option<String>,
    pub s: Option<u16>,
}

#[derive(Debug, Default, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppEnv {
    pub buffer_ms: Option<u64>,
    pub mem_avail_mb: Option<u64>,
    pub trim: Option<String>,
    pub network: Option<String>,
}

/// The oldest app event taken.
const MAX_AGE_MS: u64 = 600_000;

impl Default for PlaySession {
    fn default() -> Self {
        Self {
            generation: crate::reports::capture_generation(),
            current: crate::reports::capture_generation,
            opened: mq_rt::Instant::now(),
            timeline: VecDeque::new(),
            chain: Vec::new(),
            link: None,
            stalls: 0,
            stalled_ms: 0,
            stall_since: None,
            reopens: 0,
            recovered: 0,
            moves: 0,
            startup_ms: None,
            next_mark: 5,
            played_total: 0,
            source_played: 0,
            duration_ms: None,
            bytes: None,
            marks: VecDeque::new(),
            swarm: None,
            swarm_at: None,
            swarm_noted: 0,
            base: None,
            buffer: None,
            memory: None,
            trim: None,
            network: None,
        }
    }
}

impl PlaySession {
    /// One that gathers whatever the switch says (tests share the process's).
    #[cfg(test)]
    pub(crate) fn on() -> Self {
        Self {
            generation: 1,
            current: || 1,
            ..Self::default()
        }
    }

    /// One that gathers nothing, as with reports off.
    #[cfg(all(test, feature = "torrent"))]
    pub(crate) fn off() -> Self {
        Self {
            generation: 0,
            ..Self::default()
        }
    }

    /// Whether to gather now: reports on, no Incognito, and the switch has
    /// not turned since the view opened.
    pub(crate) fn live(&self) -> bool {
        self.generation != 0 && (self.current)() == self.generation
    }

    fn at(&self) -> u32 {
        u32::try_from(self.opened.elapsed().as_secs()).unwrap_or(u32::MAX)
    }

    /// One event: `e` from `EVENTS`, `w` from `WORDS`.
    pub(crate) fn note(&mut self, e: &str, n: Option<u16>, w: Option<&str>, s: Option<u16>) {
        if !self.live() {
            return;
        }
        if self.timeline.len() == MAX_EVENTS {
            self.timeline.pop_front();
        }
        self.timeline.push_back(Event {
            t: self.at(),
            e: e.to_owned(),
            n,
            w: w.map(str::to_owned),
            s,
        });
    }

    /// A source is tried: a new link at the end of the chain.
    pub(crate) fn tried(&mut self, idx: usize, class: &str, store: Option<&str>) {
        // What belonged to the source before it ends here: its stall, its
        // bytes and its duration.
        self.stall(false);
        self.counting(None);
        self.swarm = None;
        self.swarm_at = None;
        self.swarm_noted = 0;
        self.duration_ms = None;
        self.note("try", u16::try_from(idx).ok(), Some(class), None);
        self.link = None;
        if self.live() && self.chain.len() < MAX_CHAIN {
            self.link = Some(self.chain.len());
            self.chain.push(Link {
                class: Some(class.to_owned()),
                store: store.map(str::to_owned),
                outcome: None,
                reopens: 0,
            });
        }
    }

    fn current_link(&mut self) -> Option<&mut Link> {
        self.chain.get_mut(self.link?)
    }

    /// What became of the source tried last.
    pub(crate) fn outcome(&mut self, outcome: &str) {
        if let Some(link) = self.current_link() {
            link.outcome = Some(outcome.to_owned());
        }
    }

    /// The source tried last was left (`failed`, `stalled`): its playing
    /// is over, though how its reopens ended stays.
    pub(crate) fn source_left(&mut self, outcome: &str) {
        if let Some(link) = self.current_link()
            && matches!(link.outcome.as_deref(), None | Some("played"))
        {
            link.outcome = Some(outcome.to_owned());
        }
    }

    /// Another source starts its own played count (a reopen keeps its).
    pub(crate) fn new_source(&mut self) {
        self.source_played = 0;
    }

    /// The playing file's duration as the player says it.
    pub(crate) fn duration(&mut self, ms: u64) {
        self.duration_ms = (ms > 0).then_some(ms);
    }

    /// The playing file's duration, when its player said one.
    pub(crate) fn duration_ms(&self) -> Option<u64> {
        self.duration_ms
    }

    /// The playing source plays on: the play's first picture (once), and
    /// the source's link says `played` (once each).
    pub(crate) fn plays(&mut self) {
        if !self.live() {
            return;
        }
        if self.startup_ms.is_none() {
            self.startup_ms = Some(self.opened.elapsed().as_millis() as u64);
            self.note("firstPlay", None, None, None);
        }
        if let Some(link) = self.current_link()
            && link.outcome.is_none()
        {
            link.outcome = Some("played".to_owned());
        }
    }

    /// The playing source's played time (`played_ms`, which starts over
    /// with each source) into the view's, and a `played` mark every 5
    /// minutes of it.
    pub(crate) fn played(&mut self, played_ms: u64) {
        let step = played_ms.saturating_sub(self.source_played);
        self.source_played = played_ms;
        self.played_total += step;
        let minutes = self.played_total / 60_000;
        if minutes >= self.next_mark {
            self.next_mark = minutes - minutes % 5 + 5;
            self.note("played", None, Some(played_words(self.played_total)), None);
        }
    }

    pub(crate) fn stall(&mut self, on: bool) {
        match (on, self.stall_since) {
            (true, None) => {
                self.stall_since = Some(mq_rt::Instant::now());
                self.stalls = self.stalls.saturating_add(1);
                self.note("stall", None, None, None);
            }
            (false, Some(since)) => {
                self.stall_since = None;
                let ms = since.elapsed().as_millis() as u64;
                self.stalled_ms += ms;
                self.note("stallEnd", None, Some(span_words(ms)), None);
            }
            _ => {}
        }
    }

    pub(crate) fn reopen(&mut self, tries: u8) {
        self.reopens = self.reopens.saturating_add(1);
        if let Some(link) = self.current_link() {
            link.reopens = link.reopens.saturating_add(1);
        }
        self.note("reopen", Some(u16::from(tries)), None, None);
    }

    pub(crate) fn reopen_ended(&mut self, played_on: bool) {
        if played_on {
            self.recovered = self.recovered.saturating_add(1);
        }
        let word = if played_on {
            "recovered"
        } else {
            "unrecovered"
        };
        self.note(word, None, None, None);
        self.outcome(word);
    }

    pub(crate) fn moved(&mut self, why: &str) {
        self.moves = self.moves.saturating_add(1);
        self.note("move", None, Some(why), None);
    }

    /// The app's events, in time order among the core's, and its `env`.
    /// Only `app` events, none from before the view opened or older than
    /// `MAX_AGE_MS`.
    pub(crate) fn app(&mut self, telemetry: AppTelemetry) {
        if !self.live() {
            return;
        }
        let now_ms = self.opened.elapsed().as_millis() as u64;
        for event in telemetry.events {
            let age = event.age_ms;
            if age > MAX_AGE_MS
                || age > now_ms
                || !event.e.starts_with("app")
                || !mq_reports::EVENTS.contains(&event.e.as_str())
            {
                continue;
            }
            let t = u32::try_from(now_ms.saturating_sub(age) / 1000).unwrap_or(u32::MAX);
            let at = self
                .timeline
                .iter()
                .rposition(|e| e.t <= t)
                .map_or(0, |i| i + 1);
            self.timeline.insert(
                at,
                Event {
                    t,
                    e: event.e,
                    n: event.n,
                    w: event.w,
                    s: event.s,
                },
            );
            if self.timeline.len() > MAX_EVENTS {
                self.timeline.pop_front();
            }
        }
        if let Some(env) = telemetry.env {
            self.buffer = env.buffer_ms.map(buffer_words).or(self.buffer);
            self.memory = env.mem_avail_mb.map(memory_words).or(self.memory);
            self.trim = env.trim.or(self.trim.take());
            self.network = env.network.or(self.network.take());
        }
    }

    /// The playing torrent's swarm now: its peers as a word, or `held` when
    /// our own pause or space stop has it, so a silent swarm is told from our
    /// own stop. A source's first word is noted at once; a change after it at
    /// most once a `SWARM_SPACING` and `SWARM_MAX` times (a change to
    /// `noPeers` is also noted past the cap), so a swarm at a bucket edge
    /// cannot push the rest of the timeline out of it.
    #[cfg_attr(not(feature = "torrent"), allow(dead_code))]
    pub(crate) fn swarm(&mut self, peers: usize, held: bool) {
        let word = swarm_word(peers, held);
        if self.swarm == Some(word) {
            return;
        }
        let spaced = self.swarm_at.is_none_or(|at| at.elapsed() >= SWARM_SPACING);
        // Past the cap the one word that matters most still gets through,
        // as often as the spacing lets it: an empty swarm.
        let room = self.swarm_noted < SWARM_MAX || word == "noPeers";
        if self.swarm.is_some() && !(spaced && room) {
            return;
        }
        self.swarm = Some(word);
        self.swarm_at = Some(mq_rt::Instant::now());
        self.swarm_noted += 1;
        self.note("swarm", None, Some(word), None);
    }

    /// The playing link's received-bytes counter (none for others).
    pub(crate) fn counting(&mut self, bytes: Option<Arc<AtomicU64>>) {
        self.bytes = bytes;
        self.base = None;
        self.marks.clear();
    }

    /// A torrent's received bytes now, as the engine counts them since its
    /// file was chosen. The first is the baseline: the start's own download
    /// is not the playback's rate. Taken with the sample that read it, on the
    /// one clock.
    #[cfg_attr(not(feature = "torrent"), allow(dead_code))]
    pub(crate) fn received(&mut self, total: u64) {
        let base = *self.base.get_or_insert(total);
        self.push_mark(mq_rt::Instant::now(), total.saturating_sub(base));
    }

    /// A mark of the counter, at most every `MARK_EVERY`.
    pub(crate) fn mark(&mut self) {
        let Some(bytes) = &self.bytes else { return };
        let now = mq_rt::Instant::now();
        if self
            .marks
            .back()
            .is_some_and(|(at, _)| now.saturating_duration_since(*at) < MARK_EVERY)
        {
            return;
        }
        self.push_mark(now, bytes.load(Ordering::Relaxed));
    }

    /// A mark, and the marks older than the window dropped (the oldest kept
    /// inside it stays).
    fn push_mark(&mut self, now: mq_rt::Instant, value: u64) {
        self.marks.push_back((now, value));
        while self.marks.len() > 1
            && self
                .marks
                .get(1)
                .is_some_and(|(at, _)| now.saturating_duration_since(*at) >= WINDOW)
        {
            self.marks.pop_front();
        }
    }

    /// The source's rate over the last window, bytes a second: from the
    /// oldest mark inside it, else (marks stop while it stalls) since the
    /// newest mark; none with under `MARK_EVERY` to measure. A link's total
    /// is its live counter; a torrent's is its newest mark, measured to
    /// that mark's own time.
    fn rate(&self) -> Option<u64> {
        let (total, end) = match (&self.bytes, self.base, self.marks.back()) {
            (Some(bytes), ..) => (bytes.load(Ordering::Relaxed), mq_rt::Instant::now()),
            (None, Some(_), Some(&(at, total))) => (total, at),
            _ => return None,
        };
        let window = (WINDOW + MARK_EVERY).as_millis() as u64;
        let age = |at: &mq_rt::Instant| end.saturating_duration_since(*at).as_millis() as u64;
        let (at, then) = (self.marks.iter())
            .find(|(at, _)| age(at) <= window)
            .or(self.marks.back())?;
        let ms = age(at);
        (ms >= MARK_EVERY.as_millis() as u64).then(|| total.saturating_sub(*then) * 1000 / ms)
    }

    /// The session as a report carries it, with the generation it was
    /// gathered under (0: the report is not sent).
    pub(crate) fn report(&mut self, needs: Option<u64>) -> (Session, u64) {
        if !self.live() {
            return (Session::default(), 0);
        }
        let stalled_ms = self.stalled_ms
            + self
                .stall_since
                .map_or(0, |since| since.elapsed().as_millis() as u64);
        let session = Session {
            played: Some(played_words(self.played_total).to_owned()),
            startup: self.startup_ms.map(|ms| startup_words(ms).to_owned()),
            stalls: self.stalls,
            stalled_for: (self.stalls > 0).then(|| span_words(stalled_ms).to_owned()),
            reopens: self.reopens,
            recovered: self.recovered,
            moves: self.moves,
            upstream: (self.bytes.is_some() || self.base.is_some())
                .then(|| self.rate().map_or("unknown", rate_words).to_owned()),
            needs: needs.map(|rate| rate_words(rate).to_owned()),
            buffer: self.buffer.map(str::to_owned),
            memory: self.memory.map(str::to_owned),
            trim: self.trim.clone(),
            network: self.network.clone(),
            chain: self.chain.clone(),
            timeline: self.timeline.iter().cloned().collect(),
        };
        (session, self.generation)
    }
}

#[cfg_attr(not(feature = "torrent"), allow(dead_code))]
fn swarm_word(peers: usize, held: bool) -> &'static str {
    match (held, peers) {
        (true, _) => "held",
        (_, 0) => "noPeers",
        (_, 1..=4) => "fewPeers",
        (_, 5..=19) => "somePeers",
        _ => "manyPeers",
    }
}

/// A rate in bytes a second, as its Mbit/s bucket.
pub(crate) fn rate_words(bytes_per_s: u64) -> &'static str {
    match bytes_per_s * 8 / 1_000_000 {
        0 => "under1",
        1..=2 => "m1to3",
        3..=5 => "m3to6",
        6..=11 => "m6to12",
        _ => "over12",
    }
}

fn buffer_words(ms: u64) -> &'static str {
    match ms / 1000 {
        0..=1 => "under2s",
        2..=9 => "s2to10",
        10..=29 => "s10to30",
        _ => "over30s",
    }
}

fn memory_words(mb: u64) -> &'static str {
    match mb {
        0..=255 => "under256",
        256..=511 => "m256to512",
        512..=1023 => "m512to1g",
        _ => "over1g",
    }
}

fn played_words(ms: u64) -> &'static str {
    match ms / 60_000 {
        0 => "under1m",
        1..=4 => "m1to5",
        5..=19 => "m5to20",
        20..=59 => "m20to60",
        _ => "over60m",
    }
}

fn startup_words(ms: u64) -> &'static str {
    match ms / 1000 {
        0..=1 => "under2s",
        2..=4 => "s2to5",
        5..=14 => "s5to15",
        _ => "over15s",
    }
}

fn span_words(ms: u64) -> &'static str {
    match ms / 1000 {
        0..=1 => "under2s",
        2..=7 => "s2to8",
        8..=14 => "s8to15",
        15..=29 => "s15to30",
        _ => "over30s",
    }
}

/// A source's class in the report's words.
pub(crate) fn class_word(source: &mq_protocol::Source) -> &'static str {
    match source {
        mq_protocol::Source::Http { .. } => "http",
        mq_protocol::Source::Torrent { .. } => "torrent",
        mq_protocol::Source::ClientResolve(_) => "debrid",
        _ => "other",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_word_it_writes_is_listed() {
        for ms in [0, 61_000, 400_000, 1_500_000, 4_000_000] {
            assert!(mq_reports::WORDS.contains(&played_words(ms)));
        }
        for ms in [0, 3_000, 9_000, 20_000, 40_000] {
            assert!(mq_reports::WORDS.contains(&span_words(ms)));
            assert!(mq_reports::WORDS.contains(&startup_words(ms)));
        }
        for rate in [0, 200_000, 500_000, 1_000_000, 2_000_000] {
            assert!(mq_reports::WORDS.contains(&rate_words(rate)));
        }
        for e in [
            "try",
            "firstPlay",
            "played",
            "stall",
            "stallEnd",
            "reopen",
            "recovered",
            "unrecovered",
            "move",
            "swarm",
        ] {
            assert!(mq_reports::EVENTS.contains(&e), "{e}");
        }
        for (peers, held) in [(0, false), (2, false), (9, false), (30, false), (2, true)] {
            assert!(mq_reports::WORDS.contains(&swarm_word(peers, held)));
        }
        for w in [
            "http",
            "torrent",
            "debrid",
            "other",
            "played",
            "recovered",
            "unrecovered",
        ] {
            assert!(mq_reports::WORDS.contains(&w), "{w}");
        }
    }

    /// A torrent's swarm goes in the timeline as a peers word, or `held` when
    /// our own stop has it, once for each change, and again for a new source.
    #[test]
    fn a_swarm_is_noted_when_its_word_changes() {
        let mut s = PlaySession::on();
        let words = |s: &PlaySession| {
            (s.timeline.iter())
                .filter(|e| e.e == "swarm")
                .map(|e| e.w.clone().unwrap())
                .collect::<Vec<_>>()
        };
        for (peers, held) in [
            (0, false),
            (0, false),
            (3, false),
            (9, false),
            (40, false),
            (3, true),
        ] {
            s.swarm(peers, held);
            // A minute on.
            s.swarm_at = s.swarm_at.map(|at| at - SWARM_SPACING);
        }
        let said = words(&s);
        assert_eq!(
            said,
            ["noPeers", "fewPeers", "somePeers", "manyPeers", "held"]
        );
        for w in &said {
            assert!(mq_reports::WORDS.contains(&w.as_str()), "{w}");
        }
        s.tried(1, "torrent", None);
        s.swarm(3, true);
        assert_eq!(words(&s).len(), 6, "a new source says its swarm again");
    }

    /// A swarm at a bucket edge cannot push the rest of the timeline out: the
    /// source's first word at once, a change at most once a minute and six
    /// times in all.
    #[test]
    fn a_flapping_swarm_does_not_flood_the_timeline() {
        let mut s = PlaySession::on();
        s.tried(0, "torrent", None);
        s.note("adopt", None, Some("torrent"), None);
        for i in 0..100 {
            s.swarm(if i % 2 == 0 { 4 } else { 5 }, false);
        }
        let swarm = |s: &PlaySession| s.timeline.iter().filter(|e| e.e == "swarm").count();
        assert_eq!(swarm(&s), 1, "100 samples in one second");
        for i in 0..100 {
            s.swarm_at = s.swarm_at.map(|at| at - SWARM_SPACING);
            s.swarm(if i % 2 == 0 { 4 } else { 5 }, false);
        }
        assert_eq!(
            swarm(&s),
            usize::from(SWARM_MAX),
            "a minute apart, at most six"
        );
        let events: Vec<_> = s.timeline.iter().map(|e| e.e.as_str()).collect();
        assert_eq!(&events[..2], ["try", "adopt"]);
        // An empty swarm after the cap is still noted, once a minute at most.
        s.swarm_at = Some(mq_rt::Instant::now());
        s.swarm(0, false);
        assert_eq!(swarm(&s), usize::from(SWARM_MAX), "not within a minute");
        s.swarm_at = s.swarm_at.map(|at| at - SWARM_SPACING);
        s.swarm(0, false);
        assert_eq!(
            swarm(&s),
            usize::from(SWARM_MAX) + 1,
            "noPeers past the cap"
        );
        assert_eq!(
            s.timeline.back().and_then(|e| e.w.as_deref()),
            Some("noPeers")
        );
        // Another change is still held by the cap.
        s.swarm_at = s.swarm_at.map(|at| at - SWARM_SPACING);
        s.swarm(3, false);
        assert_eq!(swarm(&s), usize::from(SWARM_MAX) + 1);
    }

    /// A torrent's first sample is its baseline, and its rate is measured on
    /// the marks it took, not on a counter read at another time.
    #[test]
    fn a_torrents_first_sample_is_the_baseline() {
        let mut s = PlaySession::on();
        // The start downloaded 10 MB before the first sample.
        s.received(10_000_000);
        assert_eq!(s.report(None).0.upstream.as_deref(), Some("unknown"));
        // 20 s on: 5 MB since, 250 kB/s, 2 Mbit/s.
        s.marks[0].0 -= Duration::from_secs(20);
        s.received(15_000_000);
        assert_eq!(s.report(None).0.upstream.as_deref(), Some("m1to3"));
        // Nothing sampled: no upstream, as a torrent whole on disk says.
        s.counting(None);
        assert_eq!(s.report(None).0.upstream, None);
    }

    #[test]
    fn played_marks_come_every_five_minutes() {
        let mut s = PlaySession::on();
        // Gathering needs a live generation; the test drives the marks only.
        s.next_mark = 5;
        let before = s.next_mark;
        s.played(4 * 60_000);
        assert_eq!(s.next_mark, before);
        s.played(12 * 60_000);
        assert_eq!(s.next_mark, 15);
    }
}

#[cfg(test)]
mod rate {
    use super::*;

    #[test]
    fn upstream_is_the_last_windows_rate_in_mbit_buckets() {
        assert_eq!(rate_words(124_999), "under1");
        assert_eq!(rate_words(125_000), "m1to3");
        assert_eq!(rate_words(1_000_000), "m6to12");
        let bytes = Arc::new(AtomicU64::new(0));
        let mut s = PlaySession::on();
        s.counting(Some(bytes.clone()));
        s.mark();
        assert_eq!(
            s.report(None).0.upstream.as_deref(),
            Some("unknown"),
            "too soon"
        );
        // Ten seconds back: a mark of nothing, then 5 MB since.
        s.marks[0].0 -= MARK_EVERY;
        bytes.store(5_000_000, Ordering::Relaxed);
        let (session, _) = s.report(Some(250_000));
        assert_eq!(
            session.upstream.as_deref(),
            Some("m3to6"),
            "500 kB/s is 4 Mbit/s"
        );
        assert_eq!(session.needs.as_deref(), Some("m1to3"));
    }
}

#[cfg(test)]
mod app {
    use super::*;

    fn event(age_ms: u64, e: &str, w: Option<&str>) -> AppEvent {
        AppEvent {
            age_ms,
            e: e.into(),
            n: None,
            w: w.map(str::to_owned),
            s: None,
        }
    }

    /// The app's events go in by their time among the core's; a core word,
    /// one from before this generation began, and a non-app event do not.
    #[test]
    fn app_events_go_in_by_time_and_only_from_this_generation() {
        let mut s = PlaySession::on();
        assert!(s.live());
        s.opened -= Duration::from_secs(30);
        s.note("drop", None, Some("network"), None);
        s.app(AppTelemetry {
            attempt: None,
            events: vec![
                event(10_000, "appState", Some("buffering")),
                event(40_000, "appState", Some("ready")),
                event(5_000, "drop", None),
                event(1_000, "appLoadError", Some("timeout")),
            ],
            env: Some(AppEnv {
                buffer_ms: Some(4_000),
                mem_avail_mb: Some(300),
                trim: Some("moderate".into()),
                network: Some("wifi".into()),
            }),
        });
        let (session, _) = s.report(None);
        let said: Vec<(&str, u32)> = session
            .timeline
            .iter()
            .map(|e| (e.e.as_str(), e.t))
            .collect();
        assert_eq!(said, [("appState", 20), ("appLoadError", 29), ("drop", 30)]);
        assert_eq!(
            (
                session.buffer.as_deref(),
                session.memory.as_deref(),
                session.trim.as_deref(),
                session.network.as_deref()
            ),
            (
                Some("s2to10"),
                Some("m256to512"),
                Some("moderate"),
                Some("wifi")
            )
        );
        for w in [
            "under2s",
            "s2to10",
            "s10to30",
            "over30s",
            "under256",
            "m256to512",
            "m512to1g",
            "over1g",
        ] {
            assert!(mq_reports::WORDS.contains(&w), "{w}");
        }
    }
}

#[cfg(test)]
mod consent {
    use super::*;
    use std::sync::atomic::AtomicU64;

    static NOW: AtomicU64 = AtomicU64::new(1);

    /// A view that saw the switch turn, off and on again, says nothing more.
    #[test]
    fn a_view_that_saw_the_switch_turn_sends_nothing() {
        let mut s = PlaySession {
            generation: 1,
            current: || NOW.load(Ordering::SeqCst),
            ..PlaySession::default()
        };
        s.tried(0, "http", None);
        assert_eq!(s.report(None).1, 1);
        NOW.store(2, Ordering::SeqCst);
        s.note("stall", None, None, None);
        assert_eq!(s.report(None).1, 0, "not sent");
        assert_eq!(s.timeline.len(), 1, "nothing gathered");
    }

    /// Past eight links the ninth source's outcome lands on no link.
    #[test]
    fn a_source_past_the_chain_marks_no_link() {
        let mut s = PlaySession::on();
        for i in 0..9 {
            s.tried(i, "http", None);
            s.outcome("failed");
        }
        s.reopen(1);
        s.outcome("recovered");
        assert_eq!(s.chain.len(), MAX_CHAIN);
        assert!(
            s.chain
                .iter()
                .all(|l| l.outcome.as_deref() == Some("failed") && l.reopens == 0)
        );
    }
}

#[cfg(test)]
mod chain {
    use super::*;

    /// Played time adds up across sources (each starts its own count), and
    /// a source that played then failed says failed; the next one played.
    #[test]
    fn played_time_adds_up_and_each_link_says_what_its_source_did() {
        let mut s = PlaySession::on();
        s.tried(0, "http", None);
        s.plays();
        s.played(25 * 60_000);
        s.source_left("failed");
        s.tried(1, "torrent", None);
        s.plays();
        s.played(2 * 60_000);
        let (session, _) = s.report(None);
        assert_eq!(
            session.played.as_deref(),
            Some("m20to60"),
            "27 minutes in all"
        );
        let outcomes: Vec<_> = session.chain.iter().map(|l| l.outcome.as_deref()).collect();
        assert_eq!(outcomes, [Some("failed"), Some("played")]);
        let marks = session.timeline.iter().filter(|e| e.e == "played").count();
        assert_eq!(marks, 1, "one at 25 minutes; 27 is short of the next at 30");
    }
}
