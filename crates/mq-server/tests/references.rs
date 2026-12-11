//! References read from real files and the timing they give
//! (plans/2026-12-11-subtitle-timing-v2.md decision 8).

use mq_media::{CancellationToken, FileRangeReader, InFile, ProbeBudget};
use mq_server::{Anchor, Verdict, decide};
use std::time::Duration;

/// Line starts like dialogue: uneven gaps of 1.5 to 6 s over `minutes`,
/// as align.rs's tests make them.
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

/// The `tx3g` starts of an MP4 fixture of mq-media.
async fn mp4_starts(name: &str) -> Vec<u32> {
    let path = format!(
        "{}/../mq-media/tests/fixtures/{name}",
        env!("CARGO_MANIFEST_DIR")
    );
    let reader = FileRangeReader::new(path);
    let cancel = CancellationToken::new();
    let budget = ProbeBudget {
        max_bytes: 8 << 20,
        max_time: Duration::from_secs(6),
    };
    let probe = mq_media::probe(&reader, budget, &cancel).await;
    match mq_media::subtitle_reference(&reader, &probe, &cancel).await {
        Ok(InFile::Mp4(starts)) => starts,
        other => panic!("{name}: {other:?}"),
    }
}

/// Phase 4 gate: ffmpeg 8 muxed `dialogue(22, 3)` as mov_text beside an
/// H.264 track with B-frames, whose edit list starts at 2 s of media (a
/// non-zero video edit, never applied to text). The text lines read on
/// the movie timeline; a late and a 25 fps subtitle are fixed, the same
/// lines fit.
#[tokio::test]
async fn an_ffmpeg_mov_text_track_times_subtitles() {
    let lines = dialogue(22, 3);
    let starts = mp4_starts("mov-text.mp4").await;
    assert_eq!(starts, lines);
    let anchor = Anchor::new(starts);
    assert_eq!(anchor.decide(&lines), Verdict::Fits);
    let late: Vec<u32> = lines.iter().map(|t| t + 4_000).collect();
    assert_eq!(
        anchor.decide(&late),
        Verdict::Fixed {
            ratio: 1.0,
            offset_ms: -4_000
        }
    );
    let pal = 25.0 / (24_000.0 / 1001.0);
    let slow: Vec<u32> = lines.iter().map(|&t| (f64::from(t) / pal) as u32).collect();
    let Verdict::Fixed { ratio, offset_ms } = decide(anchor.starts(), &slow) else {
        panic!("25 fps");
    };
    assert!(
        (ratio - pal).abs() < 1e-9 && offset_ms.abs() <= 50,
        "{ratio} {offset_ms}"
    );
}
