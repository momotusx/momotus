//! The aligner over a corpus of subtitle pairs (plans/2026-12-08-subtitle-auto-timing.md
//! phase 0): `MQ_ALIGN_PAIRS` names a file of `reference<TAB>candidate` paths,
//! one pair a line; each verdict is printed as `ALIGN<TAB>line<TAB>verdict<TAB>ratio<TAB>offset<TAB>µs`.

use mq_server::{Verdict, decide, line_starts, to_vtt};
use std::time::Instant;

fn starts(path: &str) -> Vec<u32> {
    let bytes = std::fs::read(path).unwrap_or_default();
    to_vtt(&bytes, "eng")
        .map(|v| line_starts(&v))
        .unwrap_or_default()
}

#[test]
#[ignore = "needs MQ_ALIGN_PAIRS"]
fn align_corpus() {
    let pairs = std::fs::read_to_string(std::env::var("MQ_ALIGN_PAIRS").unwrap()).unwrap();
    for (n, line) in pairs.lines().enumerate() {
        let Some((reference, candidate)) = line.split_once('\t') else {
            continue;
        };
        let (r, c) = (starts(reference), starts(candidate));
        let at = Instant::now();
        let verdict = decide(&r, &c);
        let us = at.elapsed().as_micros();
        let (kind, ratio, offset) = match verdict {
            Verdict::Fits => ("fits", 1.0, 0),
            Verdict::Fixed { ratio, offset_ms } => ("fixed", ratio, offset_ms),
            Verdict::Unsure => ("unsure", 0.0, 0),
        };
        println!("ALIGN\t{n}\t{kind}\t{ratio}\t{offset}\t{us}");
    }
}
