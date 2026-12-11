//! What a subtitle is timed against when the reference is more than one
//! list of starts (plans/2026-12-11-subtitle-timing-v2.md decisions 6 and
//! 7): a reference applied, and one whose verdict is only logged.

use crate::align::{Verdict, decide};

/// The reference one playback's subtitles are timed against, and one
/// whose verdict is only logged (a picture codec whose gate has not
/// passed, decision 6): both empty when there is none.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Anchor {
    starts: Vec<u32>,
    shadow: Vec<u32>,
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

    pub fn starts(&self) -> &[u32] {
        &self.starts
    }

    /// The map for `candidate` (`Unsure` with no reference applied).
    pub fn decide(&self, candidate: &[u32]) -> Verdict {
        decide(&self.starts, candidate)
    }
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

    /// A shadow reference is decided for the log and never applied.
    #[test]
    fn a_shadow_reference_applies_nothing() {
        let shows = dialogue(22, 26);
        let late: Vec<u32> = shows.iter().map(|t| t + 2_000).collect();
        let fixed = Verdict::Fixed {
            ratio: 1.0,
            offset_ms: -2_000,
        };
        let shadow = Anchor::default().with_shadow(shows.clone());
        assert_eq!(shadow.decide(&late), Verdict::Unsure);
        assert_eq!(shadow.shadow_verdict(&late), Some(fixed));
        let both = Anchor::new(shows.clone()).with_shadow(shows);
        assert_eq!(both.decide(&late), fixed);
        assert_eq!(Anchor::new(late.clone()).shadow_verdict(&late), None);
    }
}
