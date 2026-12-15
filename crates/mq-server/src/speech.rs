//! The speech timeline of one playback (plans/2026-12-11-subtitle-timing-
//! v2.md decision 11): earshot's speech probability for every 10 ms of
//! media time, from the 16 kHz mono PCM the app sends in `speech` ops as it
//! plays, and which of those frames were observed.
//!
//! Each `gen` is one epoch of continuous audio: within it `atMs` follows
//! the samples. A new `gen` resets the detector and keeps the timeline; a
//! new `track` clears the timeline; a chunk of an older `gen` is dropped.

use earshot::Detector;
use std::collections::VecDeque;

/// Samples per second of the PCM the apps send.
pub const SAMPLE_RATE: usize = 16_000;
/// Samples per timeline frame (10 ms).
const FRAME: usize = SAMPLE_RATE / 100;
/// Samples per detector frame.
const HOP: usize = earshot::FRAME_SIZE;
/// Frames after a reset that are not observed: the detector settles.
const SETTLE_FRAMES: usize = 30;
/// How far `atMs` may move from the sample count within one `gen`.
const JUMP_MS: i64 = 100;
/// The longest media time kept: 6 hours of frames.
const MAX_FRAMES: usize = 6 * 3_600 * 100;

/// What an op changed, for the scorer above it: a new `gen` restarts an
/// evaluation in flight, a new `track` cancels everything.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Change {
    /// Same epoch.
    None,
    /// A new `gen`: the detector restarted, the timeline kept.
    Gen,
    /// A new `track`: the timeline cleared.
    Track,
    /// An older `gen`: the op was dropped.
    Stale,
}

/// A `speech` op from the app (decision 11): 1 s of PCM at `at_ms` of
/// media time, a reset before a new epoch, or why it cannot tap.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Op {
    Chunk {
        generation: u64,
        track: String,
        at_ms: u64,
        pcm: Vec<i16>,
    },
    Reset {
        generation: u64,
        track: String,
    },
    Unavailable {
        generation: u64,
        track: String,
        why: Unavailable,
    },
}

impl Op {
    /// Its `gen` and audio track.
    pub fn epoch(&self) -> (u64, &str) {
        match self {
            Self::Chunk {
                generation, track, ..
            }
            | Self::Reset { generation, track }
            | Self::Unavailable {
                generation, track, ..
            } => (*generation, track),
        }
    }
}

/// Why an app cannot tap the audio it plays.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unavailable {
    /// The audio goes to the receiver undecoded.
    Passthrough,
    /// The player offers no tap.
    NoTap,
}

/// The words the log and the proof lines use.
impl std::fmt::Display for Unavailable {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Passthrough => "passthrough",
            Self::NoTap => "no tap",
        })
    }
}

#[derive(Default)]
pub struct SpeechTimeline {
    track: Option<String>,
    generation: u64,
    probs: Vec<u8>,
    observed: Vec<bool>,
    /// The observed frames, kept as they change: a chunk costs its own
    /// frames, never a scan of the timeline.
    seen: u64,
    epoch: Option<Epoch>,
    /// A chunk of all zeros came on this track: a muted player.
    muted: bool,
}

/// One `gen`'s run of audio: where it sits on the timeline and the
/// detector's progress through it.
struct Epoch {
    detector: Box<Detector>,
    /// The timeline frame of its first sample, and that sample's `atMs`.
    start: usize,
    start_ms: i64,
    /// Counts that grow with the epoch are u64: a usize sample count times
    /// 1000 wraps after 4.5 minutes on a 32-bit target (armv7).
    samples: u64,
    pending: Vec<i16>,
    hops: u64,
    /// Frames written, and whether each frame not yet written is observed.
    written: u64,
    flags: VecDeque<bool>,
    /// A jump past [`JUMP_MS`]: the epoch is unobserved and ignored.
    broken: bool,
}

impl SpeechTimeline {
    pub fn probs(&self) -> &[u8] {
        &self.probs
    }

    pub fn observed(&self) -> &[bool] {
        &self.observed
    }

    /// The audio track it is on.
    pub fn track(&self) -> Option<&str> {
        self.track.as_deref()
    }

    /// Whether a chunk of all zeros came on this track.
    pub fn muted(&self) -> bool {
        self.muted
    }

    /// Observed media time, in ms.
    pub fn observed_ms(&self) -> u64 {
        self.seen * 10
    }

    /// Applies one op. `Unavailable` goes through the same `gen` and track
    /// checks and keeps the timeline (the source above it stops): an older
    /// `gen`'s is stale, another track's starts that track.
    pub fn apply(&mut self, op: &Op) -> Change {
        match op {
            Op::Chunk {
                generation,
                track,
                at_ms,
                pcm,
            } => self.chunk(*generation, track, *at_ms, pcm),
            Op::Reset { generation, track } => self.reset(*generation, track),
            Op::Unavailable {
                generation, track, ..
            } => self.switch(*generation, track),
        }
    }

    /// The app's `reset` before the first chunk of a new epoch.
    pub fn reset(&mut self, generation: u64, track: &str) -> Change {
        let change = self.switch(generation, track);
        if change != Change::Stale {
            self.epoch = None;
        }
        change
    }

    /// One chunk of 16 kHz mono PCM that starts at `at_ms` of media time.
    pub fn chunk(&mut self, generation: u64, track: &str, at_ms: u64, pcm: &[i16]) -> Change {
        let change = self.switch(generation, track);
        if change == Change::Stale {
            return change;
        }
        self.muted |= pcm.iter().all(|&s| s == 0);
        let at_ms = i64::try_from(at_ms).unwrap_or(i64::MAX);
        let epoch = self.epoch.get_or_insert_with(|| Epoch::new(at_ms));
        if !epoch.broken && (at_ms - epoch.expected_ms()).abs() > JUMP_MS {
            tracing::warn!("speech: atMs jumped within gen {generation}, epoch unobserved");
            epoch.broken = true;
            let (start, written) = (epoch.start, epoch.written);
            let end = frame_at(start, written).min(self.observed.len());
            let erased = &mut self.observed[start.min(end)..end];
            self.seen -= erased.iter().filter(|&&o| o).count() as u64;
            erased.fill(false);
        }
        if let Some(epoch) = self.epoch.as_mut().filter(|e| !e.broken) {
            for (frame, prob, seen) in epoch.feed(pcm) {
                self.write(frame, prob, seen);
            }
        }
        change
    }

    fn switch(&mut self, generation: u64, track: &str) -> Change {
        if generation < self.generation {
            return Change::Stale;
        }
        let new_gen = generation > self.generation;
        self.generation = generation;
        if self.track.as_deref() != Some(track) {
            *self = Self {
                track: Some(track.to_owned()),
                generation,
                ..Self::default()
            };
            return Change::Track;
        }
        if new_gen {
            self.epoch = None;
            return Change::Gen;
        }
        Change::None
    }
}

impl SpeechTimeline {
    fn write(&mut self, frame: usize, prob: u8, seen: bool) {
        if frame >= MAX_FRAMES {
            return;
        }
        if self.probs.len() <= frame {
            self.probs.resize(frame + 1, 0);
            self.observed.resize(frame + 1, false);
        }
        self.probs[frame] = prob;
        let was = std::mem::replace(&mut self.observed[frame], seen);
        self.seen = self.seen + u64::from(seen) - u64::from(was);
    }
}

/// The timeline frame `written` frames past `start`, saturating.
fn frame_at(start: usize, written: u64) -> usize {
    start.saturating_add(usize::try_from(written).unwrap_or(usize::MAX))
}

impl Epoch {
    fn new(at_ms: i64) -> Self {
        Self {
            detector: Detector::default_boxed(),
            start: usize::try_from(at_ms / 10).unwrap_or(usize::MAX),
            start_ms: at_ms,
            samples: 0,
            pending: Vec::with_capacity(HOP * 2),
            hops: 0,
            written: 0,
            flags: VecDeque::new(),
            broken: false,
        }
    }

    fn expected_ms(&self) -> i64 {
        let ms = self.samples * 1_000 / SAMPLE_RATE as u64;
        self.start_ms
            .saturating_add(i64::try_from(ms).unwrap_or(i64::MAX))
    }

    /// Feeds `pcm`; gives back the frames now known: timeline frame,
    /// probability byte, observed. A frame takes the detector frame its
    /// middle sample falls in (as the bench's timeline tool does); an
    /// all-zero chunk (a muted player) is unobserved, not silence.
    fn feed(&mut self, pcm: &[i16]) -> Vec<(usize, u8, bool)> {
        let silent = pcm.iter().all(|&s| s == 0);
        let first = self.samples.div_ceil(FRAME as u64);
        let end = (self.samples + pcm.len() as u64).div_ceil(FRAME as u64);
        self.flags
            .extend((first..end).map(|f| !silent && f >= SETTLE_FRAMES as u64));
        self.samples += pcm.len() as u64;
        self.pending.extend_from_slice(pcm);
        let mut out = Vec::new();
        let mut at = 0;
        while self.pending.len() - at >= HOP {
            let score = self.detector.predict(&self.pending[at..at + HOP]);
            at += HOP;
            let prob = (score.as_f32().clamp(0.0, 1.0) * 255.0).round() as u8;
            while (self.written * FRAME as u64 + FRAME as u64 / 2) / HOP as u64 <= self.hops {
                let Some(seen) = self.flags.pop_front() else {
                    break;
                };
                out.push((frame_at(self.start, self.written), prob, seen));
                self.written += 1;
            }
            self.hops += 1;
        }
        self.pending.drain(..at);
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One second of a tone that earshot does not call speech, or of zeros.
    fn second(zero: bool) -> Vec<i16> {
        (0..SAMPLE_RATE)
            .map(|i| {
                if zero {
                    0
                } else {
                    ((i % 40) as i16 - 20) * 300
                }
            })
            .collect()
    }

    fn observed_frames(t: &SpeechTimeline) -> Vec<usize> {
        (0..t.observed().len())
            .filter(|&i| t.observed()[i])
            .collect()
    }

    #[test]
    fn a_chunk_fills_its_frames_after_the_settling_time() {
        let mut t = SpeechTimeline::default();
        assert_eq!(t.chunk(1, "a", 5_000, &second(false)), Change::Track);
        assert_eq!(t.chunk(1, "a", 6_000, &second(false)), Change::None);
        let seen = observed_frames(&t);
        // 2 s from 5 s: frames 500 to 699, minus the first 300 ms and the
        // last frame or two the detector has not reached.
        assert_eq!(seen.first(), Some(&530));
        assert!(
            (697..700).contains(seen.last().unwrap()),
            "{:?}",
            seen.last()
        );
        assert_eq!(seen.len(), seen.last().unwrap() - 529);
    }

    #[test]
    fn frames_match_the_bench_timeline_tool() {
        let pcm: Vec<i16> = (0..3 * SAMPLE_RATE)
            .map(|i| (((i * 7919) % 2000) as i16 - 1000) * (1 + (i / 4000 % 5) as i16))
            .collect();
        let mut d = Detector::default();
        let probs: Vec<f32> = pcm
            .as_chunks::<HOP>()
            .0
            .iter()
            .map(|f| d.predict(&f[..]).as_f32())
            .collect();
        let mut t = SpeechTimeline::default();
        for (k, c) in pcm.chunks(SAMPLE_RATE).enumerate() {
            t.chunk(1, "a", k as u64 * 1_000, c);
        }
        for f in 0..t.probs().len() {
            let want = probs[(f * FRAME + FRAME / 2) / HOP];
            assert_eq!(
                t.probs()[f],
                (want.clamp(0.0, 1.0) * 255.0).round() as u8,
                "{f}"
            );
        }
    }

    #[test]
    fn zeros_are_not_observed() {
        let mut t = SpeechTimeline::default();
        t.chunk(1, "a", 0, &second(false));
        t.chunk(1, "a", 1_000, &second(true));
        t.chunk(1, "a", 2_000, &second(false));
        let seen = observed_frames(&t);
        assert!(seen.iter().all(|&f| !(100..200).contains(&f)), "{seen:?}");
        assert!(seen.contains(&99) && seen.contains(&200));
    }

    #[test]
    fn a_new_gen_keeps_the_timeline_and_resettles() {
        let mut t = SpeechTimeline::default();
        t.chunk(1, "a", 0, &second(false));
        assert_eq!(t.reset(2, "a"), Change::Gen);
        t.chunk(2, "a", 60_000, &second(false));
        let seen = observed_frames(&t);
        assert!(seen.contains(&50), "the first epoch survives");
        assert!(!seen.contains(&6_010) && seen.contains(&6_030));
        // A chunk queued before the seek is dropped.
        assert_eq!(t.chunk(1, "a", 1_000, &second(false)), Change::Stale);
        assert!(!t.observed()[150]);
    }

    #[test]
    fn a_new_track_clears_the_timeline() {
        let mut t = SpeechTimeline::default();
        t.chunk(1, "a", 0, &second(false));
        assert_eq!(t.chunk(2, "b", 10_000, &second(false)), Change::Track);
        let seen = observed_frames(&t);
        assert!(seen.iter().all(|&f| f >= 1_030), "{:?}", seen.first());
    }

    #[test]
    fn a_jump_inside_one_gen_leaves_the_epoch_unobserved() {
        let mut t = SpeechTimeline::default();
        t.chunk(1, "a", 0, &second(false));
        // 1.1 s instead of 1 s: past the 100 ms allowance.
        t.chunk(1, "a", 1_101, &second(false));
        t.chunk(1, "a", 2_101, &second(false));
        assert!(observed_frames(&t).is_empty());
        // Within the allowance it goes on.
        let mut t = SpeechTimeline::default();
        t.chunk(1, "a", 0, &second(false));
        t.chunk(1, "a", 1_100, &second(false));
        assert!(t.observed()[150]);
        // The next gen observes again.
        let mut t = SpeechTimeline::default();
        t.chunk(1, "a", 0, &second(false));
        t.chunk(1, "a", 1_500, &second(false));
        t.chunk(2, "a", 5_000, &second(false));
        assert!(t.observed()[550] && !t.observed()[50]);
    }

    /// The audio clock of a 6 hour epoch: with a usize sample count it
    /// wrapped after 4.5 minutes on armv7, and every later chunk read as a
    /// jump that erased the epoch.
    #[test]
    fn the_audio_clock_holds_for_hours() {
        let mut e = Epoch::new(1_000);
        e.samples = 6 * 3_600 * SAMPLE_RATE as u64;
        assert_eq!(e.expected_ms(), 1_000 + 6 * 3_600_000);
        assert_eq!(frame_at(usize::MAX - 1, 5), usize::MAX);
        assert_eq!(frame_at(7, 5), 12);
    }

    /// Over five minutes of continuous audio in one gen stays observed
    /// (past the 268 s where a usize clock wrapped on armv7).
    #[test]
    fn five_minutes_of_continuous_audio_stay_observed() {
        let mut t = SpeechTimeline::default();
        let tone = second(false);
        for k in 0..310u64 {
            assert_eq!(
                t.chunk(1, "a", k * 1_000, &tone),
                if k == 0 { Change::Track } else { Change::None }
            );
        }
        let frames = observed_frames(&t);
        assert_eq!(frames.first(), Some(&SETTLE_FRAMES));
        assert!(frames.len() > 309 * 100 - SETTLE_FRAMES, "{}", frames.len());
        assert!(t.observed()[305 * 100]);
    }

    /// Code review r2: the observed total is kept as frames change, and
    /// stays the count of observed frames through every kind of op.
    #[test]
    fn the_observed_total_follows_every_op() {
        let mut t = SpeechTimeline::default();
        let count = |t: &SpeechTimeline| observed_frames(t).len() as u64 * 10;
        let ops: [(u64, &str, u64, bool); 9] = [
            (1, "a", 0, false),
            (1, "a", 1_000, true),
            (1, "a", 2_000, false),
            (2, "a", 1_000, false),
            (2, "a", 2_000, false),
            (2, "a", 3_500, false),
            (3, "a", 500, false),
            (4, "b", 0, false),
            (4, "b", 1_000, false),
        ];
        for (generation, track, at_ms, zero) in ops {
            t.chunk(generation, track, at_ms, &second(zero));
            assert_eq!(t.observed_ms(), count(&t), "after {generation} {at_ms}");
        }
        assert!(t.observed_ms() > 0);
    }

    /// Code review r2: `unavailable` passes the same checks as a chunk.
    #[test]
    fn unavailable_is_stale_from_an_older_gen_and_starts_another_track() {
        let mut t = SpeechTimeline::default();
        t.chunk(2, "a", 0, &second(false));
        let why = Unavailable::Passthrough;
        let op = |generation, track: &str| Op::Unavailable {
            generation,
            track: track.into(),
            why,
        };
        assert_eq!(t.apply(&op(1, "a")), Change::Stale);
        assert_eq!(t.apply(&op(2, "a")), Change::None);
        assert!(t.observed_ms() > 0, "the timeline stays");
        assert_eq!(t.apply(&op(3, "b")), Change::Track);
        assert_eq!(t.observed_ms(), 0);
    }

    #[test]
    fn unavailable_reads_as_the_plain_words() {
        assert_eq!(Unavailable::Passthrough.to_string(), "passthrough");
        assert_eq!(Unavailable::NoTap.to_string(), "no tap");
    }
}
