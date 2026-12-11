//! Automatic subtitle timing (plans/2026-12-08-subtitle-auto-timing.md 4).
//!
//! A subtitle is timed against a reference: when the playing file's own
//! lines start (its text track's index), or a subtitle made for this file.
//! Only line starts count, so a reference in another language with other
//! line breaks works: a line starts with its speech in every language.
//! The answer maps a candidate time `t` to `t * ratio + offset`, and is given
//! only when it is clear; a subtitle that already fits is left alone.

use crate::subtitles::cue;

/// Frame-rate conversions a subtitle may need: none, then 24 against 23.976,
/// 25 against 23.976 and 25 against 24, both ways.
const RATIOS: [f64; 7] = [
    1.0,
    24.0 / (24_000.0 / 1001.0),
    (24_000.0 / 1001.0) / 24.0,
    25.0 / (24_000.0 / 1001.0),
    (24_000.0 / 1001.0) / 25.0,
    25.0 / 24.0,
    24.0 / 25.0,
];

/// How far a subtitle may be off: a minute either way.
const MAX_OFFSET_MS: i64 = 60_000;
/// Offsets tried, and the distance at which a line start meets a reference
/// start.
const STEP_MS: i64 = 100;
pub(crate) const MATCH_MS: i64 = 250;
/// Starts closer than this are one line (ASS layers, a line split in two).
const SAME_LINE_MS: u32 = 100;
/// The fewest lines a subtitle and its reference need.
const MIN_LINES: usize = 20;
/// The best map must beat the best one more than a second away by this
/// share of lines: a lone peak, not one of many.
const MARGIN: f64 = 0.15;
const FAR_MS: i64 = 1_000;
/// Windows of the film each vote on the map: the first and the last lines,
/// and every five minutes with enough lines. A window votes against when
/// another offset explains it clearly better (a cut, a recap, another
/// release); lines that meet nothing (signs a translation spells out, a
/// song) do not vote against.
const WINDOW_MS: i64 = 300_000;
const WINDOW_VOTES_FROM: usize = 8;
const END_WINDOW_LINES: usize = 20;
/// A window's own best offset, more than twice [`MATCH_MS`] from the film's
/// map, must beat it by this share and reach [`WINDOW_CLEAR`] to vote against
/// it (a drift the map splits shows as its ends wanting other offsets).
const WINDOW_MARGIN: f64 = 0.25;
const WINDOW_CLEAR: f64 = 0.5;
/// A window the map leaves mostly unmatched (under [`UNMATCHED`]) may be a
/// scene moved further than a minute (a cut or an added scene): it searches
/// ten minutes either way, and votes against at [`FAR_CLEAR`] when that
/// beats the map by [`FAR_MARGIN`].
const UNMATCHED: f64 = 0.3;
const FAR_REACH_MS: i64 = 600_000;
const FAR_CLEAR: f64 = 0.6;
const FAR_MARGIN: f64 = 0.4;
/// A ratio other than 1 must beat every other ratio by this share: a drift
/// no known conversion explains comes closest to one of them by little.
const RATIO_MARGIN: f64 = 0.15;
/// A map closer to nothing than this means the subtitle fits.
pub(crate) const FITS_MS: i64 = 200;
/// The steppers' grid: an offset lands on it so Reset meets it exactly.
const GRID_MS: i64 = 50;
/// A partial reference (`decide_partial`) applies only once two windows
/// agree on the map, each with this many lines that meet, their starts at
/// least ten minutes apart: one stretch of film, or a recap two edits
/// share, never decides alone.
const AGREEING_LINES: usize = 10;
const AGREEING_APART_MS: i64 = 600_000;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Verdict {
    /// The subtitle fits the reference as it is.
    Fits,
    /// It fits at `t * ratio + offset_ms`.
    Fixed { ratio: f64, offset_ms: i32 },
    /// No clear answer: leave it.
    Unsure,
}

/// When a WebVTT's lines start, in ms: sorted, lines that are only
/// hearing-impaired markup left out ("[door slams]", "♪"), the starts of one
/// line merged.
pub fn line_starts(vtt: &str) -> Vec<u32> {
    let mut starts: Vec<u32> = vtt
        .split("\n\n")
        .filter_map(cue)
        .filter(|(_, _, text)| spoken(text))
        .filter_map(|(start, _, _)| u32::try_from(start).ok())
        .collect();
    starts.sort_unstable();
    one_per_line(starts)
}

/// When a WebVTT's spoken lines are drawn, in ms: the cues `line_starts`
/// counts, as `(start, end)`, sorted by start.
pub fn line_spans(vtt: &str) -> Vec<(u32, u32)> {
    let mut spans: Vec<(u32, u32)> = vtt
        .split("\n\n")
        .filter_map(cue)
        .filter(|(_, _, text)| spoken(text))
        .filter_map(|(start, end, _)| Some((u32::try_from(start).ok()?, u32::try_from(end).ok()?)))
        .collect();
    spans.sort_unstable();
    spans
}

/// When every cue of a WebVTT is drawn, sound cues ([MUSIC]) too, in ms,
/// sorted by start.
pub(crate) fn cue_spans(vtt: &str) -> Vec<(u32, u32)> {
    let mut spans: Vec<(u32, u32)> = vtt
        .split("\n\n")
        .filter_map(cue)
        .filter_map(|(start, end, _)| Some((u32::try_from(start).ok()?, u32::try_from(end).ok()?)))
        .collect();
    spans.sort_unstable();
    spans
}

/// The known ratio nearest `ratio` (within 1e-4), else 1: a ratio sent back
/// by an app as a 32-bit float, or read from memory, means one of these.
pub fn known_ratio(ratio: f64) -> f64 {
    RATIOS
        .into_iter()
        .find(|r| (r - ratio).abs() < 1e-4)
        .unwrap_or(1.0)
}

/// The map from `candidate` starts to `reference` starts, when there is a
/// clear one.
pub fn decide(reference: &[u32], candidate: &[u32]) -> Verdict {
    let reference = one_per_line(reference.to_vec());
    if reference.len() < MIN_LINES || candidate.len() < MIN_LINES {
        return Verdict::Unsure;
    }
    let refs: Vec<i64> = reference.iter().map(|&s| i64::from(s)).collect();
    let floor = chance_floor(&refs);
    let fits: Vec<Fit> = RATIOS
        .iter()
        .filter_map(|&ratio| fit(&refs, candidate, ratio))
        .collect();
    // Ties keep the first, ratio 1: equal shares say no conversion is needed.
    let Some(&chosen) = fits
        .iter()
        .reduce(|a, b| if b.share > a.share { b } else { a })
    else {
        return Verdict::Unsure;
    };
    let runner_up = fits
        .iter()
        .filter(|f| f.ratio != chosen.ratio)
        .map(|f| f.share)
        .fold(0.0, f64::max);
    if chosen.ratio != 1.0 && chosen.share - runner_up < RATIO_MARGIN {
        return Verdict::Unsure;
    }
    if !confident(&refs, candidate, &chosen, floor) {
        return Verdict::Unsure;
    }
    verdict_at(chosen.ratio, chosen.offset_ms)
}

/// The verdict for a clear map: it fits, or it lands on the steppers' grid.
fn verdict_at(ratio: f64, offset_ms: i64) -> Verdict {
    if ratio == 1.0 && offset_ms.abs() < FITS_MS {
        return Verdict::Fits;
    }
    let offset = (offset_ms as f64 / GRID_MS as f64).round() as i64 * GRID_MS;
    // Refined past the minute the steppers reach: Reset could never meet it.
    if offset.abs() > MAX_OFFSET_MS {
        return Verdict::Unsure;
    }
    Verdict::Fixed {
        ratio,
        offset_ms: offset as i32,
    }
}

/// `decide` for a reference known only over the `observed` spans (ms) of
/// the film: blocks read from what was served, or speech heard
/// (plans/2026-12-11-subtitle-timing-v2.md decision 9). Every map in the
/// running (no change, each ratio's best, the leading ratio's other peaks)
/// is scored on the same candidate lines, those every one of them lands
/// inside the observed spans, so no map gains by pushing its misses out of
/// sight. Chance is reckoned over the observed time, windows vote only on
/// what was observed and never search past the minute, and a map applies
/// only once two windows ten minutes apart agree on it.
pub fn decide_partial(observed: &[(u32, u32)], reference: &[u32], candidate: &[u32]) -> Verdict {
    let reference = one_per_line(reference.to_vec());
    if reference.len() < MIN_LINES || candidate.len() < MIN_LINES {
        return Verdict::Unsure;
    }
    let refs: Vec<i64> = reference.iter().map(|&s| i64::from(s)).collect();
    let spans = merged(observed);
    let maps = rivals(&refs, candidate);
    let support: Vec<u32> = candidate
        .iter()
        .copied()
        .filter(|&c| maps.iter().all(|m| inside(&spans, m.at(c))))
        .collect();
    if support.len() < MIN_LINES {
        return Verdict::Unsure;
    }
    let scored: Vec<(Map, f64)> = maps
        .iter()
        .map(|&m| (m, share(&refs, &m.times(&support), 0)))
        .collect();
    // Ties keep the first: no change, then ratio 1.
    let Some(&(chosen, best)) = scored.iter().reduce(|a, b| if b.1 > a.1 { b } else { a }) else {
        return Verdict::Unsure;
    };
    let best_where = |keep: &dyn Fn(&Map) -> bool| {
        scored
            .iter()
            .filter(|(m, _)| keep(m))
            .map(|(_, s)| *s)
            .fold(0.0, f64::max)
    };
    let other_ratio = best_where(&|m| m.ratio != chosen.ratio);
    let far =
        best_where(&|m| m.ratio == chosen.ratio && (m.offset_ms - chosen.offset_ms).abs() > FAR_MS);
    let met = (best * support.len() as f64).round() as usize;
    let observed_ms: i64 = spans.iter().map(|(a, b)| b - a).sum();
    if (chosen.ratio != 1.0 && best - other_ratio < RATIO_MARGIN)
        || met < MIN_LINES
        || best < floor_over(refs.len(), observed_ms)
        || best - far < MARGIN
    {
        return Verdict::Unsure;
    }
    let mut times = chosen.times(&support);
    times.sort_unstable();
    if !windows_apart_agree(&refs, &times) {
        return Verdict::Unsure;
    }
    verdict_at(chosen.ratio, chosen.offset_ms)
}

/// A window of what is observed is clearly better explained by another
/// offset than by the committed `ratio` and `offset_ms`: the commit was
/// wrong there (a cut, another edit) and is withdrawn.
pub fn contradicts(
    observed: &[(u32, u32)],
    reference: &[u32],
    candidate: &[u32],
    ratio: f64,
    offset_ms: i32,
) -> bool {
    let refs: Vec<i64> = one_per_line(reference.to_vec())
        .iter()
        .map(|&s| i64::from(s))
        .collect();
    let spans = merged(observed);
    let map = Map {
        ratio,
        offset_ms: i64::from(offset_ms),
    };
    let mut times: Vec<i64> = map
        .times(candidate)
        .into_iter()
        .filter(|&t| inside(&spans, t))
        .collect();
    times.sort_unstable();
    windows(&times).any(|part| window_vetoes(&refs, part))
}

/// One map a candidate time may take: `t * ratio + offset_ms`.
#[derive(Debug, Clone, Copy)]
struct Map {
    ratio: f64,
    offset_ms: i64,
}

impl Map {
    fn at(&self, t: u32) -> i64 {
        (f64::from(t) * self.ratio).round() as i64 + self.offset_ms
    }

    fn times(&self, candidate: &[u32]) -> Vec<i64> {
        candidate.iter().map(|&c| self.at(c)).collect()
    }
}

/// The maps a partial reference weighs: no change first, the best peak of
/// each ratio, and every peak of the ratio whose best peak is strongest.
fn rivals(refs: &[i64], candidate: &[u32]) -> Vec<Map> {
    let peaked: Vec<(f64, Vec<(i64, f64)>)> = RATIOS
        .iter()
        .map(|&ratio| {
            let mapped = Map {
                ratio,
                offset_ms: 0,
            }
            .times(candidate);
            let mut found = peaks(refs, &mapped, MAX_OFFSET_MS);
            found.sort_by(|a, b| b.1.total_cmp(&a.1));
            (ratio, found)
        })
        .collect();
    // Ties keep the first, ratio 1.
    let lead = peaked
        .iter()
        .filter(|(_, found)| !found.is_empty())
        .reduce(|a, b| if b.1[0].1 > a.1[0].1 { b } else { a })
        .map(|(ratio, _)| *ratio);
    let mut maps = vec![Map {
        ratio: 1.0,
        offset_ms: 0,
    }];
    for (ratio, found) in &peaked {
        let take = if Some(*ratio) == lead { found.len() } else { 1 };
        maps.extend(found.iter().take(take).map(|&(offset_ms, _)| Map {
            ratio: *ratio,
            offset_ms,
        }));
    }
    maps
}

/// Spans sorted, overlapping and touching ones joined.
fn merged(spans: &[(u32, u32)]) -> Vec<(i64, i64)> {
    let mut sorted: Vec<(i64, i64)> = spans
        .iter()
        .filter(|(a, b)| b > a)
        .map(|&(a, b)| (i64::from(a), i64::from(b)))
        .collect();
    sorted.sort_unstable();
    let mut out: Vec<(i64, i64)> = Vec::with_capacity(sorted.len());
    for (a, b) in sorted {
        match out.last_mut() {
            Some(last) if a <= last.1 => last.1 = last.1.max(b),
            _ => out.push((a, b)),
        }
    }
    out
}

fn inside(spans: &[(i64, i64)], t: i64) -> bool {
    let i = spans.partition_point(|&(a, _)| a <= t);
    i > 0 && t < spans[i - 1].1
}

/// [`chance_floor`] over the `observed_ms` of film that holds `lines`
/// reference starts, rather than over their first to last.
fn floor_over(lines: usize, observed_ms: i64) -> f64 {
    let chance = (lines as f64 * (2 * MATCH_MS) as f64 / observed_ms.max(1) as f64).min(1.0);
    (chance + 0.2).max(0.5)
}

/// No window vetoes the map, and two windows that agree on it have first
/// lines at least [`AGREEING_APART_MS`] apart (the lines themselves, not
/// the five-minute buckets they fall in). `times` are sorted and mapped.
fn windows_apart_agree(refs: &[i64], times: &[i64]) -> bool {
    let mut agreeing: Vec<i64> = Vec::new();
    for part in windows(times) {
        if window_vetoes(refs, part) {
            return false;
        }
        let met = part
            .iter()
            .filter(|&&t| residual(refs, t).is_some())
            .count();
        if met >= AGREEING_LINES {
            agreeing.push(part[0]);
        }
    }
    match (agreeing.first(), agreeing.last()) {
        (Some(first), Some(last)) => last - first >= AGREEING_APART_MS,
        _ => false,
    }
}

/// The best offset for one ratio, its share of lines that meet, and the best
/// share more than [`FAR_MS`] away from it.
#[derive(Debug, Clone, Copy)]
struct Fit {
    ratio: f64,
    offset_ms: i64,
    share: f64,
    far: f64,
}

fn fit(refs: &[i64], candidate: &[u32], ratio: f64) -> Option<Fit> {
    let mapped: Vec<i64> = candidate
        .iter()
        .map(|&c| (f64::from(c) * ratio).round() as i64)
        .collect();
    let scored = peaks(refs, &mapped, MAX_OFFSET_MS);
    let &(offset_ms, best) = scored.iter().max_by(|a, b| a.1.total_cmp(&b.1))?;
    let far = scored
        .iter()
        .filter(|(o, _)| (o - offset_ms).abs() > FAR_MS)
        .map(|(_, s)| *s)
        .fold(0.0, f64::max);
    Some(Fit {
        ratio,
        offset_ms,
        share: best,
        far,
    })
}

/// The offsets within `reach` either way at which `mapped` lines meet the
/// reference best, each with its exact share: every (line, reference) pair
/// within reach votes for the offsets that would make them meet, and the
/// strongest peaks of that count are read exactly.
fn peaks(refs: &[i64], mapped: &[i64], reach: i64) -> Vec<(i64, f64)> {
    let bins = (2 * reach / STEP_MS + 1) as usize;
    let mut votes = vec![0i32; bins + 1];
    for &m in mapped {
        let lo = refs.partition_point(|&r| r < m - reach - MATCH_MS);
        for &r in refs[lo..]
            .iter()
            .take_while(|&&r| r <= m + reach + MATCH_MS)
        {
            let d = r - m;
            let from = (d - MATCH_MS + reach).div_euclid(STEP_MS).max(0) as usize + 1;
            let to = ((d + MATCH_MS + reach).div_euclid(STEP_MS) as usize).min(bins - 1);
            if from <= to {
                votes[from] += 1;
                votes[to + 1] -= 1;
            }
        }
    }
    let mut count = 0;
    let coarse: Vec<i32> = votes[..bins]
        .iter()
        .map(|v| {
            count += v;
            count
        })
        .collect();
    let offset_of = |bin: usize| bin as i64 * STEP_MS - reach;
    let mut tops: Vec<usize> = (0..bins)
        .filter(|&i| {
            coarse[i] > 0
                && (i == 0 || coarse[i] >= coarse[i - 1])
                && (i + 1 == bins || coarse[i] > coarse[i + 1])
        })
        .collect();
    tops.sort_by_key(|&i| std::cmp::Reverse(coarse[i]));
    tops.truncate(12);
    tops.iter()
        .map(|&i| {
            let offset = refined(refs, mapped, offset_of(i));
            (offset, share(refs, mapped, offset))
        })
        .collect()
}

/// `offset` moved by the median distance from each matched line to its
/// reference start.
fn refined(refs: &[i64], mapped: &[i64], offset: i64) -> i64 {
    let mut residuals: Vec<i64> = mapped
        .iter()
        .filter_map(|&m| residual(refs, m + offset))
        .collect();
    if residuals.is_empty() {
        return offset;
    }
    residuals.sort_unstable();
    offset + residuals[residuals.len() / 2]
}

/// The distance from `t` to the nearest reference start, when they meet.
fn residual(refs: &[i64], t: i64) -> Option<i64> {
    let i = refs.partition_point(|&r| r < t);
    [i.checked_sub(1), Some(i)]
        .into_iter()
        .flatten()
        .filter_map(|j| refs.get(j))
        .map(|&r| r - t)
        .filter(|d| d.abs() <= MATCH_MS)
        .min_by_key(|d| d.abs())
}

/// The share of `mapped` lines that meet a reference start at `offset`.
fn share(refs: &[i64], mapped: &[i64], offset: i64) -> f64 {
    if mapped.is_empty() {
        return 0.0;
    }
    let met = mapped
        .iter()
        .filter(|&&m| residual(refs, m + offset).is_some())
        .count();
    met as f64 / mapped.len() as f64
}

/// The share a map must reach: what chance alone gives (the share of time
/// within reach of a reference start) plus 0.2, and never under one half.
fn chance_floor(refs: &[i64]) -> f64 {
    let span = (refs[refs.len() - 1] - refs[0]).max(1) as f64;
    let chance = (refs.len() as f64 * (2 * MATCH_MS) as f64 / span).min(1.0);
    (chance + 0.2).max(0.5)
}

fn confident(refs: &[i64], candidate: &[u32], fit: &Fit, floor: f64) -> bool {
    let mut mapped: Vec<i64> = candidate
        .iter()
        .map(|&c| (f64::from(c) * fit.ratio).round() as i64 + fit.offset_ms)
        .collect();
    mapped.sort_unstable();
    // At least [`MIN_LINES`] lines meet: a short subtitle of another film
    // can reach any share by chance.
    let met = (fit.share * candidate.len() as f64).round() as usize;
    met >= MIN_LINES
        && fit.share >= floor
        && fit.share - fit.far >= MARGIN
        && windows_agree(refs, &mapped)
}

/// No window of the film is clearly better explained by another offset:
/// the first and last [`END_WINDOW_LINES`] lines, and every five minutes
/// with at least [`WINDOW_VOTES_FROM`] lines. `times` are already mapped.
fn windows_agree(refs: &[i64], times: &[i64]) -> bool {
    let n = times.len();
    let ends = [
        &times[..n.min(END_WINDOW_LINES)],
        &times[n.saturating_sub(END_WINDOW_LINES)..],
    ];
    ends.into_iter().chain(windows(times)).all(|part| {
        let here = share(refs, part, 0);
        let far = || {
            peaks(refs, part, FAR_REACH_MS)
                .into_iter()
                .any(|(offset, own)| {
                    offset.abs() > MAX_OFFSET_MS && own >= FAR_CLEAR && own >= here + FAR_MARGIN
                })
        };
        !window_vetoes(refs, part) && !(here < UNMATCHED && far())
    })
}

/// The five-minute windows of sorted `times` that hold at least
/// [`WINDOW_VOTES_FROM`] lines.
fn windows(times: &[i64]) -> impl Iterator<Item = &[i64]> {
    let mut start = 0;
    std::iter::from_fn(move || {
        while start < times.len() {
            let window = times[start].div_euclid(WINDOW_MS);
            let len = times[start..]
                .iter()
                .take_while(|&&t| t.div_euclid(WINDOW_MS) == window)
                .count();
            let part = &times[start..start + len];
            start += len;
            if len >= WINDOW_VOTES_FROM {
                return Some(part);
            }
        }
        None
    })
}

/// Another offset within the minute explains a window clearly better than
/// the map its `part` is already mapped by.
fn window_vetoes(refs: &[i64], part: &[i64]) -> bool {
    let here = share(refs, part, 0);
    peaks(refs, part, MAX_OFFSET_MS)
        .into_iter()
        .any(|(offset, own)| {
            offset.abs() > 2 * MATCH_MS && own >= WINDOW_CLEAR && own >= here + WINDOW_MARGIN
        })
}

/// Sorted starts with those of one line merged.
fn one_per_line(starts: Vec<u32>) -> Vec<u32> {
    let mut out: Vec<u32> = Vec::with_capacity(starts.len());
    for s in starts {
        if out.last().is_none_or(|&last| s >= last + SAME_LINE_MS) {
            out.push(s);
        }
    }
    out
}

/// A line with words someone says: not only "[door slams]", "(sighs)" or
/// music signs.
pub(crate) fn spoken(text: &str) -> bool {
    let mut depth = 0i32;
    let mut in_tag = false;
    text.chars().any(|c| {
        match c {
            '<' => in_tag = true,
            '>' if in_tag => in_tag = false,
            '[' | '(' if !in_tag => depth += 1,
            ']' | ')' if !in_tag => depth = (depth - 1).max(0),
            _ => return !in_tag && depth == 0 && c.is_alphanumeric(),
        }
        false
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Line starts like dialogue: uneven gaps of 1.5 to 6 s over `minutes`.
    fn dialogue(minutes: u32, seed: u32) -> Vec<u32> {
        let mut t = 2_000u32;
        let mut x = seed;
        let mut out = Vec::new();
        while t < minutes * 60_000 {
            out.push(t);
            x = x.wrapping_mul(1_103_515_245).wrapping_add(12_345);
            t += 1_500 + (x >> 8) % 4_500;
        }
        out
    }

    /// Another subtitle of the same film: most lines, each a little off,
    /// mapped by `ratio` and `offset`.
    fn other(reference: &[u32], ratio: f64, offset: f64, seed: u32) -> Vec<u32> {
        let mut x = seed;
        reference
            .iter()
            .filter_map(|&r| {
                x = x.wrapping_mul(1_103_515_245).wrapping_add(12_345);
                let jitter = f64::from((x >> 8) % 160) - 80.0;
                // About one line in seven is missing or split differently.
                if (x >> 4).is_multiple_of(7) {
                    return None;
                }
                let t = (f64::from(r) - offset + jitter) / ratio;
                (t >= 0.0).then_some(t as u32)
            })
            .collect()
    }

    fn fixed(v: Verdict) -> (f64, i32) {
        match v {
            Verdict::Fixed { ratio, offset_ms } => (ratio, offset_ms),
            other => panic!("expected Fixed, got {other:?}"),
        }
    }

    #[test]
    fn a_subtitle_that_fits_is_left_alone() {
        let reference = dialogue(22, 1);
        assert_eq!(
            decide(&reference, &other(&reference, 1.0, 0.0, 2)),
            Verdict::Fits
        );
        // 150 ms late is within what fits.
        assert_eq!(
            decide(&reference, &other(&reference, 1.0, 150.0, 3)),
            Verdict::Fits
        );
    }

    #[test]
    fn small_and_large_shifts_are_found_to_the_grid() {
        let reference = dialogue(22, 4);
        for shift in [300.0, 2_400.0, -7_000.0, 30_000.0, 45_000.0, -58_000.0] {
            let (ratio, offset) = fixed(decide(&reference, &other(&reference, 1.0, shift, 5)));
            assert_eq!(ratio, 1.0, "shift {shift}");
            assert!(
                (f64::from(offset) - shift).abs() <= 100.0,
                "shift {shift}: {offset}"
            );
            assert_eq!(offset % 50, 0);
        }
    }

    #[test]
    fn a_shift_past_the_minute_is_refused() {
        // The search reaches a little past 60 s; the steppers do not.
        let reference = dialogue(22, 4);
        for shift in [60_200.0, -60_200.0] {
            let verdict = decide(&reference, &other(&reference, 1.0, shift, 5));
            assert_eq!(verdict, Verdict::Unsure, "shift {shift}");
        }
    }

    #[test]
    fn frame_rate_conversions_are_found() {
        let reference = dialogue(44, 6);
        for (i, ratio) in RATIOS.into_iter().enumerate().skip(1) {
            let candidate = other(&reference, ratio, 1_200.0, 7 + i as u32);
            let (found, offset) = fixed(decide(&reference, &candidate));
            assert_eq!(found, ratio, "ratio {ratio}");
            assert!(
                (f64::from(offset) - 1_200.0).abs() <= 100.0,
                "ratio {ratio}: {offset}"
            );
        }
    }

    #[test]
    fn a_drift_no_known_conversion_explains_is_refused() {
        // Sintel: the official French track's line starts, and a DVD-timed
        // Romanian row's, which fits at 0.969 and +10.4 s (alass and
        // ffsubsync agree); 0.96 comes close but is wrong by seconds.
        let reference = [
            107_250, 111_800, 118_000, 121_750, 125_250, 127_500, 129_400, 135_000, 138_000,
            143_400, 148_850, 152_950, 207_250, 210_750, 228_250, 250_350, 265_250, 304_000,
            338_750, 445_850, 452_800, 457_800, 460_850, 557_600, 621_600, 626_200,
        ];
        let candidate = [
            99_996, 104_692, 111_087, 114_959, 118_573, 120_893, 122_853, 128_634, 131_731,
            137_303, 142_925, 147_156, 203_193, 206_802, 224_865, 247_673, 263_048, 303_038,
            338_898, 449_421, 456_595, 461_754, 464_902, 564_745, 630_792, 635_538,
        ];
        assert_eq!(decide(&reference, &candidate), Verdict::Unsure);
    }

    #[test]
    fn another_film_or_episode_is_refused() {
        let reference = dialogue(22, 8);
        for seed in 9..19 {
            assert_eq!(
                decide(&reference, &dialogue(22, seed)),
                Verdict::Unsure,
                "seed {seed}"
            );
        }
    }

    #[test]
    fn a_cut_release_is_refused() {
        // 40 s of the film is missing at 5 minutes: lines after it are 40 s
        // early, the first five minutes fit.
        let reference = dialogue(22, 20);
        let candidate: Vec<u32> = other(&reference, 1.0, 0.0, 21)
            .into_iter()
            .filter_map(|t| match t {
                t if t < 300_000 => Some(t),
                t if t < 340_000 => None,
                t => Some(t - 40_000),
            })
            .collect();
        assert_eq!(decide(&reference, &candidate), Verdict::Unsure);
    }

    #[test]
    fn a_long_cut_with_a_shift_is_refused() {
        // 2.5 s late, and a two-minute scene at 20 minutes is not in the
        // file: lines after it are two minutes further off, out of the
        // offsets a window first searches.
        let reference = dialogue(40, 25);
        let candidate: Vec<u32> = other(&reference, 1.0, 2_500.0, 26)
            .into_iter()
            .map(|t| if t < 1_200_000 { t } else { t + 120_000 })
            .collect();
        assert_eq!(decide(&reference, &candidate), Verdict::Unsure);
    }

    #[test]
    fn a_short_run_of_another_film_is_refused() {
        // 20 lines of another episode reach a high share by chance against
        // a dense reference; too few of them meet.
        for (seed, at) in [(495, 342), (936, 112), (952, 175), (1438, 106), (1447, 319)] {
            let other = dialogue(22, seed + 50_000);
            let run = &other[at..at + 20];
            assert_eq!(
                decide(&dialogue(22, seed), run),
                Verdict::Unsure,
                "seed {seed}"
            );
        }
    }

    #[test]
    fn a_short_subtitle_that_needs_no_conversion_keeps_ratio_one() {
        // Over four minutes ratio 1 and 24/23.976 meet the same lines: the
        // tie goes to no conversion.
        let reference = dialogue(4, 27);
        let (ratio, offset) = fixed(decide(&reference, &other(&reference, 1.0, 2_000.0, 28)));
        assert_eq!(ratio, 1.0);
        assert!((f64::from(offset) - 2_000.0).abs() <= 100.0, "{offset}");
    }

    #[test]
    fn a_subtitle_that_mostly_misses_its_reference_is_refused() {
        // Two lines in three are another film's: a third meet at 0.
        let reference = dialogue(22, 30);
        let stranger = dialogue(22, 31);
        let mut candidate: Vec<u32> = other(&reference, 1.0, 0.0, 32)
            .into_iter()
            .step_by(3)
            .chain(
                stranger
                    .into_iter()
                    .enumerate()
                    .filter(|(i, _)| i % 3 != 0)
                    .map(|(_, t)| t),
            )
            .collect();
        candidate.sort_unstable();
        assert_eq!(decide(&reference, &candidate), Verdict::Unsure);
    }

    #[test]
    fn a_regular_pattern_that_meets_at_many_offsets_is_refused() {
        // A line every 3 s on both sides: every 3 s step fits as well.
        let reference: Vec<u32> = (0..400).map(|i| 5_000 + i * 3_000).collect();
        let candidate: Vec<u32> = reference.iter().map(|t| t + 1_000).collect();
        assert_eq!(decide(&reference, &candidate), Verdict::Unsure);
    }

    #[test]
    fn too_few_lines_are_refused() {
        let reference = dialogue(22, 22);
        let short: Vec<u32> = other(&reference, 1.0, 2_000.0, 23)
            .into_iter()
            .take(19)
            .collect();
        assert_eq!(decide(&reference, &short), Verdict::Unsure);
        assert_eq!(
            decide(&reference[..19], &other(&reference, 1.0, 0.0, 24)),
            Verdict::Unsure
        );
    }

    #[test]
    fn hearing_impaired_lines_do_not_count_and_one_line_counts_once() {
        let vtt = "WEBVTT\n\n00:00:01.000 --> 00:00:02.000\n[door slams]\n\n\
                   00:00:03.000 --> 00:00:04.000\n<i>♪ ♪</i>\n\n\
                   00:00:05.000 --> 00:00:06.000\n(sighs) Fine.\n\n\
                   00:00:05.040 --> 00:00:06.000\nFine.\n\n\
                   00:00:08.000 --> 00:00:09.000\nJOHN: Go.\n";
        assert_eq!(line_starts(vtt), [5_000, 8_000]);
    }

    const MIN: u32 = 60_000;

    /// The reference starts inside `observed`: what a partial reference
    /// holds.
    fn seen(reference: &[u32], observed: &[(u32, u32)]) -> Vec<u32> {
        reference
            .iter()
            .copied()
            .filter(|&t| observed.iter().any(|&(a, b)| (a..b).contains(&t)))
            .collect()
    }

    /// A release with `cut_ms` of film missing at `at`: its lines after the
    /// cut come that much early.
    fn cut(reference: &[u32], offset: f64, at: u32, cut_ms: u32, seed: u32) -> Vec<u32> {
        other(reference, 1.0, offset, seed)
            .into_iter()
            .filter_map(|t| match t {
                t if t < at => Some(t),
                t if t < at + cut_ms => None,
                t => Some(t - cut_ms),
            })
            .collect()
    }

    #[test]
    fn a_partial_reference_over_a_seek_fixes_a_long_film() {
        // A 2 h film watched 0 to 6 and, after a seek, 40 to 46 minutes.
        let reference = dialogue(120, 40);
        let observed = [(0, 6 * MIN), (40 * MIN, 46 * MIN)];
        let candidate = other(&reference, 1.0, 2_400.0, 41);
        let (ratio, offset) = fixed(decide_partial(
            &observed,
            &seen(&reference, &observed),
            &candidate,
        ));
        assert_eq!(ratio, 1.0);
        assert!((f64::from(offset) - 2_400.0).abs() <= 100.0, "{offset}");
        let fits = other(&reference, 1.0, 0.0, 42);
        assert_eq!(
            decide_partial(&observed, &seen(&reference, &observed), &fits),
            Verdict::Fits
        );
    }

    #[test]
    fn one_observed_stretch_stays_undecided() {
        let reference = dialogue(120, 43);
        let candidate = other(&reference, 1.0, 2_400.0, 44);
        // Nine minutes in one go: its windows start five minutes apart.
        for observed in [vec![(0, 6 * MIN)], vec![(20 * MIN, 29 * MIN)]] {
            let verdict = decide_partial(&observed, &seen(&reference, &observed), &candidate);
            assert_eq!(verdict, Verdict::Unsure, "{observed:?}");
        }
    }

    /// Code review r1: "ten minutes apart" is between the windows' first
    /// lines, not the five-minute buckets they fall in: evidence from 2 and
    /// 10 minutes in is eight minutes apart, though its buckets are ten.
    #[test]
    fn windows_ten_minutes_apart_are_measured_from_their_first_lines() {
        let reference = dialogue(120, 45);
        let candidate = other(&reference, 1.0, 2_400.0, 46);
        let near = [(2 * MIN, 5 * MIN), (10 * MIN, 14 * MIN)];
        assert_eq!(
            decide_partial(&near, &seen(&reference, &near), &candidate),
            Verdict::Unsure
        );
        let apart = [(2 * MIN, 5 * MIN), (13 * MIN, 17 * MIN)];
        assert!(matches!(
            decide_partial(&apart, &seen(&reference, &apart), &candidate),
            Verdict::Fixed { .. }
        ));
    }

    #[test]
    fn windows_far_apart_with_few_lines_do_not_count() {
        // Under ten lines in the second window: one window agrees.
        let reference = dialogue(120, 45);
        let candidate = other(&reference, 1.0, 2_400.0, 46);
        let observed = [(0, 6 * MIN), (40 * MIN, 40 * MIN + 30_000)];
        assert_eq!(
            decide_partial(&observed, &seen(&reference, &observed), &candidate),
            Verdict::Unsure
        );
    }

    #[test]
    fn an_unrelated_candidate_is_refused_on_a_partial_reference() {
        let reference = dialogue(120, 47);
        let observed = [(0, 6 * MIN), (40 * MIN, 46 * MIN), (80 * MIN, 90 * MIN)];
        for seed in 48..56 {
            let verdict = decide_partial(
                &observed,
                &seen(&reference, &observed),
                &dialogue(120, seed),
            );
            assert_eq!(verdict, Verdict::Unsure, "seed {seed}");
        }
    }

    #[test]
    fn a_cut_is_refused_once_both_sides_are_observed() {
        // 40 s missing at 30 minutes, 2.4 s late before it.
        let reference = dialogue(120, 57);
        let candidate = cut(&reference, 2_400.0, 30 * MIN, 40_000, 58);
        let observed = [(0, 50 * MIN)];
        assert_eq!(
            decide_partial(&observed, &seen(&reference, &observed), &candidate),
            Verdict::Unsure
        );
    }

    #[test]
    fn a_contradiction_before_the_commit_means_nothing_is_ever_applied() {
        // Watched in order, five minutes at a time; the cut at 7 minutes
        // shows before two windows ten minutes apart can agree.
        let reference = dialogue(120, 59);
        let candidate = cut(&reference, 2_400.0, 7 * MIN, 40_000, 60);
        for end in (5..=60).step_by(5) {
            let observed = [(0, end * MIN)];
            let verdict = decide_partial(&observed, &seen(&reference, &observed), &candidate);
            assert!(
                !matches!(verdict, Verdict::Fixed { .. }),
                "{end} min: {verdict:?}"
            );
        }
    }

    #[test]
    fn a_cut_after_the_commit_is_withdrawn_when_it_shows() {
        // Both early windows share the offset; 40 s go missing at 25
        // minutes, after the commit.
        let reference = dialogue(120, 61);
        let candidate = cut(&reference, 2_400.0, 25 * MIN, 40_000, 62);
        let early = [(0, 5 * MIN), (12 * MIN, 17 * MIN)];
        let (ratio, offset) = fixed(decide_partial(
            &early,
            &seen(&reference, &early),
            &candidate,
        ));
        assert!((f64::from(offset) - 2_400.0).abs() <= 100.0, "{offset}");
        assert!(!contradicts(
            &early,
            &seen(&reference, &early),
            &candidate,
            ratio,
            offset
        ));
        let later = [early[0], early[1], (30 * MIN, 36 * MIN)];
        assert!(contradicts(
            &later,
            &seen(&reference, &later),
            &candidate,
            ratio,
            offset
        ));
    }

    #[test]
    fn a_window_needs_ten_lines_that_meet_to_agree() {
        // The later window keeps one line in `k`: the first `k` at which
        // it still votes but holds under ten lines that meet.
        let reference = dialogue(120, 63);
        let observed = [(0, 6 * MIN), (40 * MIN, 46 * MIN)];
        let full = other(&reference, 1.0, 2_400.0, 64);
        let thinned = |k: usize| -> Vec<u32> {
            let (early, late): (Vec<u32>, Vec<u32>) = full.iter().partition(|&&t| t < 30 * MIN);
            early
                .into_iter()
                .chain(late.into_iter().step_by(k))
                .collect()
        };
        let refs: Vec<i64> = seen(&reference, &observed)
            .iter()
            .map(|&t| i64::from(t))
            .collect();
        let met_late = |candidate: &[u32]| -> Vec<usize> {
            let mut times: Vec<i64> = candidate.iter().map(|&t| i64::from(t) + 2_400).collect();
            times.retain(|&t| (41 * MIN..45 * MIN).contains(&(t as u32)));
            windows(&times)
                .map(|part| {
                    part.iter()
                        .filter(|&&t| residual(&refs, t).is_some())
                        .count()
                })
                .collect()
        };
        let k = (2..12)
            .find(|&k| met_late(&thinned(k)).iter().any(|&m| m < AGREEING_LINES))
            .expect("a thinning under ten lines that still votes");
        assert_eq!(
            decide_partial(&observed, &seen(&reference, &observed), &thinned(k)),
            Verdict::Unsure,
            "one in {k}"
        );
    }

    #[test]
    fn a_candidate_barely_above_chance_on_a_dense_partial_reference_is_refused() {
        // A dense reference (a line every 0.6 to 1.8 s) seen over twelve
        // minutes: chance alone meets about half the lines at some offset.
        // Seven lines in ten that belong give a clear map; a quarter do
        // not stand out of chance.
        let (mut t, mut x, mut reference) = (2_000u32, 65u32, Vec::new());
        while t < 60 * MIN {
            reference.push(t);
            x = x.wrapping_mul(1_103_515_245).wrapping_add(12_345);
            t += 600 + (x >> 8) % 1_200;
        }
        let observed = [(0, 6 * MIN), (40 * MIN, 46 * MIN)];
        let mixed = |keep: u32| -> Vec<u32> {
            let mut x = 66u32;
            let mut out: Vec<u32> = reference
                .iter()
                .map(|&r| {
                    x = x.wrapping_mul(1_103_515_245).wrapping_add(12_345);
                    if (x >> 8) % 100 < keep {
                        r.saturating_sub(2_400) + (x >> 4) % 100
                    } else {
                        (x >> 3) % (60 * MIN)
                    }
                })
                .collect();
            out.sort_unstable();
            out
        };
        let partial = seen(&reference, &observed);
        assert!(matches!(
            decide_partial(&observed, &partial, &mixed(70)),
            Verdict::Fixed { .. }
        ));
        assert_eq!(
            decide_partial(&observed, &partial, &mixed(25)),
            Verdict::Unsure
        );
    }

    #[test]
    fn chance_is_reckoned_over_the_observed_time_not_the_span_it_crosses() {
        // Bursts of eight lines 150 ms apart, 4 to 9 s between bursts, seen
        // in two stretches 30 minutes apart. Over the 24 observed minutes
        // chance meets about 0.6 of any lines (floor 0.8); over the 54
        // minutes the stretches span it would be under 0.3 (floor 0.5).
        let (mut t, mut x) = (1_000u32, 7u32);
        let (mut reference, mut candidate, mut extra) = (Vec::new(), Vec::new(), Vec::new());
        while t < 60 * MIN {
            reference.extend((0..8).map(|i| t + i * 150));
            candidate.push(t - 900);
            x = x.wrapping_mul(1_103_515_245).wrapping_add(12_345);
            let gap = 4_000 + (x >> 8) % 5_000;
            // Two bursts in five carry a line of another edit, mid gap.
            if (x >> 4) % 5 < 2 {
                extra.push(t + 525 + gap / 2 - 900);
            }
            t += gap;
        }
        let observed = [(0, 12 * MIN), (42 * MIN, 54 * MIN)];
        let partial = seen(&reference, &observed);
        // The lone peak, somewhere over the burst: every line meets.
        assert!(matches!(
            decide_partial(&observed, &partial, &candidate),
            Verdict::Fixed { ratio: 1.0, offset_ms } if (900..=1_950).contains(&offset_ms)
        ));
        // Five lines in seven meet: clear of every rival map and of chance
        // over the span, not of chance over what was observed.
        let mut mixed = [candidate, extra].concat();
        mixed.sort_unstable();
        assert_eq!(decide_partial(&observed, &partial, &mixed), Verdict::Unsure);
    }

    /// What one play of a partial reference did, in play order: the map it
    /// committed, and whether a later window withdrew it.
    #[derive(Debug, Default)]
    struct Play {
        committed: Option<(f64, i32)>,
        withdrawn: bool,
    }

    /// Decides at each step of `steps` (what is observed so far), as the
    /// timing loop does: commit once, then withdraw on a contradiction.
    fn play(reference: &[u32], candidate: &[u32], steps: &[Vec<(u32, u32)>]) -> Play {
        let mut out = Play::default();
        for observed in steps {
            let refs = seen(reference, observed);
            match out.committed {
                None => match decide_partial(observed, &refs, candidate) {
                    Verdict::Fixed { ratio, offset_ms } => out.committed = Some((ratio, offset_ms)),
                    Verdict::Fits => return out,
                    Verdict::Unsure => {}
                },
                Some((ratio, offset)) => {
                    if contradicts(observed, &refs, candidate, ratio, offset) {
                        out.withdrawn = true;
                        return out;
                    }
                }
            }
        }
        out
    }

    /// A 60-minute play in four-minute steps: from the start, or eight
    /// minutes then a seek to 30.
    fn steps(seek: bool) -> Vec<Vec<(u32, u32)>> {
        (1..=15)
            .map(|k| match seek {
                false => vec![(0, k * 4 * MIN)],
                true if k <= 2 => vec![(0, k * 4 * MIN)],
                true => vec![(0, 8 * MIN), (30 * MIN, (30 + (k - 2) * 4).min(60) * MIN)],
            })
            .collect()
    }

    /// The held-out check of decision 9 (phase 3): pairs from seeds no
    /// other test or tuning used, decided with the values frozen above.
    /// Shifted pairs (some at a frame-rate ratio), pairs that already fit,
    /// cut releases and other films, each played from the start and with a
    /// seek. No play may commit a wrong map, fix a pair that fits or
    /// another film, or keep a commit on a cut once both sides are seen.
    /// Streamed blocks apply only while this passes (`STREAMED_LIVE` in
    /// lib.rs); otherwise they ship in shadow.
    #[test]
    fn the_held_out_partial_check_passes() {
        let mut x = 0x5EED_u32;
        let mut next = |below: u32| {
            x = x.wrapping_mul(1_103_515_245).wrapping_add(12_345);
            (x >> 8) % below
        };
        let (mut wrong, mut kept_cut, mut fixed_fit, mut fixed_other) = (0, 0, 0, 0);
        let (mut shifted_plays, mut shifted_fixed) = (0, 0);
        for seed in 1_000..1_025u32 {
            let reference = dialogue(60, seed);
            let sign = if next(2) == 0 { -1.0 } else { 1.0 };
            let offset = sign * f64::from(500 + next(44_500));
            let ratio = if seed % 5 == 0 {
                RATIOS[1 + next(6) as usize]
            } else {
                1.0
            };
            let shifted = other(&reference, ratio, offset, seed + 1);
            let fits = other(&reference, 1.0, 0.0, seed + 2);
            let (at, cut_ms) = ((8 + next(38)) * MIN, 5_000 + next(55_000));
            let early = sign * f64::from(500 + next(19_500));
            let cut_pair = cut(&reference, early, at, cut_ms, seed + 3);
            let stranger = dialogue(60, seed + 5_000);
            for seek in [false, true] {
                let steps = steps(seek);
                let p = play(&reference, &shifted, &steps);
                shifted_plays += 1;
                if let Some((r, o)) = p.committed {
                    if r == ratio && (f64::from(o) - offset).abs() <= 150.0 {
                        shifted_fixed += 1;
                    } else {
                        wrong += 1;
                    }
                }
                fixed_fit += usize::from(play(&reference, &fits, &steps).committed.is_some());
                fixed_other += usize::from(play(&reference, &stranger, &steps).committed.is_some());
                let p = play(&reference, &cut_pair, &steps);
                if let Some((r, o)) = p.committed {
                    let near = |m: f64| (f64::from(o) - m).abs() <= 150.0;
                    if r != 1.0 || !(near(early) || near(early + f64::from(cut_ms))) {
                        wrong += 1;
                    } else if !p.withdrawn {
                        kept_cut += 1;
                    }
                }
            }
        }
        eprintln!(
            "held out: shifted fixed {shifted_fixed}/{shifted_plays}, wrong {wrong}, \
             cut kept {kept_cut}, fits fixed {fixed_fit}, others fixed {fixed_other}"
        );
        assert_eq!(
            (wrong, kept_cut, fixed_fit, fixed_other),
            (0, 0, 0, 0),
            "the held-out check failed: streamed blocks go to shadow"
        );
        assert!(
            shifted_fixed * 10 >= shifted_plays * 8,
            "under eight shifted plays in ten fixed"
        );
    }

    #[test]
    fn line_spans_keep_the_spoken_cues() {
        let vtt = "WEBVTT\n\n00:00:01.000 --> 00:00:02.000\n[door slams]\n\n\
                   00:00:05.000 --> 00:00:06.500\nFine.\n";
        assert_eq!(line_spans(vtt), [(5_000, 6_500)]);
    }

    #[test]
    fn a_ratio_sent_back_as_a_float_is_the_known_one() {
        let pal = 25.0 / (24_000.0 / 1001.0);
        assert_eq!(known_ratio(f64::from(pal as f32)), pal);
        for bad in [0.0, -1.0, f64::NAN, 1.3] {
            assert_eq!(known_ratio(bad), 1.0);
        }
    }
}
