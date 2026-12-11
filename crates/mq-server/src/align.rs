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
    if chosen.ratio == 1.0 && chosen.offset_ms.abs() < FITS_MS {
        return Verdict::Fits;
    }
    let offset = (chosen.offset_ms as f64 / GRID_MS as f64).round() as i64 * GRID_MS;
    // Refined past the minute the steppers reach: Reset could never meet it.
    if offset.abs() > MAX_OFFSET_MS {
        return Verdict::Unsure;
    }
    Verdict::Fixed {
        ratio: chosen.ratio,
        offset_ms: offset as i32,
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
    let mut windows = vec![
        &times[..n.min(END_WINDOW_LINES)],
        &times[n.saturating_sub(END_WINDOW_LINES)..],
    ];
    let mut start = 0;
    while start < n {
        let window = times[start].div_euclid(WINDOW_MS);
        let len = times[start..]
            .iter()
            .take_while(|&&t| t.div_euclid(WINDOW_MS) == window)
            .count();
        if len >= WINDOW_VOTES_FROM {
            windows.push(&times[start..start + len]);
        }
        start += len;
    }
    windows.into_iter().all(|part| {
        let here = share(refs, part, 0);
        let near = peaks(refs, part, MAX_OFFSET_MS)
            .into_iter()
            .any(|(offset, own)| {
                offset.abs() > 2 * MATCH_MS && own >= WINDOW_CLEAR && own >= here + WINDOW_MARGIN
            });
        let far = || {
            peaks(refs, part, FAR_REACH_MS)
                .into_iter()
                .any(|(offset, own)| {
                    offset.abs() > MAX_OFFSET_MS && own >= FAR_CLEAR && own >= here + FAR_MARGIN
                })
        };
        !near && !(here < UNMATCHED && far())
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

    #[test]
    fn a_ratio_sent_back_as_a_float_is_the_known_one() {
        let pal = 25.0 / (24_000.0 / 1001.0);
        assert_eq!(known_ratio(f64::from(pal as f32)), pal);
        for bad in [0.0, -1.0, f64::NAN, 1.3] {
            assert_eq!(known_ratio(bad), 1.0);
        }
    }
}
