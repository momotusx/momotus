//! Picture references over real muxes (plans/2026-12-11-subtitle-timing-v2.md
//! decision 6, the phase 1 codec gate): `MQ_PICTURE_BENCH` names a file of
//! tab-separated lines, `file film codec muxer path` for each MKV with
//! picture subtitles, `ref film path` for the text subtitle the pictures
//! were made from, and `row film id path` for each candidate. Each file's
//! reference is read as the product reads it (`subtitle_reference`,
//! `pick_picture`, `Anchor`) and every row is decided against it, beside
//! the text reference of the row's own film. Printed as
//! `PIC<TAB>codec<TAB>muxer<TAB>film<TAB>row film<TAB>id<TAB>text<TAB>picture`.
//! With `MQ_PICTURE_STREAMED` set, the pictures are read as streamed blocks
//! read them from the served bytes (`Blocks::starts_in`, shows only for PGS
//! and DVB) instead of from the Cues (section 8.5).

use mq_media::{CancellationToken, FileRangeReader, InFile, ProbeBudget};
use mq_server::{Anchor, Verdict, decide, line_starts, pick_picture, to_vtt};
use std::collections::HashMap;
use std::time::Duration;

fn starts(path: &str) -> Vec<u32> {
    let bytes = std::fs::read(path).unwrap_or_default();
    to_vtt(&bytes, "eng")
        .map(|v| line_starts(&v))
        .unwrap_or_default()
}

fn verdict(v: Verdict) -> String {
    match v {
        Verdict::Fits => "fits".into(),
        Verdict::Fixed { ratio, offset_ms } => format!("fixed {ratio} {offset_ms}"),
        Verdict::Unsure => "unsure".into(),
    }
}

/// The picture reference the product takes from `path`, and its events.
async fn picture(path: &str) -> Result<(Anchor, usize), String> {
    let reader = FileRangeReader::new(path.to_owned());
    let cancel = CancellationToken::new();
    let budget = ProbeBudget {
        max_bytes: 8 << 20,
        max_time: Duration::from_secs(6),
    };
    let probe = mq_media::probe(&reader, budget, &cancel).await;
    let found = if std::env::var_os("MQ_PICTURE_STREAMED").is_some() {
        let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
        let starts = mq_media::Blocks::starts_in(&bytes);
        mq_media::rank_reference(&probe.subtitles, &starts)
            .ok_or(mq_media::ReferenceReason::TooFewLines)
    } else {
        mq_media::subtitle_reference(&reader, &probe, &cancel).await
    };
    match found {
        Ok(InFile::Pictures(pictures)) => {
            let lists: Vec<Vec<u32>> = pictures.into_iter().map(|p| p.starts).collect();
            let i = pick_picture(&lists).ok_or("pictures disagree")?;
            Ok((Anchor::new(lists[i].clone()), lists[i].len()))
        }
        other => Err(format!("{other:?}")),
    }
}

#[tokio::test]
#[ignore = "needs MQ_PICTURE_BENCH"]
async fn picture_bench() {
    let lines = std::fs::read_to_string(std::env::var("MQ_PICTURE_BENCH").unwrap()).unwrap();
    let fields: Vec<Vec<&str>> = lines.lines().map(|l| l.split('\t').collect()).collect();
    let refs: HashMap<&str, Vec<u32>> = fields
        .iter()
        .filter(|f| f[0] == "ref")
        .map(|f| (f[1], starts(f[2])))
        .collect();
    let rows: Vec<(&str, &str, Vec<u32>)> = fields
        .iter()
        .filter(|f| f[0] == "row")
        .map(|f| (f[1], f[2], starts(f[3])))
        .collect();
    for f in fields.iter().filter(|f| f[0] == "file") {
        let (film, codec, muxer) = (f[1], f[2], f[3]);
        let (anchor, events) = match picture(f[4]).await {
            Ok(found) => found,
            Err(why) => {
                println!("NOREF\t{codec}\t{muxer}\t{film}\t{why}");
                continue;
            }
        };
        println!("EVENTS\t{codec}\t{muxer}\t{film}\t{events}");
        for (row_film, id, row) in &rows {
            let text = verdict(decide(&refs[row_film], row));
            let pic = verdict(anchor.decide(row));
            println!("PIC\t{codec}\t{muxer}\t{film}\t{row_film}\t{id}\t{text}\t{pic}");
        }
    }
}

/// The hash majority of each episode's first six hash rows, as the
/// product takes it: `MQ_HASH_ROWS` holds `episode path` lines in picker
/// order; prints the row whose starts are the reference.
#[test]
#[ignore = "needs MQ_HASH_ROWS"]
fn hash_reference() {
    let lines = std::fs::read_to_string(std::env::var("MQ_HASH_ROWS").unwrap()).unwrap();
    let mut episodes: Vec<(&str, Vec<&str>)> = Vec::new();
    for (episode, path) in lines.lines().filter_map(|l| l.split_once('\t')) {
        match episodes.last_mut() {
            Some((e, paths)) if *e == episode => paths.push(path),
            _ => episodes.push((episode, vec![path])),
        }
    }
    for (episode, paths) in episodes {
        let paths = &paths[..paths.len().min(6)];
        let rows: Vec<Option<Vec<u32>>> = paths.iter().map(|p| Some(starts(p))).collect();
        let (anchor, reason) = mq_server::hash_majority(&rows);
        let path = anchor.and_then(|a| paths.iter().find(|p| starts(p) == a.starts()).copied());
        println!("HASHREF\t{episode}\t{reason}\t{}", path.unwrap_or("-"));
    }
}
