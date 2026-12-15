//! Subtitle timing against the speech in the audio the app played
//! (plans/2026-12-11-subtitle-timing-v2.md decisions 9 and 11).
//!
//! A subtitle's cue intervals are laid over the speech timeline
//! ([`crate::speech`]) under each map `t * ratio + offset`; a map scores
//! the mean speech, less its 30 s running mean, over the observed frames
//! its cues cover. Ratio 1 and the one 25-family ratio of the video's frame
//! rate are searched ±60 s. A map is applied only when its peak stands
//! alone, two disjoint windows agree, no window contradicts, and two
//! evaluations give the same answer.
//!
//! Every threshold below marked "bench" is a placeholder, to be set on the
//! tuning split of section 4 and frozen before the held-out run.

use crate::align::{Verdict, spoken};
use crate::subtitles::cue;

/// earshot's onset lag on the downmix: subtracted from every found offset.
/// Bench: the median in-sync error of the tuning split.
pub const LAG_MS: i64 = 120;
/// A map this close to nothing fits. Bench: the largest in-sync error of
/// the tuning split after [`LAG_MS`], plus 100 ms, at most
/// [`AUDIO_FITS_CAP_MS`] (past the cap audio ships in shadow).
pub const AUDIO_FITS_MS: i64 = 400;
pub const AUDIO_FITS_CAP_MS: i64 = 400;
/// The best score over the best one more than [`RIVAL_MS`] away. Bench.
pub const LONE_PEAK: f64 = 1.6;
/// The lone peak a window's own best needs for it to agree. Bench.
pub const WINDOW_LONE_PEAK: f64 = 1.3;
/// The z of the best score among all offsets, a secondary floor. Bench.
pub const Z_FLOOR: f64 = 4.0;
/// How much better per covered frame the 25-family ratio must score than
/// ratio 1. Bench.
pub const RATIO_MARGIN: f64 = 0.01;

/// Spoken cues inside observed frames: for a verdict, for a window, and
/// new ones between two evaluations that confirm each other.
const MIN_CUES: usize = 30;
const WINDOW_MIN_CUES: usize = 10;
const CONFIRM_CUES: usize = 10;
/// The longest cue interval counted.
const CUE_CAP_MS: u64 = 10_000;
/// The running mean subtracted from the speech: 30 s, centred.
const MEAN_FRAMES: usize = 3_000;
/// The search: ±60 s, in 40 ms steps, then 10 ms steps around the best 3.
const REACH_FRAMES: i64 = 6_000;
const COARSE_FRAMES: i64 = 4;
const PEAKS: usize = 3;
/// A rival peak is more than this away from the best.
const RIVAL_MS: i64 = 2_500;
/// A window is 5 observed minutes; two count as disjoint when their starts
/// are 10 media minutes apart.
const WINDOW_FRAMES: usize = 30_000;
const APART_FRAMES: usize = 60_000;
/// The most media time one window's observed minutes may spread over: past
/// it (a seek, a long pause) the window starts again where audio resumes.
const WINDOW_SPAN_FRAMES: usize = 60_000;
/// Offsets land on the steppers' grid.
const GRID_MS: i64 = 50;

/// The frame rates the 25-family ratio is known for, snapped within 0.05%.
const NTSC_FILM: f64 = 24_000.0 / 1001.0;

/// The 25-family ratio for a video of `fps`: a 25 fps video takes
/// 23.976/25 (its 24/25 sibling cannot be told apart in 20 minutes), a
/// 23.976 or 24 fps video 25/23.976 or 25/24. `None` for any other rate;
/// a subtitle row's own fps is never trusted.
pub fn r25(fps: f64) -> Option<f64> {
    let near = |rate: f64| (fps - rate).abs() <= rate * 0.0005;
    [
        (25.0, NTSC_FILM / 25.0),
        (NTSC_FILM, 25.0 / NTSC_FILM),
        (24.0, 25.0 / 24.0),
    ]
    .into_iter()
    .find(|&(rate, _)| near(rate))
    .map(|(_, ratio)| ratio)
}

/// A WebVTT's spoken cue intervals in ms: cues only for the hearing
/// impaired dropped, overlaps merged, each interval at most 10 s.
pub fn speech_cues(vtt: &str) -> Vec<(u32, u32)> {
    spans(
        vtt.split("\n\n")
            .filter_map(cue)
            .filter(|(_, _, text)| spoken(text))
            .map(|(start, end, _)| (start, end))
            .collect(),
    )
}

/// Cue intervals in ms with overlaps merged, each at most 10 s.
pub fn spans(mut cues: Vec<(u64, u64)>) -> Vec<(u32, u32)> {
    cues.retain(|(start, end)| end > start);
    cues.sort_unstable();
    let mut merged: Vec<(u64, u64)> = Vec::with_capacity(cues.len());
    for (start, end) in cues {
        match merged.last_mut() {
            Some(last) if start <= last.1 => last.1 = last.1.max(end),
            _ => merged.push((start, end)),
        }
    }
    merged
        .into_iter()
        .filter_map(|(s, e)| {
            Some((
                u32::try_from(s).ok()?,
                u32::try_from(s + (e - s).min(CUE_CAP_MS)).ok()?,
            ))
        })
        .collect()
}

/// A timeline ready to score: speech less its running mean (0 where not
/// observed) and the observed mask, from the first observed frame (`base`)
/// to the last. Unobserved frames count for nothing, so the frames outside
/// are left out: a play resumed late holds what it heard, not the film
/// before it.
pub struct Heard {
    base: usize,
    speech: Vec<f64>,
    observed: Vec<bool>,
}

impl Heard {
    pub fn new(probs: &[u8], observed: &[bool]) -> Self {
        let hull = Self::hull(&observed[..probs.len().min(observed.len())]);
        Self::at(hull.start, &probs[hull.clone()], &observed[hull])
    }

    /// The first observed frame to one past the last (empty when none is).
    pub fn hull(observed: &[bool]) -> std::ops::Range<usize> {
        let base = observed.iter().position(|&o| o).unwrap_or(observed.len());
        let end = observed.iter().rposition(|&o| o).map_or(base, |l| l + 1);
        base..end
    }

    /// From the hull alone, its first frame at media frame `base`.
    pub fn at(base: usize, probs: &[u8], observed: &[bool]) -> Self {
        let n = probs.len().min(observed.len());
        let (probs, observed) = (&probs[..n], &observed[..n]);
        let mut sum = vec![0.0; n + 1];
        let mut seen = vec![0u32; n + 1];
        for i in 0..n {
            let o = observed[i];
            sum[i + 1] = sum[i] + if o { f64::from(probs[i]) / 255.0 } else { 0.0 };
            seen[i + 1] = seen[i] + u32::from(o);
        }
        let half = MEAN_FRAMES / 2;
        let speech = (0..n)
            .map(|i| {
                if !observed[i] {
                    return 0.0;
                }
                let (lo, hi) = (i.saturating_sub(half), (i + half).min(n));
                let mean = (sum[hi] - sum[lo]) / f64::from(seen[hi] - seen[lo]);
                f64::from(probs[i]) / 255.0 - mean
            })
            .collect();
        Self {
            base,
            speech,
            observed: observed.to_vec(),
        }
    }

    /// The media frames it holds.
    fn frames(&self) -> std::ops::Range<usize> {
        self.base..self.base + self.speech.len()
    }

    fn observed_at(&self, frame: usize) -> bool {
        self.observed[frame - self.base]
    }

    /// The first and one past the last observed frame of `range`.
    fn span(&self, range: std::ops::Range<usize>) -> Option<(i64, i64)> {
        let first = range.clone().find(|&i| self.observed_at(i))?;
        let last = range.rev().find(|&i| self.observed_at(i))?;
        Some((first as i64, last as i64 + 1))
    }

    /// Running sums over `range` (media frames inside [`Heard::frames`]):
    /// only its frames count, so only they are held.
    fn prefix(&self, range: std::ops::Range<usize>) -> Prefix {
        let n = range.len();
        let mut sum = vec![0.0; n + 1];
        let mut seen = vec![0u32; n + 1];
        for (k, i) in range.clone().enumerate() {
            let o = self.observed_at(i);
            sum[k + 1] = sum[k] + if o { self.speech[i - self.base] } else { 0.0 };
            seen[k + 1] = seen[k] + u32::from(o);
        }
        Prefix {
            base: range.start as i64,
            sum,
            seen,
        }
    }
}

/// Running sums over the frames that count, from media frame `base`.
struct Prefix {
    base: i64,
    sum: Vec<f64>,
    seen: Vec<u32>,
}

impl Prefix {
    fn len(&self) -> i64 {
        self.seen.len() as i64 - 1
    }

    /// Speech sum and observed frames over media frames `[s, e)`; none
    /// count outside its range.
    fn over(&self, (s, e): (i64, i64)) -> (f64, u32) {
        let clamp = |x: i64| (x - self.base).clamp(0, self.len()) as usize;
        let (s, e) = (clamp(s), clamp(e));
        (self.sum[e] - self.sum[s], self.seen[e] - self.seen[s])
    }

    /// Whether every frame of `[s, e)` counts.
    fn inside(&self, (s, e): (i64, i64)) -> bool {
        e > s && self.over((s, e)).1 as i64 == e - s
    }
}

/// Cue intervals in frames at one ratio and offset 0.
type Frames = Vec<(i64, i64)>;

fn frames_at(cues: &[(u32, u32)], ratio: f64) -> Frames {
    let at = |ms: u32| (f64::from(ms) * ratio / 10.0).round() as i64;
    cues.iter().map(|&(s, e)| (at(s), at(e))).collect()
}

/// The cues that can reach `span` under some searched offset at one of
/// `ratios`: the others score nothing and only cost time.
fn reachable(cues: &[(u32, u32)], ratios: &[f64], (first, last): (i64, i64)) -> Vec<(u32, u32)> {
    let reach = |&(s, e): &(u32, u32)| {
        ratios.iter().any(|&r| {
            let (s, e) = frames_at(&[(s, e)], r)[0];
            e + REACH_FRAMES > first && s - REACH_FRAMES < last
        })
    };
    cues.iter().copied().filter(reach).collect()
}

fn shifted((s, e): (i64, i64), offset: i64) -> (i64, i64) {
    (s + offset, e + offset)
}

/// The score of `offset` per covered observed frame, over the cues
/// `which` (all when `None`).
fn score(p: &Prefix, cues: &Frames, offset: i64, which: Option<&[usize]>) -> Option<f64> {
    let (mut sum, mut seen) = (0.0, 0u64);
    let mut add = |c: (i64, i64)| {
        let (s, n) = p.over(shifted(c, offset));
        sum += s;
        seen += u64::from(n);
    };
    match which {
        Some(which) => which.iter().for_each(|&i| add(cues[i])),
        None => cues.iter().copied().for_each(&mut add),
    }
    (seen > 0).then(|| sum / seen as f64)
}

/// The cues whose interval lies inside counted frames under every map
/// (decision 9's common support): maps are only ever compared on these,
/// so none gains by pushing badly matched cues out of the observed frames.
/// Every map lays out the same cues (one ratio's frames each).
fn support(p: &Prefix, maps: &[(&Frames, i64)]) -> Vec<usize> {
    let n = maps.first().map_or(0, |m| m.0.len());
    (0..n)
        .filter(|&i| maps.iter().all(|&(f, o)| p.inside(shifted(f[i], o))))
        .collect()
}

/// One ratio's search: the coarse scores, and the best offset after the
/// fine pass.
struct Search {
    coarse: Vec<(i64, f64)>,
    best: (i64, f64),
}

fn search(p: &Prefix, cues: &Frames) -> Option<Search> {
    let coarse: Vec<(i64, f64)> = (-REACH_FRAMES / COARSE_FRAMES..=REACH_FRAMES / COARSE_FRAMES)
        .filter_map(|k| {
            let o = k * COARSE_FRAMES;
            score(p, cues, o, None).map(|s| (o, s))
        })
        .collect();
    let mut tops: Vec<usize> = (0..coarse.len())
        .filter(|&i| {
            (i == 0 || coarse[i].1 >= coarse[i - 1].1)
                && (i + 1 == coarse.len() || coarse[i].1 > coarse[i + 1].1)
        })
        .collect();
    tops.sort_by(|&a, &b| coarse[b].1.total_cmp(&coarse[a].1));
    tops.truncate(PEAKS);
    let best = tops
        .iter()
        .flat_map(|&i| {
            let o = coarse[i].0;
            (o - COARSE_FRAMES + 1..o + COARSE_FRAMES)
                .filter_map(|f| score(p, cues, f, None).map(|s| (f, s)))
        })
        .max_by(|a, b| a.1.total_cmp(&b.1))?;
    Some(Search { coarse, best })
}

impl Search {
    /// The best coarse score more than [`RIVAL_MS`] from the best.
    fn rival(&self) -> Option<i64> {
        self.coarse
            .iter()
            .filter(|(o, _)| (o - self.best.0).abs() * 10 > RIVAL_MS)
            .max_by(|a, b| a.1.total_cmp(&b.1))
            .map(|&(o, _)| o)
    }

    fn z(&self) -> f64 {
        let n = self.coarse.len() as f64;
        let mean = self.coarse.iter().map(|c| c.1).sum::<f64>() / n;
        let var = self
            .coarse
            .iter()
            .map(|c| (c.1 - mean).powi(2))
            .sum::<f64>()
            / n;
        if var > 0.0 {
            (self.best.1 - mean) / var.sqrt()
        } else {
            0.0
        }
    }
}

/// What one evaluation found, before its gates: the best map (`offset_ms`
/// as found, before [`LAG_MS`]), its score, its lone peak and the cues it
/// stands on (both on the support it shares with its rival and with
/// leaving the subtitle alone), and its z.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Measure {
    pub ratio: f64,
    pub offset_ms: i64,
    pub score: f64,
    pub lone: f64,
    pub z: f64,
    pub cues: usize,
}

/// The best map for `cues` over `heard`, searching ratio 1 and `r25`; the
/// 25-family ratio wins only by [`RATIO_MARGIN`]. Every map compared (each
/// ratio's best and rival, and leaving the subtitle alone) is scored on
/// their common support.
pub fn measure(heard: &Heard, cues: &[(u32, u32)], r25: Option<f64>) -> Option<Measure> {
    let all = heard.frames();
    let ratios: Vec<f64> = std::iter::once(1.0).chain(r25).collect();
    let cues = &reachable(cues, &ratios, heard.span(all.clone())?);
    let p = heard.prefix(all);
    let one = frames_at(cues, 1.0);
    let plain = (1.0, &one, search(&p, &one)?);
    let at = r25.map(|r| (r, frames_at(cues, r)));
    let converted = at
        .as_ref()
        .and_then(|(r, at)| search(&p, at).map(|s| (*r, at, s)));
    let mut maps = vec![(&one, LAG_MS / 10)];
    for (_, frames, s) in std::iter::once(&plain).chain(&converted) {
        maps.extend(
            std::iter::once(s.best.0)
                .chain(s.rival())
                .map(|o| (*frames, o)),
        );
    }
    let shared = support(&p, &maps);
    let on = |frames: &Frames, o: i64| score(&p, frames, o, Some(&shared)).unwrap_or(0.0);
    let (ratio, at, found) = match &converted {
        Some((r, at, s)) if on(at, s.best.0) - on(&one, plain.2.best.0) >= RATIO_MARGIN => {
            (*r, *at, s)
        }
        _ => (plain.0, plain.1, &plain.2),
    };
    let best = found.best.0;
    let rival = found.rival()?;
    let (best_score, rival_score) = (on(at, best), on(at, rival));
    let lone = if rival_score > 0.0 {
        best_score / rival_score
    } else {
        0.0
    };
    Some(Measure {
        ratio,
        offset_ms: best * 10,
        score: best_score,
        lone,
        z: found.z(),
        cues: shared.len(),
    })
}

/// How one window votes on a map (decision 9).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Vote {
    Agrees,
    Contradicts,
    Neutral,
}

/// One window: its first frame and its vote.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Window {
    pub start: usize,
    pub vote: Vote,
}

/// Every full window of [`WINDOW_FRAMES`] observed frames, in media
/// order, with its vote on the map `ratio`, `offset_ms` (as found).
pub fn windows(heard: &Heard, cues: &[(u32, u32)], ratio: f64, offset_ms: i64) -> Vec<Window> {
    let mut out = Vec::new();
    let (mut start, mut count) = (0, 0);
    for (k, &o) in heard.observed.iter().enumerate() {
        if !o {
            continue;
        }
        let i = heard.base + k;
        if count == 0 || i - start >= WINDOW_SPAN_FRAMES {
            (start, count) = (i, 0);
        }
        count += 1;
        if count == WINDOW_FRAMES {
            let range = start..i + 1;
            let near = heard
                .span(range.clone())
                .map(|span| reachable(cues, &[ratio], span));
            let at = frames_at(&near.unwrap_or_default(), ratio);
            out.push(Window {
                start,
                vote: vote(&heard.prefix(range), &at, offset_ms / 10),
            });
            count = 0;
        }
    }
    out
}

/// The map, the window's own best and its rival are scored on the cues
/// all three cover.
fn vote(p: &Prefix, cues: &Frames, map: i64) -> Vote {
    let Some(own) = search(p, cues) else {
        return Vote::Neutral;
    };
    let rival = own.rival();
    let maps: Vec<(&Frames, i64)> = [Some(map), Some(own.best.0), rival]
        .into_iter()
        .flatten()
        .map(|o| (cues, o))
        .collect();
    let shared = support(p, &maps);
    if shared.len() < WINDOW_MIN_CUES {
        return Vote::Neutral;
    }
    let on = |o: i64| score(p, cues, o, Some(&shared)).unwrap_or(0.0);
    let (here, best) = (on(map), on(own.best.0));
    let apart = (own.best.0 - map).abs() * 10 > AUDIO_FITS_MS;
    let lone = rival.map(on).filter(|&r| r > 0.0).map_or(0.0, |r| best / r);
    let beats = if here > 0.0 {
        best >= LONE_PEAK * here
    } else {
        best > 0.0
    };
    // Either way the window's own peak must stand alone: noise (music, a
    // dub) beats a map that scores nothing, but has no lone peak.
    match (apart, lone >= WINDOW_LONE_PEAK, beats) {
        (false, true, _) => Vote::Agrees,
        (true, true, true) => Vote::Contradicts,
        _ => Vote::Neutral,
    }
}

/// At least two agreeing windows whose starts are [`APART_FRAMES`] apart,
/// and no window that contradicts.
fn windows_allow(windows: &[Window]) -> bool {
    let agree: Vec<usize> = windows
        .iter()
        .filter(|w| w.vote == Vote::Agrees)
        .map(|w| w.start)
        .collect();
    let disjoint =
        matches!((agree.first(), agree.last()), (Some(a), Some(b)) if b - a >= APART_FRAMES);
    disjoint && windows.iter().all(|w| w.vote != Vote::Contradicts)
}

/// The gates on one measure: enough spoken cues, a lone peak, and z as a
/// secondary floor.
fn passes(m: &Measure) -> bool {
    m.cues >= MIN_CUES && m.lone >= LONE_PEAK && m.z >= Z_FLOOR
}

/// One evaluation: its verdict and the spoken cues it stood on.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Assessment {
    pub verdict: Verdict,
    pub cues: usize,
}

/// The verdict of one evaluation over everything heard so far.
pub fn assess(heard: &Heard, cues: &[(u32, u32)], r25: Option<f64>) -> Assessment {
    let unsure = |cues| Assessment {
        verdict: Verdict::Unsure,
        cues,
    };
    let Some(m) = measure(heard, cues, r25) else {
        return unsure(0);
    };
    if !passes(&m) {
        return unsure(m.cues);
    }
    let offset = m.offset_ms - LAG_MS;
    if m.ratio == 1.0 && offset.abs() <= AUDIO_FITS_MS {
        return Assessment {
            verdict: Verdict::Fits,
            cues: m.cues,
        };
    }
    let snapped = (offset as f64 / GRID_MS as f64).round() as i64 * GRID_MS;
    if snapped.abs() > REACH_FRAMES * 10
        || !windows_allow(&windows(heard, cues, m.ratio, m.offset_ms))
    {
        return unsure(m.cues);
    }
    Assessment {
        verdict: Verdict::Fixed {
            ratio: m.ratio,
            offset_ms: snapped as i32,
        },
        cues: m.cues,
    }
}

/// Whether two verdicts are the same answer: both fit, or the same ratio
/// with offsets within [`AUDIO_FITS_MS`].
fn same(a: Verdict, b: Verdict) -> bool {
    match (a, b) {
        (Verdict::Fits, Verdict::Fits) => true,
        (
            Verdict::Fixed {
                ratio: r,
                offset_ms: o,
            },
            Verdict::Fixed {
                ratio: s,
                offset_ms: p,
            },
        ) => r == s && i64::from(o - p).abs() <= AUDIO_FITS_MS,
        _ => false,
    }
}

/// The evaluations of one track in one play, until one is confirmed.
#[derive(Debug, Default, Clone)]
pub struct Evaluations {
    last: Option<Assessment>,
}

impl Evaluations {
    /// Evaluates again; the verdict to commit when this one gives the same
    /// answer as the one before with at least [`CONFIRM_CUES`] new spoken
    /// cues between them.
    pub fn evaluate(
        &mut self,
        heard: &Heard,
        cues: &[(u32, u32)],
        r25: Option<f64>,
    ) -> Option<Verdict> {
        let now = assess(heard, cues, r25);
        let confirmed = self
            .last
            .filter(|before| {
                same(before.verdict, now.verdict) && now.cues >= before.cues + CONFIRM_CUES
            })
            .map(|_| now.verdict);
        self.last = Some(now);
        confirmed
    }
}

/// Whether a window heard after a commit contradicts the committed map,
/// which then is withdrawn (decision 3).
pub fn contradicted(heard: &Heard, cues: &[(u32, u32)], committed: Verdict) -> bool {
    let Verdict::Fixed { ratio, offset_ms } = committed else {
        return false;
    };
    windows(heard, cues, ratio, i64::from(offset_ms) + LAG_MS)
        .iter()
        .any(|w| w.vote == Vote::Contradicts)
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Lcg(u64);

    impl Lcg {
        fn below(&mut self, n: u32) -> u32 {
            self.0 = self
                .0
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            ((self.0 >> 33) % u64::from(n)) as u32
        }
    }

    const MIN: u32 = 60_000;

    /// Speech in a film of `minutes`: lines of 0.8 to 4 s, 1 to 6 s apart.
    fn film(minutes: u32, seed: u64) -> Vec<(u32, u32)> {
        let mut r = Lcg(seed);
        let mut out = Vec::new();
        let mut t = 2_000;
        while t < minutes * MIN - 10_000 {
            let len = 800 + r.below(3_200);
            out.push((t, t + len));
            t += len + 1_000 + r.below(5_000);
        }
        out
    }

    /// earshot's view of `speech`: high inside it (late by the detector's
    /// lag), low outside, with noise.
    fn probs(speech: &[(u32, u32)], minutes: u32, seed: u64) -> Vec<u8> {
        let mut r = Lcg(seed);
        let n = (minutes * MIN / 10) as usize;
        let mut out: Vec<u8> = (0..n).map(|_| r.below(90) as u8).collect();
        let lag = LAG_MS as u32 / 10;
        for &(s, e) in speech {
            let (from, to) = ((s / 10 + lag) as usize, ((e / 10 + lag) as usize).min(n));
            for v in &mut out[from.min(to)..to] {
                *v = 150 + r.below(105) as u8;
            }
        }
        out
    }

    /// Observed over the media `minutes` ranges.
    fn heard(probs: &[u8], minutes: &[(u32, u32)]) -> Heard {
        let observed: Vec<bool> = (0..probs.len())
            .map(|f| {
                minutes
                    .iter()
                    .any(|&(a, b)| (a * 6_000..b * 6_000).contains(&(f as u32)))
            })
            .collect();
        Heard::new(probs, &observed)
    }

    /// The cues of a subtitle that fits at `t * ratio + offset_ms`.
    fn moved(cues: &[(u32, u32)], ratio: f64, offset_ms: i64) -> Vec<(u32, u32)> {
        let back = |t: u32| ((f64::from(t) - offset_ms as f64) / ratio).round().max(0.0) as u32;
        cues.iter().map(|&(s, e)| (back(s), back(e))).collect()
    }

    fn fixed(ratio: f64, offset_ms: i32) -> Verdict {
        Verdict::Fixed { ratio, offset_ms }
    }

    /// Code review r2 (r1 #10's remainder): the peak search scores each
    /// offset on the cues it covers, so coverage differs between offsets
    /// most where observed audio comes in short runs. Over runs of 20 to
    /// 60 s, weak speech and a loose subtitle (40% of lines missing, the
    /// rest padded, a third more that are not spoken), the best map is the
    /// true one and no verdict is wrong; an unrelated subtitle is never
    /// fixed. Only the rescoring of the maps compared uses common support.
    #[test]
    fn short_observed_runs_never_move_the_peak() {
        for seed in 0..20u64 {
            let speech = film(40, seed);
            let mut r = Lcg(seed + 99);
            let p: Vec<u8> = probs(&speech, 40, seed + 1_000)
                .into_iter()
                .map(|v| match v {
                    150.. => 70 + r.below(110) as u8,
                    _ => r.below(120) as u8,
                })
                .collect();
            let (mut observed, mut f) = (vec![false; p.len()], 0usize);
            while f < p.len() {
                let len = 2_000 + r.below(4_000) as usize;
                observed[f..(f + len).min(p.len())].fill(true);
                f += len + 1_000 + r.below(8_000) as usize;
            }
            let h = Heard::new(&p, &observed);
            for off in [-45_000i64, -7_000, 2_350, 30_000] {
                let mut cues = Vec::new();
                for (s, e) in moved(&speech, 1.0, off) {
                    if r.below(10) < 6 {
                        let (early, late) = (r.below(600), r.below(900));
                        cues.push((s.saturating_sub(early), e + late));
                    }
                }
                for _ in 0..cues.len() / 3 {
                    let t = r.below(40 * MIN);
                    cues.push((t, t + 1_000 + r.below(2_000)));
                }
                cues.sort_unstable();
                let m = measure(&h, &cues, None).unwrap();
                let near = |found: i64| (found - off).abs() <= AUDIO_FITS_MS;
                assert!(near(m.offset_ms - LAG_MS), "seed {seed} off {off}: {m:?}");
                match assess(&h, &cues, None).verdict {
                    Verdict::Unsure => {}
                    Verdict::Fixed { offset_ms, .. } => {
                        assert!(near(offset_ms.into()), "seed {seed} off {off}: {offset_ms}");
                    }
                    Verdict::Fits => panic!("seed {seed} off {off}: fits"),
                }
            }
            let unrelated = film(40, seed + 500);
            assert_eq!(assess(&h, &unrelated, None).verdict, Verdict::Unsure);
        }
    }

    #[test]
    fn spoken_cues_drop_markup_merge_and_cap() {
        let vtt = "WEBVTT\n\n00:00:01.000 --> 00:00:03.000\nHello\n\n\
                   00:00:02.500 --> 00:00:04.000\nthere\n\n\
                   00:00:10.000 --> 00:00:12.000\n[door slams]\n\n\
                   00:00:20.000 --> 00:00:45.000\nA very long line\n";
        assert_eq!(speech_cues(vtt), vec![(1_000, 4_000), (20_000, 30_000)]);
    }

    #[test]
    fn the_25_family_ratio_comes_from_the_frame_rate() {
        let ntsc = 24_000.0 / 1001.0;
        assert_eq!(r25(25.0), Some(ntsc / 25.0));
        assert_eq!(r25(23.976), Some(25.0 / ntsc));
        assert_eq!(r25(24.0), Some(25.0 / 24.0));
        assert_eq!(r25(24.011), Some(25.0 / 24.0), "within 0.05%");
        assert_eq!(r25(25.02), None, "0.08% off");
        assert_eq!(r25(29.97), None);
    }

    #[test]
    fn a_subtitle_in_sync_fits_after_the_lag() {
        let speech = film(30, 1);
        let h = heard(&probs(&speech, 30, 2), &[(0, 20)]);
        let m = measure(&h, &speech, None).unwrap();
        assert_eq!(m.offset_ms, LAG_MS, "found late by the detector's lag");
        // Only cues inside observed frames under every compared map count.
        let heard_cues = speech
            .iter()
            .filter(|c| c.1 <= 20 * MIN - LAG_MS as u32)
            .count();
        assert!(
            m.cues <= heard_cues && m.cues + 20 > heard_cues,
            "{} of {heard_cues}",
            m.cues
        );
        assert_eq!(assess(&h, &speech, None).verdict, Verdict::Fits);
    }

    #[test]
    fn a_late_subtitle_is_fixed_once_two_windows_agree() {
        let speech = film(30, 3);
        let p = probs(&speech, 30, 4);
        let late = moved(&speech, 1.0, -7_000);
        assert_eq!(
            assess(&heard(&p, &[(0, 20)]), &late, None).verdict,
            fixed(1.0, -7_000)
        );
        let early = moved(&speech, 1.0, 2_350);
        assert_eq!(
            assess(&heard(&p, &[(0, 20)]), &early, None).verdict,
            fixed(1.0, 2_350)
        );
        // One window only (6 observed minutes): undecided.
        assert_eq!(
            assess(&heard(&p, &[(0, 6)]), &late, None).verdict,
            Verdict::Unsure
        );
        // Two windows 5 minutes apart are not disjoint enough.
        assert_eq!(
            assess(&heard(&p, &[(0, 11)]), &late, None).verdict,
            Verdict::Unsure
        );
    }

    /// Code review r2 (the Fire TV): a play resumed at 2 h 30 holds only
    /// the frames it heard, and decides as the same audio heard from the
    /// start does.
    #[test]
    fn a_late_resume_holds_what_it_heard() {
        let speech = film(30, 3);
        let p = probs(&speech, 30, 4);
        let late = moved(&speech, 1.0, -7_000);
        let early = heard(&p, &[(0, 20)]);
        let lead = 150 * 6_000;
        let resumed: Vec<u8> = std::iter::repeat_n(0, lead)
            .chain(p.iter().copied())
            .collect();
        let observed: Vec<bool> = (0..resumed.len())
            .map(|f| (lead..lead + 20 * 6_000).contains(&f))
            .collect();
        let h = Heard::new(&resumed, &observed);
        assert_eq!(h.frames(), lead..lead + 20 * 6_000);
        // The scorer's copy is only the hull: the same timeline, frame for frame.
        let hull = Heard::hull(&observed);
        let copied = Heard::at(hull.start, &resumed[hull.clone()], &observed[hull]);
        assert_eq!(
            (copied.frames(), &copied.speech, &copied.observed),
            (h.frames(), &h.speech, &h.observed)
        );
        let shifted: Vec<(u32, u32)> = late
            .iter()
            .map(|&(s, e)| (s + 150 * MIN, e + 150 * MIN))
            .collect();
        assert_eq!(assess(&h, &shifted, None), assess(&early, &late, None));
        assert_eq!(assess(&h, &shifted, None).verdict, fixed(1.0, -7_000));
        let window = windows(&h, &shifted, 1.0, -7_000 + LAG_MS);
        assert_eq!(window.first().map(|w| w.start), Some(lead));
    }

    #[test]
    fn a_seek_leaves_two_windows_far_apart() {
        let speech = film(120, 5);
        let p = probs(&speech, 120, 6);
        let late = moved(&speech, 1.0, -12_000);
        let h = heard(&p, &[(0, 6), (40, 46)]);
        let starts: Vec<usize> = windows(&h, &late, 1.0, -12_000 + LAG_MS)
            .iter()
            .map(|w| w.start)
            .collect();
        assert_eq!(starts, vec![0, 40 * 6_000]);
        assert_eq!(assess(&h, &late, None).verdict, fixed(1.0, -12_000));
    }

    #[test]
    fn a_frame_rate_conversion_takes_the_25_family_ratio() {
        let speech = film(40, 7);
        let p = probs(&speech, 40, 8);
        let ratio = 25.0 / (24_000.0 / 1001.0);
        let converted = moved(&speech, ratio, 500);
        let h = heard(&p, &[(0, 25)]);
        assert_eq!(
            assess(&h, &converted, r25(23.976)).verdict,
            fixed(ratio, 500)
        );
        // Its cues are the ones inside the heard frames under every map
        // compared: both ratios' best and rival, and leaving it alone.
        let m = measure(&h, &converted, r25(23.976)).unwrap();
        let all = h.frames();
        let near = reachable(&converted, &[1.0, ratio], h.span(all.clone()).unwrap());
        let p = h.prefix(all);
        let (one, at) = (frames_at(&near, 1.0), frames_at(&near, ratio));
        let (plain, conv) = (search(&p, &one).unwrap(), search(&p, &at).unwrap());
        let maps = [
            (&one, LAG_MS / 10),
            (&one, plain.best.0),
            (&one, plain.rival().unwrap()),
            (&at, conv.best.0),
            (&at, conv.rival().unwrap()),
        ];
        assert_eq!(m.cues, support(&p, &maps).len());
        assert!(m.cues < support(&p, &maps[..3]).len());
        // Without the video's rate only ratio 1 is searched.
        assert_eq!(assess(&h, &converted, None).verdict, Verdict::Unsure);
        // In sync, the 25-family ratio does not win.
        assert_eq!(assess(&h, &speech, r25(23.976)).verdict, Verdict::Fits);
    }

    #[test]
    fn an_unrelated_subtitle_is_refused() {
        let speech = film(40, 9);
        let p = probs(&speech, 40, 10);
        let other = film(40, 11);
        let h = heard(&p, &[(0, 25)]);
        assert_eq!(assess(&h, &other, r25(25.0)).verdict, Verdict::Unsure);
    }

    #[test]
    fn a_cut_release_is_refused_once_both_sides_are_heard() {
        let speech = film(60, 12);
        let p = probs(&speech, 60, 13);
        let cut: Vec<(u32, u32)> = speech
            .iter()
            .map(|&(s, e)| {
                if s < 30 * MIN {
                    (s + 3_000, e + 3_000)
                } else {
                    (s + 9_000, e + 9_000)
                }
            })
            .collect();
        assert_eq!(
            assess(&heard(&p, &[(0, 60)]), &cut, None).verdict,
            Verdict::Unsure
        );
    }

    #[test]
    fn a_window_that_contradicts_before_the_commit_keeps_it_from_ever_happening() {
        let speech = film(45, 14);
        let p = probs(&speech, 45, 15);
        let cut: Vec<(u32, u32)> = speech
            .iter()
            .map(|&(s, e)| {
                if s < 8 * MIN {
                    (s + 3_000, e + 3_000)
                } else {
                    (s + 9_000, e + 9_000)
                }
            })
            .collect();
        let mut evaluations = Evaluations::default();
        for minute in (5..=44).step_by(3) {
            let committed = evaluations.evaluate(&heard(&p, &[(0, minute)]), &cut, None);
            assert!(
                !matches!(committed, Some(Verdict::Fixed { .. })),
                "{minute}: {committed:?}"
            );
        }
    }

    #[test]
    fn a_commit_is_withdrawn_when_a_later_window_contradicts_it() {
        let speech = film(50, 16);
        let p = probs(&speech, 50, 17);
        let cut: Vec<(u32, u32)> = speech
            .iter()
            .map(|&(s, e)| {
                if s < 26 * MIN {
                    (s + 3_000, e + 3_000)
                } else {
                    (s + 15_000, e + 15_000)
                }
            })
            .collect();
        let mut evaluations = Evaluations::default();
        let committed = (15..=25)
            .find_map(|minute| evaluations.evaluate(&heard(&p, &[(0, minute)]), &cut, None));
        assert_eq!(committed, Some(fixed(1.0, -3_000)));
        let committed = committed.unwrap();
        assert!(!contradicted(&heard(&p, &[(0, 25)]), &cut, committed));
        assert!(contradicted(&heard(&p, &[(0, 40)]), &cut, committed));
    }

    #[test]
    fn two_evaluations_confirm_only_with_new_spoken_cues_between_them() {
        let speech = film(30, 18);
        let p = probs(&speech, 30, 19);
        let late = moved(&speech, 1.0, -4_000);
        let h = heard(&p, &[(0, 20)]);
        let mut evaluations = Evaluations::default();
        assert_eq!(evaluations.evaluate(&h, &late, None), None);
        assert_eq!(evaluations.evaluate(&h, &late, None), None, "no new cues");
        assert_eq!(
            evaluations.evaluate(&heard(&p, &[(0, 22)]), &late, None),
            Some(fixed(1.0, -4_000))
        );
    }

    #[test]
    fn a_repeating_pattern_has_no_lone_peak() {
        // Lines every 4 s exactly: every 4 s shift scores the same.
        let speech: Vec<(u32, u32)> = (0..400)
            .map(|i| (2_000 + i * 4_000, 4_000 + i * 4_000))
            .collect();
        let p = probs(&speech, 30, 20);
        let late = moved(&speech, 1.0, -8_000);
        let h = heard(&p, &[(0, 25)]);
        assert!(measure(&h, &late, None).unwrap().lone < 1.2);
        assert_eq!(assess(&h, &late, None).verdict, Verdict::Unsure);
    }

    #[test]
    fn a_runner_up_at_or_below_zero_refuses() {
        // Clean speech and silence, lines 130 s apart: no offset in reach but
        // the right one meets any speech, so every rival scores 0.
        let speech: Vec<(u32, u32)> = (0..33)
            .map(|i| (5_000 + i * 130_000, 6_000 + i * 130_000))
            .collect();
        let n = 75 * 6_000;
        let lag = (LAG_MS / 10) as usize;
        let p: Vec<u8> = (0..n)
            .map(|f| {
                u8::from(
                    speech
                        .iter()
                        .any(|&(s, e)| (s as usize / 10 + lag..e as usize / 10 + lag).contains(&f)),
                ) * 255
            })
            .collect();
        let h = Heard::new(&p, &vec![true; n]);
        assert_eq!(measure(&h, &speech, None).unwrap().lone, 0.0);
        assert_eq!(assess(&h, &speech, None).verdict, Verdict::Unsure);
    }

    #[test]
    fn each_gate_refuses_on_its_own() {
        let good = Measure {
            ratio: 1.0,
            offset_ms: 0,
            score: 0.3,
            lone: LONE_PEAK,
            z: Z_FLOOR,
            cues: MIN_CUES,
        };
        assert!(passes(&good));
        assert!(!passes(&Measure {
            cues: MIN_CUES - 1,
            ..good
        }));
        assert!(!passes(&Measure {
            lone: LONE_PEAK - 0.01,
            ..good
        }));
        assert!(!passes(&Measure {
            z: Z_FLOOR - 0.01,
            ..good
        }));
    }

    #[test]
    fn the_fits_band_and_the_grid() {
        let speech = film(30, 21);
        let p = probs(&speech, 30, 22);
        let h = heard(&p, &[(0, 20)]);
        let inside = moved(&speech, 1.0, -(AUDIO_FITS_MS - 60));
        assert_eq!(assess(&h, &inside, None).verdict, Verdict::Fits);
        let outside = moved(&speech, 1.0, -(AUDIO_FITS_MS + 130));
        assert_eq!(
            assess(&h, &outside, None).verdict,
            fixed(1.0, -(AUDIO_FITS_MS as i32 + 150)),
            "on the 50 ms grid"
        );
    }

    #[test]
    fn a_window_votes_by_its_own_peak() {
        let speech = film(30, 23);
        let p = probs(&speech, 30, 24);
        let late = moved(&speech, 1.0, -6_000);
        let h = heard(&p, &[(0, 20)]);
        let at = |offset: i64| {
            windows(&h, &late, 1.0, offset + LAG_MS)
                .iter()
                .map(|w| w.vote)
                .collect::<Vec<_>>()
        };
        assert_eq!(at(-6_000), vec![Vote::Agrees; 4]);
        assert_eq!(at(-6_000 + AUDIO_FITS_MS + 300), vec![Vote::Contradicts; 4]);
        // Music: no spoken cue in the window, so it does not vote.
        let silent: Vec<(u32, u32)> = late.iter().copied().filter(|&(s, _)| s > 6 * MIN).collect();
        let first = windows(&h, &silent, 1.0, -6_000 + LAG_MS)[0];
        assert_eq!(first.vote, Vote::Neutral);
        // Fewer than 10 spoken cues: no vote either.
        let few: Vec<(u32, u32)> = late
            .iter()
            .copied()
            .enumerate()
            .filter(|&(i, (s, _))| s > 6 * MIN || i % 8 == 0)
            .map(|(_, c)| c)
            .collect();
        assert!((5..10).contains(&few.iter().filter(|c| c.0 < 5 * MIN).count()));
        assert_eq!(
            windows(&h, &few, 1.0, -6_000 + LAG_MS)[0].vote,
            Vote::Neutral
        );
    }

    #[test]
    fn a_window_without_a_lone_peak_does_not_agree() {
        // Lines every 4 s exactly, inside the observed window with silence
        // around them: one period away scores almost as well.
        let speech: Vec<(u32, u32)> = (0..60)
            .map(|i| (30_000 + i * 4_000, 32_000 + i * 4_000))
            .collect();
        let p = probs(&speech, 6, 25);
        let h = heard(&p, &[(0, 5)]);
        let votes: Vec<Vote> = windows(&h, &speech, 1.0, LAG_MS)
            .iter()
            .map(|w| w.vote)
            .collect();
        assert_eq!(votes, vec![Vote::Neutral]);
    }

    /// Speech 3 s in every 10 s, and its subtitle with lines that meet no
    /// speech in the minute before a seek (minutes 3 to 5 not heard). The
    /// right map covers those lines; a map 30 to 60 s off hides them in
    /// the gap. Compared on the cues both maps cover, it is no better, so
    /// the window never vetoes the right map.
    #[test]
    fn a_window_compares_maps_on_the_cues_both_cover() {
        let speech: Vec<(u32, u32)> = (0..42)
            .map(|k| (k * 10_000 + 2_000, k * 10_000 + 5_000))
            .collect();
        let unmatched = (12..18).map(|k| (k * 10_000 + 5_200, k * 10_000 + 11_800));
        let mut cues: Vec<(u32, u32)> = speech.iter().copied().chain(unmatched).collect();
        cues.sort_unstable();
        let p = probs(&speech, 8, 32);
        let h = heard(&p, &[(0, 3), (5, 7)]);
        let votes: Vec<Vote> = windows(&h, &cues, 1.0, LAG_MS)
            .iter()
            .map(|w| w.vote)
            .collect();
        assert_eq!(votes.len(), 1);
        assert_ne!(votes[0], Vote::Contradicts);
    }

    /// A subtitle in sync, heard for 20 s before a seek, with four short
    /// lines that meet no speech at the end of what was heard. The
    /// 25-family map pushes them past the heard frames and scored better
    /// on what it still covered; on the cues both maps cover, ratio 1 wins.
    #[test]
    fn the_ratio_is_chosen_on_the_cues_both_maps_cover() {
        let speech = film(10, 134);
        let p = probs(&speech, 10, 234);
        let (a, b) = (120_000u32, 140_000u32);
        let observed: Vec<bool> = (0..p.len() as u32)
            .map(|f| (a / 10..b / 10).contains(&f))
            .collect();
        let h = Heard::new(&p, &observed);
        let mut cues = speech.clone();
        for k in 0..4 {
            let e = b - LAG_MS as u32 - 50 - k * 400;
            cues.push((e - 300, e));
        }
        cues.sort_unstable();
        let m = measure(&h, &cues, r25(23.976)).unwrap();
        assert_eq!(m.ratio, 1.0);
        assert_eq!(m.offset_ms, LAG_MS);
    }

    /// Five minutes of music after ten of dialogue: the speech no longer
    /// follows the right map's cues, and the best of every offset is noise
    /// with no lone peak. That window does not contradict the right map.
    #[test]
    fn a_window_without_a_lone_peak_does_not_contradict() {
        let speech = film(15, 35);
        let mut p = probs(&speech, 15, 36);
        let mut r = Lcg(37);
        for v in &mut p[10 * 6_000..] {
            *v = r.below(256) as u8;
        }
        let h = heard(&p, &[(0, 15)]);
        let votes: Vec<Vote> = windows(&h, &speech, 1.0, LAG_MS)
            .iter()
            .map(|w| w.vote)
            .collect();
        assert_eq!(votes[..2], [Vote::Agrees; 2]);
        assert_eq!(votes[2], Vote::Neutral);
        let committed = fixed(1.0, 0);
        assert!(!contradicted(&h, &speech, committed));
    }

    /// Lines every 10 s with lines that meet no speech in the minute
    /// before a seek: the window's rival hides those lines in the gap.
    /// Scored on its own cues the rival looked weak, so a peak 2 s off the
    /// map seemed to stand alone and contradict; on the cues all three
    /// maps cover it does not stand alone.
    #[test]
    fn a_window_judges_its_lone_peak_on_the_cues_all_maps_cover() {
        let mut r = Lcg(17);
        let speech: Vec<(u32, u32)> = (0..48)
            .map(|k| {
                let s = k * 10_000 + 1_000 + r.below(2_500);
                (s, s + 3_333)
            })
            .collect();
        let mut cues = speech.clone();
        let mut t = 2 * MIN;
        while t + 600 < 3 * MIN {
            cues.push((t + 50, t + 550));
            t += 5_000 + r.below(800);
        }
        let cues = spans(
            cues.iter()
                .map(|&(a, b)| (u64::from(a), u64::from(b)))
                .collect(),
        );
        let h = heard(&probs(&speech, 8, 1_017), &[(0, 3), (4, 6)]);
        let votes = windows(&h, &cues, 1.0, LAG_MS + 2_000);
        assert_eq!(votes.len(), 1);
        assert_eq!(votes[0].vote, Vote::Neutral);
    }

    /// A window with 10 lines, two of them at its edges: the map covers
    /// all 10, the window's own peak and rival push the edge lines out.
    /// Fewer than 10 lines are covered by every map compared: no vote.
    #[test]
    fn a_window_counts_the_lines_every_map_covers() {
        let speech = film(6, 1);
        let mut r = Lcg(100);
        let keep = 10 + r.below(5);
        let inside: Vec<(u32, u32)> = speech
            .iter()
            .copied()
            .filter(|c| c.1 < 5 * MIN - 200)
            .collect();
        let n = inside.len();
        let mut cues = vec![inside[0], inside[1], inside[n - 1], inside[n - 2]];
        while (cues.len() as u32) < keep {
            cues.push(inside[r.below(n as u32) as usize]);
            cues.sort_unstable();
            cues.dedup();
        }
        let h = heard(&probs(&speech, 6, 8), &[(0, 5)]);
        let p = h.prefix(0..30_000);
        let at = frames_at(&cues, 1.0);
        assert!(support(&p, &[(&at, LAG_MS / 10)]).len() >= WINDOW_MIN_CUES);
        let votes = windows(&h, &cues, 1.0, LAG_MS);
        assert_eq!(votes.len(), 1);
        assert_eq!(votes[0].vote, Vote::Neutral);
    }
}
