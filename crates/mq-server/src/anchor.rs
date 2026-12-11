//! What a subtitle is timed against when the reference is more than one
//! list of starts (plans/2026-12-11-subtitle-timing-v2.md decisions 6 and
//! 7): the picture track a majority picks, the hash rows a majority agrees
//! on, and the other hash rows that can veto a move.

use crate::align::{FITS_MS, MATCH_MS, Verdict, decide};
use mq_media::ReferenceReason;

/// Two lists are one source when, past one constant shift of at most
/// [`FITS_MS`], this share of each one's lines meets the other's within
/// [`SAME_MS`]: re-uploads, shifted copies and translations that kept one
/// timing. The real Sintel listing's 29-line variant meets at 0.90 and
/// stays apart.
const SAME_MS: i64 = 10;
const SAME_SHARE: f64 = 0.95;
/// The fewest distinct sources a hash majority has, and the fewest it
/// needs to move a candidate that is itself a hash row outside it.
const MAJORITY_FROM: usize = 2;
const OUTVOTE_FROM: usize = 3;
/// Picture tracks a majority is taken over, the most lines first.
const PICTURE_VOTERS: usize = 3;

/// The reference one playback's subtitles are timed against, and one
/// whose verdict is only logged (a picture codec whose gate has not
/// passed, decision 6): both empty when there is none.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Anchor {
    starts: Vec<u32>,
    hash: Option<HashSources>,
    shadow: Vec<u32>,
    /// Where it comes from, for the verdict line ("in-file text").
    source: String,
}

/// Every distinct hash source read (its rows, the first one standing for
/// it), and which of them form the winning group.
#[derive(Debug, Clone, PartialEq)]
struct HashSources {
    sources: Vec<Vec<Vec<u32>>>,
    winners: Vec<usize>,
}

impl Anchor {
    /// One list of starts, applied.
    pub fn new(starts: Vec<u32>) -> Self {
        Self {
            starts,
            ..Self::default()
        }
    }

    /// The same reference, with `shadow` decided beside it and logged.
    pub fn with_shadow(self, shadow: Vec<u32>) -> Self {
        Self { shadow, ..self }
    }

    /// What the shadow reference would do to `candidate`, when there is
    /// one: for the log only.
    pub fn shadow_verdict(&self, candidate: &[u32]) -> Option<Verdict> {
        (!self.shadow.is_empty()).then(|| decide(&self.shadow, candidate))
    }

    /// The same reference, said to come from `source` in the verdict line.
    pub fn with_source(self, source: impl Into<String>) -> Self {
        Self {
            source: source.into(),
            ..self
        }
    }

    pub fn source(&self) -> &str {
        &self.source
    }

    pub fn starts(&self) -> &[u32] {
        &self.starts
    }

    /// The map for `candidate` (`Unsure` with no reference applied).
    /// Against a hash majority, a candidate that
    /// any other hash source already fits never moves, and one that is a
    /// hash source outside the majority moves only for a majority of
    /// [`OUTVOTE_FROM`] (decision 7). Its own sources are every source
    /// with a row it is one source with, checked row by row.
    pub fn decide(&self, candidate: &[u32]) -> Verdict {
        if let Some(hash) = &self.hash {
            let own: Vec<bool> = hash
                .sources
                .iter()
                .map(|rows| rows.iter().any(|r| same_source(r, candidate)))
                .collect();
            let fits_another = hash.sources.iter().zip(&own).any(|(rows, own)| {
                !own && rows.iter().any(|r| decide(r, candidate) == Verdict::Fits)
            });
            if fits_another {
                return Verdict::Fits;
            }
            let outside = own.contains(&true) && !hash.winners.iter().any(|&w| own[w]);
            if outside && hash.winners.len() < OUTVOTE_FROM {
                return Verdict::Unsure;
            }
        }
        decide(&self.starts, candidate)
    }
}

/// The reference the hash rows make (decision 7), from `rows` in picker
/// order, `None` for one not read in time; with the counts for the log
/// either way. Rows of one source count once. The winner is the one group
/// of at least [`MAJORITY_FROM`] sources that all fit one another, holding
/// more than half of the distinct sources and the unread rows together
/// (an unread row might dissent); its reference is the source closest to
/// the others.
pub fn hash_majority(rows: &[Option<Vec<u32>>]) -> (Option<Anchor>, ReferenceReason) {
    let read: Vec<&Vec<u32>> = rows.iter().flatten().collect();
    let unread = rows.len() - read.len();
    let grouped = distinct(&read);
    let sources: Vec<Vec<u32>> = grouped.iter().map(|rows| rows[0].clone()).collect();
    let groups = agreeing_groups(&sources);
    let voters = sources.len() + unread;
    let winners: Vec<&Vec<usize>> = groups
        .iter()
        .filter(|g| g.len() >= MAJORITY_FROM && 2 * g.len() > voters)
        .collect();
    let reason = ReferenceReason::Hash {
        rows: rows.len(),
        distinct: sources.len(),
        agree: groups.iter().map(Vec::len).max().unwrap_or(0),
    };
    let [winners] = winners.as_slice() else {
        return (None, reason);
    };
    let spread = |i: usize| -> i64 {
        winners
            .iter()
            .map(|&j| shift(&sources[i], &sources[j]).map_or(0, i64::abs))
            .sum()
    };
    let Some(&medoid) = winners.iter().min_by_key(|&&i| spread(i)) else {
        return (None, reason);
    };
    let anchor = Anchor {
        starts: sources[medoid].clone(),
        hash: Some(HashSources {
            winners: winners.to_vec(),
            sources: grouped,
        }),
        shadow: Vec::new(),
        source: String::new(),
    };
    (Some(anchor), reason)
}

/// The picture track to time against (decision 6), from `tracks`, the
/// most lines first: duplicate timelines count once, then of the
/// [`PICTURE_VOTERS`] with the most lines, the one that the most others
/// fit as it is wins with a strict majority of them. A picture list is
/// always the reference, so each vote is the pivot's verdict on the voter;
/// a voter under half the pivot's lines does not vote (it fits by covering
/// little). `None` when no majority holds.
pub fn pick_picture(tracks: &[Vec<u32>]) -> Option<usize> {
    let mut voters: Vec<usize> = Vec::new();
    for (i, track) in tracks.iter().enumerate() {
        if !voters.iter().any(|&j| same_source(&tracks[j], track)) {
            voters.push(i);
        }
    }
    voters.truncate(PICTURE_VOTERS);
    let votes = |i: usize| {
        voters
            .iter()
            .filter(|&&j| j != i && 2 * tracks[j].len() >= tracks[i].len())
            .filter(|&&j| decide(&tracks[i], &tracks[j]) == Verdict::Fits)
            .count()
    };
    let (pivot, votes) = voters
        .iter()
        .map(|&i| (i, votes(i)))
        .max_by_key(|&(i, votes)| (votes, std::cmp::Reverse(i)))?;
    (2 * (votes + 1) > voters.len()).then_some(pivot)
}

/// The read lists grouped into sources: each joins the first source whose
/// every row it is one source with. One source is pairwise, so a chain
/// (A with B, B with C, not A with C) never collapses into one.
fn distinct(read: &[&Vec<u32>]) -> Vec<Vec<Vec<u32>>> {
    let mut sources: Vec<Vec<Vec<u32>>> = Vec::new();
    for &row in read {
        match sources
            .iter_mut()
            .find(|s| s.iter().all(|m| same_source(m, row)))
        {
            Some(source) => source.push(row.clone()),
            None => sources.push(vec![row.clone()]),
        }
    }
    sources
}

/// Every largest group of sources that all fit one another both ways:
/// a group no other source could join.
// ponytail: every subset; a cap of 6 rows makes that 64.
fn agreeing_groups(sources: &[Vec<u32>]) -> Vec<Vec<usize>> {
    let n = sources.len().min(16);
    let fits: Vec<Vec<bool>> = (0..n)
        .map(|i| {
            (0..n)
                .map(|j| i == j || agree(&sources[i], &sources[j]))
                .collect()
        })
        .collect();
    let clique = |mask: u32| {
        (0..n).all(|i| mask >> i & 1 == 0 || (0..n).all(|j| mask >> j & 1 == 0 || fits[i][j]))
    };
    (1u32..1 << n)
        .filter(|&mask| clique(mask))
        .filter(|&mask| (0..n).all(|k| mask >> k & 1 == 1 || !clique(mask | 1 << k)))
        .map(|mask| (0..n).filter(|i| mask >> i & 1 == 1).collect())
        .collect()
}

/// Each list fits the other as it is.
fn agree(a: &[u32], b: &[u32]) -> bool {
    decide(a, b) == Verdict::Fits && decide(b, a) == Verdict::Fits
}

/// One source: identical but for one shift of at most [`FITS_MS`].
pub(crate) fn same_source(a: &[u32], b: &[u32]) -> bool {
    shift(a, b).is_some_and(|d| {
        d.abs() <= FITS_MS && met(a, b, d) >= SAME_SHARE && met(b, a, -d) >= SAME_SHARE
    })
}

/// The median distance from each line of `a` to the nearest line of `b`
/// within [`MATCH_MS`], when any line meets one.
fn shift(a: &[u32], b: &[u32]) -> Option<i64> {
    let mut d: Vec<i64> = a
        .iter()
        .filter_map(|&t| nearest(b, i64::from(t), MATCH_MS))
        .collect();
    d.sort_unstable();
    d.get(d.len() / 2).copied()
}

/// The share of `a`'s lines, moved by `by`, within [`SAME_MS`] of one of
/// `b`'s.
fn met(a: &[u32], b: &[u32], by: i64) -> f64 {
    let hits = a
        .iter()
        .filter(|&&t| nearest(b, i64::from(t) + by, SAME_MS).is_some())
        .count();
    hits as f64 / a.len().max(1) as f64
}

/// The distance from `t` to the nearest of the sorted `list`, within
/// `reach`.
fn nearest(list: &[u32], t: i64, reach: i64) -> Option<i64> {
    let i = list.partition_point(|&r| i64::from(r) < t);
    [i.checked_sub(1), Some(i)]
        .into_iter()
        .flatten()
        .filter_map(|j| list.get(j))
        .map(|&r| i64::from(r) - t)
        .filter(|d| d.abs() <= reach)
        .min_by_key(|d| d.abs())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A real listing as `kind, id, starts` lines: Sintel's 14 hash rows
    /// (`h`, picker order) and two of its other tracks (`c`), measured
    /// 2026-12-11; Elephants Dream's two hash rows for the official mov.
    fn listing(text: &str, kind: &str) -> Vec<(u32, Vec<u32>)> {
        text.lines()
            .filter_map(|l| {
                let mut f = l.split('\t');
                (f.next()? == kind).then_some(())?;
                let id = f.next()?.parse().ok()?;
                let starts = f
                    .next()?
                    .split(',')
                    .filter_map(|s| s.parse().ok())
                    .collect();
                Some((id, starts))
            })
            .collect()
    }

    fn sintel(kind: &str) -> Vec<(u32, Vec<u32>)> {
        listing(include_str!("../tests/fixtures/sintel-hash-rows.txt"), kind)
    }

    fn row(id: u32) -> Vec<u32> {
        let all = [sintel("h"), sintel("c")].concat();
        all.into_iter().find(|(i, _)| *i == id).unwrap().1
    }

    fn read(rows: &[&Vec<u32>]) -> Vec<Option<Vec<u32>>> {
        rows.iter().map(|r| Some(r.to_vec())).collect()
    }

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

    /// Another subtitle of the same film: each line up to 80 ms off, about
    /// one in seven missing, `offset` ms late.
    fn other(reference: &[u32], offset: i64, seed: u32) -> Vec<u32> {
        let mut x = seed;
        reference
            .iter()
            .filter_map(|&r| {
                x = x.wrapping_mul(1_103_515_245).wrapping_add(12_345);
                if (x >> 4).is_multiple_of(7) {
                    return None;
                }
                let jitter = i64::from((x >> 8) % 160) - 80;
                u32::try_from(i64::from(r) + offset + jitter).ok()
            })
            .collect()
    }

    fn moved(list: &[u32], by: i64) -> Vec<u32> {
        list.iter().map(|&t| (i64::from(t) + by) as u32).collect()
    }

    /// Every tenth line gone.
    fn thinned(list: &[u32]) -> Vec<u32> {
        list.iter()
            .enumerate()
            .filter(|(i, _)| i % 10 != 3)
            .map(|(_, &t)| t)
            .collect()
    }

    fn fixed(ratio: f64, offset_ms: i32) -> Verdict {
        Verdict::Fixed { ratio, offset_ms }
    }

    /// Decision 7 on the real Sintel listing: the official timing's
    /// re-uploads and translations are one source, its 29-line and
    /// 40-line variants (about 90% and 65% of lines) are not: 0.95 is
    /// load-bearing. The 14 rows make 8 sources and a clear winner.
    #[test]
    fn the_real_sintel_rows_collapse_into_their_sources() {
        let official = [
            3871796, 3861485, 3863187, 5014112, 3862663, 3864599, 5572328,
        ];
        for a in official {
            for b in official {
                assert!(same_source(&row(a), &row(b)), "{a} {b}");
            }
        }
        for variant in [3864348, 3975734] {
            let share =
                met(&row(variant), &row(3871796), 0).min(met(&row(3871796), &row(variant), 0));
            assert!(share < SAME_SHARE, "{variant}: {share}");
            assert!(!same_source(&row(variant), &row(3871796)), "{variant}");
        }
        let line_29 = met(&row(3864348), &row(3871796), 0);
        assert!((0.85..0.95).contains(&line_29), "{line_29}");
        let all: Vec<Vec<u32>> = sintel("h").into_iter().map(|(_, r)| r).collect();
        let rows: Vec<&Vec<u32>> = all.iter().collect();
        let (anchor, reason) = hash_majority(&read(&rows));
        assert_eq!(reason.to_string(), "hash rows 14, distinct 8, agree 5");
        assert_eq!(anchor.unwrap().decide(&row(3863962)), fixed(1.0, -30_000));
    }

    /// The six rows read for the owner's `tr`, in picker order (preferred
    /// language, then language name): 5 sources, a winner of 3. The late
    /// Turkish row moves 30 s. The hash row 5910136, 300 ms early and
    /// outside the winner, is not vetoed by its own source, but the
    /// Bulgarian hash row 3864305 fits it as it is: it stays (v1 moved it,
    /// the plan's gate expected that; the veto is the safe direction).
    #[test]
    fn the_owners_six_sintel_rows_time_the_late_row_and_a_hash_row() {
        let ids = [3864599, 5464225, 4920466, 3864305, 5910136, 3862663];
        let rows: Vec<Vec<u32>> = ids.iter().map(|&i| row(i)).collect();
        let (anchor, reason) = hash_majority(&read(&rows.iter().collect::<Vec<_>>()));
        assert_eq!(reason.to_string(), "hash rows 6, distinct 5, agree 3");
        let anchor = anchor.expect("a majority");
        assert_eq!(anchor.decide(&row(3863962)), fixed(1.0, -30_000));
        assert_eq!(anchor.decide(&row(3863890)), fixed(1.0, -30_000));
        assert_eq!(decide(&row(3864305), &row(5910136)), Verdict::Fits);
        assert_eq!(anchor.decide(&row(5910136)), Verdict::Fits);
        assert_eq!(anchor.decide(&row(3864599)), Verdict::Fits);
    }

    /// Elephants Dream's two hash rows for the official mov disagree by
    /// 400 ms: no majority.
    #[test]
    fn the_real_elephants_dream_rows_disagree() {
        let rows = listing(
            include_str!("../tests/fixtures/elephants-dream-hash-rows.txt"),
            "e",
        );
        let rows: Vec<&Vec<u32>> = rows.iter().map(|(_, r)| r).collect();
        let (anchor, reason) = hash_majority(&read(&rows));
        assert_eq!(anchor, None);
        assert_eq!(reason.to_string(), "hash rows 2, distinct 2, agree 1");
    }

    /// Copies shifted by 20 ms are one source, so one row and its copy
    /// stay a single row: refused. A short row inside a long one is not
    /// a copy of it, in either direction.
    #[test]
    fn copies_count_once_and_a_subset_is_not_a_copy() {
        let a = dialogue(22, 1);
        let copy = moved(&a, 20);
        assert!(same_source(&a, &copy) && same_source(&copy, &a));
        let (anchor, reason) = hash_majority(&read(&[&a, &copy]));
        assert_eq!(anchor, None);
        assert_eq!(reason.to_string(), "hash rows 2, distinct 1, agree 1");
        assert!(!same_source(&a, &moved(&a, 230)), "past FITS_MS");
        let part = a[..a.len() / 2].to_vec();
        assert!(!same_source(&a, &part) && !same_source(&part, &a));
    }

    /// Fits is not transitive: A fits B and B fits C, A does not fit C.
    /// Two groups each hold 2 of 3: refused.
    #[test]
    fn two_overlapping_majorities_are_refused() {
        let a = dialogue(22, 2);
        let (b, c) = (other(&a, 150, 3), other(&a, 300, 4));
        assert!(agree(&a, &b) && agree(&b, &c) && !agree(&a, &c));
        let (anchor, reason) = hash_majority(&read(&[&a, &b, &c]));
        assert_eq!(anchor, None);
        assert_eq!(reason.to_string(), "hash rows 3, distinct 3, agree 2");
    }

    /// Rows not read in time might dissent: two agreeing sources with two
    /// rows unread hold 2 of 4, refused; with one unread, 2 of 3.
    #[test]
    fn unread_rows_count_against_the_majority() {
        let a = dialogue(22, 5);
        let b = other(&a, 0, 6);
        let mut rows = read(&[&a, &b]);
        rows.extend([None, None]);
        assert_eq!(hash_majority(&rows).0, None);
        rows.pop();
        let (anchor, reason) = hash_majority(&rows);
        assert_eq!(reason.to_string(), "hash rows 3, distinct 2, agree 2");
        assert_eq!(
            anchor.unwrap().decide(&moved(&a, -3_000)),
            fixed(1.0, 3_000)
        );
    }

    /// The reference is the winner's medoid: the source closest to the
    /// others, here the one between a row 120 ms early and one 120 ms late.
    #[test]
    fn the_reference_is_the_source_closest_to_the_others() {
        let a = dialogue(22, 7);
        let (early, late) = (other(&a, -90, 8), other(&a, 90, 9));
        let mid = other(&a, 0, 10);
        let (anchor, _) = hash_majority(&read(&[&early, &late, &mid]));
        assert_eq!(anchor.unwrap().starts(), mid);
    }

    /// A correct row, a 30 s late upload and its copy with a tenth of its
    /// lines gone: the late pair is a majority of 2 of 3. A correct
    /// candidate never moves (the correct row vetoes it), and the correct
    /// row itself, outside the winner, does not move for a winner of 2. A
    /// late hash row outside a winner of 3 moves.
    #[test]
    fn a_late_pair_never_moves_a_correct_candidate() {
        let good = dialogue(22, 11);
        let late = other(&good, 30_000, 12);
        let late_copy = thinned(&late);
        let (anchor, reason) = hash_majority(&read(&[&good, &late, &late_copy]));
        assert_eq!(reason.to_string(), "hash rows 3, distinct 3, agree 2");
        let anchor = anchor.expect("the late pair wins");
        assert_eq!(anchor.decide(&other(&good, 0, 13)), Verdict::Fits);
        assert_eq!(anchor.decide(&good), Verdict::Unsure);
        // Against a correct pair, the correct row is inside the winner.
        let good_copy = other(&good, 0, 14);
        let (anchor, _) = hash_majority(&read(&[&good, &good_copy, &late]));
        assert_eq!(anchor.unwrap().decide(&good), Verdict::Fits);
        let third = other(&good, 0, 15);
        let rows = read(&[&good, &good_copy, &third, &late]);
        let (anchor, reason) = hash_majority(&rows);
        assert_eq!(reason.to_string(), "hash rows 4, distinct 4, agree 3");
        assert_eq!(anchor.unwrap().decide(&late), fixed(1.0, -30_000));
    }

    /// One-source is pairwise: copies at +300, +150 and 0 ms are not one
    /// source end to end (300 ms is past FITS_MS), and the 0 ms row the
    /// viewer chose is still a hash row. Two distinct 30 s late uploads
    /// never outvote it, nor a copy of it that is not a hash row.
    #[test]
    fn a_chain_of_copies_does_not_hide_the_chosen_row() {
        let good = dialogue(22, 30);
        let (far, mid) = (moved(&good, 300), moved(&good, 150));
        assert!(same_source(&far, &mid) && same_source(&mid, &good));
        assert!(!same_source(&far, &good));
        let late = other(&good, 30_000, 31);
        let late_copy = thinned(&late);
        let moves = |v: Option<Verdict>| matches!(v, Some(Verdict::Fixed { .. }));
        for rows in [
            [&far, &mid, &good, &late, &late_copy],
            [&good, &mid, &far, &late, &late_copy],
            [&late, &far, &late_copy, &mid, &good],
        ] {
            let (anchor, reason) = hash_majority(&read(&rows));
            assert_eq!(reason.to_string(), "hash rows 5, distinct 4, agree 2");
            for candidate in [&good, &moved(&good, 10)] {
                let verdict = anchor.as_ref().map(|a| a.decide(candidate));
                assert!(!moves(verdict), "{reason}: {verdict:?}");
            }
        }
        // A source's every row counts, not only its first: a copy of the
        // +150 ms row is a hash row outside a winner of 2, and a subtitle
        // that the +150 ms row fits (the +300 ms one does not) is vetoed.
        let (anchor, reason) = hash_majority(&read(&[&far, &mid, &late, &late_copy]));
        assert_eq!(reason.to_string(), "hash rows 4, distinct 3, agree 2");
        let anchor = anchor.expect("the late pair wins");
        assert_eq!(anchor.decide(&moved(&good, 10)), Verdict::Unsure);
        let near = other(&good, 0, 33);
        assert!(!same_source(&mid, &near) && decide(&far, &near) != Verdict::Fits);
        assert_eq!(anchor.decide(&near), Verdict::Fits);
    }

    /// Decision 6: a picture list is the reference, never the candidate.
    /// For each codec's events (PGS and DVB: shows and clears 2 to 4 s
    /// later, repeated; VobSub: shows only) a late, an early and a 25 fps
    /// subtitle are fixed, an already correct one fits, another film's is
    /// refused.
    #[test]
    fn picture_lists_time_subtitles_for_every_codec() {
        let shows = dialogue(44, 15);
        let cleared: Vec<u32> = {
            let mut events: Vec<u32> = shows
                .iter()
                .enumerate()
                .flat_map(|(i, &t)| [t, t + 2_000 + (i as u32 % 3) * 1_000])
                .collect();
            events.sort_unstable();
            events
        };
        let pal = 25.0 / (24_000.0 / 1001.0);
        for (codec, events) in [("pgs", &cleared), ("vobsub", &shows), ("dvb", &cleared)] {
            let anchor = Anchor::new(events.clone());
            assert_eq!(
                anchor.decide(&other(&shows, 0, 16)),
                Verdict::Fits,
                "{codec}"
            );
            assert_eq!(
                anchor.decide(&other(&shows, 2_500, 17)),
                fixed(1.0, -2_500),
                "{codec}"
            );
            assert_eq!(
                anchor.decide(&other(&shows, -3_000, 18)),
                fixed(1.0, 3_000),
                "{codec}"
            );
            let slow: Vec<u32> = other(&shows, 0, 19)
                .iter()
                .map(|&t| (f64::from(t) / pal) as u32)
                .collect();
            let Verdict::Fixed { ratio, offset_ms } = anchor.decide(&slow) else {
                panic!("{codec}: 25 fps");
            };
            assert!(
                (ratio - pal).abs() < 1e-9 && offset_ms.abs() <= 100,
                "{codec}"
            );
            assert_eq!(anchor.decide(&dialogue(44, 20)), Verdict::Unsure, "{codec}");
        }
    }

    /// A shadow reference is decided for the log and never applied.
    #[test]
    fn a_shadow_reference_applies_nothing() {
        let shows = dialogue(22, 26);
        let late = other(&shows, 2_000, 27);
        let shadow = Anchor::default().with_shadow(shows.clone());
        assert_eq!(shadow.decide(&late), Verdict::Unsure);
        assert_eq!(shadow.shadow_verdict(&late), Some(fixed(1.0, -2_000)));
        let both = Anchor::new(shows.clone()).with_shadow(shows);
        assert_eq!(both.decide(&late), fixed(1.0, -2_000));
        assert_eq!(Anchor::new(late.clone()).shadow_verdict(&late), None);
    }

    /// Decision 6: one picture track is taken as it is; of several, the
    /// one most of the three with the most lines fit. A duplicate
    /// timeline counts once, and a track under half the winner's lines
    /// does not vote: one track left where several were is refused.
    #[test]
    fn a_picture_track_is_picked_by_a_majority() {
        let a = dialogue(44, 21);
        let b = other(&a, 0, 22);
        let c = dialogue(44, 23);
        assert_eq!(pick_picture(std::slice::from_ref(&a)), Some(0));
        assert_eq!(pick_picture(&[a.clone(), b.clone(), c.clone()]), Some(0));
        assert_eq!(pick_picture(&[c.clone(), a.clone(), b.clone()]), Some(1));
        assert_eq!(pick_picture(&[a.clone(), c.clone()]), None);
        // B fits both A and C', which do not fit each other: B is the pivot.
        let (left, right) = (other(&a, -120, 24), other(&a, 120, 25));
        assert!(!agree(&left, &right));
        assert_eq!(pick_picture(&[left, a.clone(), right]), Some(1));
        // Only the three with the most lines vote.
        let d = dialogue(44, 28);
        let five = [a.clone(), c.clone(), d, b.clone(), other(&a, 0, 29)];
        assert_eq!(pick_picture(&five), None);
        // A copy of A cannot corroborate it against C.
        assert_eq!(pick_picture(&[a.clone(), moved(&a, 20), c.clone()]), None);
        // A third of B's lines fit A by covering little: no vote, in
        // either order.
        let sparse: Vec<u32> = b.iter().step_by(3).copied().collect();
        assert_eq!(decide(&a, &sparse), Verdict::Fits);
        assert_eq!(pick_picture(&[a.clone(), sparse.clone()]), None);
        assert_eq!(pick_picture(&[sparse, a.clone()]), None);
    }
}
