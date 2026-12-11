//! The audio bench of plans/2026-12-11-subtitle-timing-v2.md section 4:
//! replays saved speech timelines and subtitle rows through the scorer
//! with the full schedule of decisions 3 and 11, and counts false applies.
//!
//! `MQ_AUDIO_BENCH` is a directory of `<key>.json` titles (the bench's
//! metadata: `timeline_file`, one earshot byte per 10 ms; `rows_file`, the
//! OpenSubtitles rows with their cue intervals; `fps_decimal`; `series` or
//! the key as the independent unit). `MQ_AUDIO_TITLES`, when set, is a file
//! of the keys to run (one split). `MQ_AUDIO_OUT` gets one JSON line per
//! play, then the summary and the tuning fit (`LAG_MS`, `AUDIO_FITS_MS`,
//! the lone peak and z no negative reaches).
//!
//! In-sync truth is text only: the hash majority of the title's hash rows
//! ([`mq_server::hash_majority`]); a row that fits it is an in-sync
//! control, a row it fixes a shifted positive. A title without a majority
//! has no positives. Synthetic positives move the first control by offsets
//! and by the title's 25-family ratio; negatives are the first row of every
//! other title, on every title's audio.

use mq_server::audio::{self, AUDIO_FITS_MS, Evaluations, Heard, LAG_MS, Measure};
use mq_server::{Verdict, decide, hash_majority};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::io::Write;
use std::path::Path;

const FRAMES_PER_MIN: usize = 6_000;
/// The schedule: an evaluation every observed minute from 5, acquisition
/// to 20 observed minutes, then 20 more observed minutes after a commit.
const FIRST_MIN: usize = 5;
const ACQUIRE_MIN: usize = 20;
const AFTER_MIN: usize = 20;
/// Frames after each start or seek that are unobserved (decision 11).
const SETTLE_FRAMES: usize = 30;
const SYNTHETIC_MS: [i64; 8] = [-45_000, -10_000, -2_000, -500, 500, 2_000, 10_000, 45_000];

type Cues = Vec<(u32, u32)>;

struct Title {
    key: String,
    unit: String,
    probs: Vec<u8>,
    r25: Option<f64>,
    /// Its first row, a negative for every other title's audio.
    first: Option<(String, Cues)>,
    controls: Vec<(String, Cues)>,
    shifted: Vec<(String, Cues, f64, i64)>,
}

fn load(dir: &Path, key: &str) -> Option<Title> {
    let meta: Value =
        serde_json::from_slice(&std::fs::read(dir.join(format!("{key}.json"))).ok()?).ok()?;
    let probs = std::fs::read(dir.join(meta["timeline_file"].as_str()?)).ok()?;
    let rows: Vec<Value> =
        serde_json::from_slice(&std::fs::read(dir.join(meta["rows_file"].as_str()?)).ok()?).ok()?;
    let rows: Vec<(String, bool, Cues)> = rows
        .iter()
        .map(|r| {
            let cues = r["cues"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|c| Some((c[0].as_u64()?, c[1].as_u64()?)))
                .collect();
            (
                r["id"].as_str().unwrap_or("").to_owned(),
                r["m"] == "h",
                audio::spans(cues),
            )
        })
        .collect();
    let starts = |cues: &[(u32, u32)]| cues.iter().map(|c| c.0).collect::<Vec<u32>>();
    let hash: Vec<Option<Vec<u32>>> = rows
        .iter()
        .filter(|r| r.1)
        .map(|r| Some(starts(&r.2)))
        .collect();
    let mut title = Title {
        key: key.to_owned(),
        unit: meta["series"].as_str().unwrap_or(key).to_owned(),
        probs,
        r25: meta["fps_decimal"].as_f64().and_then(audio::r25),
        first: rows.first().map(|r| (r.0.clone(), r.2.clone())),
        controls: Vec::new(),
        shifted: Vec::new(),
    };
    // Without a hash majority the title has no truth: it only hosts and
    // gives negatives.
    let Some(reference) = hash_majority(&hash).0.map(|a| a.starts().to_vec()) else {
        return Some(title);
    };
    for (id, _, cues) in rows {
        match decide(&reference, &starts(&cues)) {
            Verdict::Fits => title.controls.push((id, cues)),
            Verdict::Fixed { ratio, offset_ms } => {
                title.shifted.push((id, cues, ratio, i64::from(offset_ms)))
            }
            Verdict::Unsure => {}
        }
    }
    Some(title)
}

/// The cues of a subtitle that fits at `t * ratio + offset_ms`.
fn moved(cues: &[(u32, u32)], ratio: f64, offset_ms: i64) -> Vec<(u32, u32)> {
    let back = |t: u32| ((f64::from(t) - offset_ms as f64) / ratio).round().max(0.0) as u32;
    cues.iter().map(|&(s, e)| (back(s), back(e))).collect()
}

/// One simulated play: the media frame each observed frame comes from, in
/// play order. It starts at `from`, and seeks to `to` after `seek_after`
/// observed frames when given.
fn play(len: usize, from: usize, seek: Option<(usize, usize)>) -> Vec<usize> {
    let run = |start: usize| {
        (start..len)
            .enumerate()
            .filter(|&(k, _)| k >= SETTLE_FRAMES)
            .map(|(_, f)| f)
    };
    match seek {
        None => run(from).collect(),
        Some((after, to)) => run(from).take(after).chain(run(to)).collect(),
    }
}

fn heard(probs: &[u8], frames: &[usize]) -> Heard {
    let mut observed = vec![false; probs.len()];
    frames.iter().for_each(|&f| observed[f] = true);
    Heard::new(probs, &observed)
}

/// What one play published: the committed verdict, the observed minute of
/// the commit, and whether it was withdrawn.
#[derive(Debug, Default)]
struct Outcome {
    committed: Option<(Verdict, usize)>,
    withdrawn: bool,
}

fn run_play(probs: &[u8], frames: &[usize], cues: &[(u32, u32)], r25: Option<f64>) -> Outcome {
    let mut evaluations = Evaluations::default();
    let mut out = Outcome::default();
    let minutes = frames.len() / FRAMES_PER_MIN;
    for minute in FIRST_MIN..=ACQUIRE_MIN.min(minutes) {
        let h = heard(probs, &frames[..minute * FRAMES_PER_MIN]);
        if let Some(verdict) = evaluations.evaluate(&h, cues, r25) {
            out.committed = Some((verdict, minute));
            break;
        }
    }
    let Some((verdict @ Verdict::Fixed { .. }, at)) = out.committed else {
        return out;
    };
    out.withdrawn = (at + 1..=(at + AFTER_MIN).min(minutes)).any(|minute| {
        audio::contradicted(
            &heard(probs, &frames[..minute * FRAMES_PER_MIN]),
            cues,
            verdict,
        )
    });
    out
}

/// A published `Fixed` that is wrong for the truth `(ratio, offset)`;
/// `None` as truth means nothing may move (a control or a negative).
fn false_apply(outcome: &Outcome, truth: Option<(f64, i64)>) -> bool {
    match (outcome.committed, truth) {
        (Some((Verdict::Fixed { .. }, _)), None) => true,
        (Some((Verdict::Fixed { ratio, offset_ms }, _)), Some((r, o))) => {
            ratio != r || (i64::from(offset_ms) - o).abs() > AUDIO_FITS_MS
        }
        _ => false,
    }
}

/// The plays of one pair: from the start, and from a resume point with
/// one seek, both drawn from the pair's own seed.
fn plays(len: usize, seed: u64) -> Vec<(&'static str, Vec<usize>)> {
    let mut x = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
    let mut draw = |n: usize| {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        (x % n.max(1) as u64) as usize
    };
    let room = len.saturating_sub(45 * FRAMES_PER_MIN);
    let resume = draw(room);
    let seek = (8 * FRAMES_PER_MIN, draw(room));
    vec![
        ("start", play(len, 0, None)),
        ("resume-seek", play(len, resume, Some(seek))),
    ]
}

#[derive(Default)]
struct Counts {
    plays: BTreeMap<&'static str, (usize, usize)>,
    failing_titles: BTreeMap<String, usize>,
    failing_units: BTreeMap<String, usize>,
    useful: (usize, usize),
}

#[test]
#[ignore = "needs MQ_AUDIO_BENCH"]
fn audio_bench() {
    let dir = std::path::PathBuf::from(std::env::var("MQ_AUDIO_BENCH").unwrap());
    let keys: Vec<String> = match std::env::var("MQ_AUDIO_TITLES") {
        Ok(file) => std::fs::read_to_string(file)
            .unwrap()
            .lines()
            .map(str::to_owned)
            .collect(),
        Err(_) => std::fs::read_dir(&dir)
            .unwrap()
            .filter_map(|e| {
                let name = e.ok()?.file_name().into_string().ok()?;
                let key = name.strip_suffix(".json")?;
                (!key.ends_with(".rows")).then(|| key.to_owned())
            })
            .collect(),
    };
    let titles: Vec<Title> = keys.iter().filter_map(|k| load(&dir, k)).collect();
    let mut out = std::fs::File::create(std::env::var("MQ_AUDIO_OUT").unwrap()).unwrap();
    let mut counts = Counts::default();
    let mut fit = Fit::default();
    for (t, title) in titles.iter().enumerate() {
        for (kind, id, cues, truth) in pairs(&titles, t) {
            let seed = id.bytes().fold(t as u64, |a, b| {
                a.wrapping_mul(31).wrapping_add(u64::from(b))
            });
            for (how, frames) in plays(title.probs.len(), seed) {
                let outcome = run_play(&title.probs, &frames, &cues, title.r25);
                let wrong = false_apply(&outcome, truth);
                record(&mut counts, title, kind, truth, &outcome, wrong);
                let committed = outcome
                    .committed
                    .map(|(v, m)| json!({"verdict": format!("{v:?}"), "minute": m}));
                let line = json!({"title": title.key, "unit": title.unit, "kind": kind, "row": id, "play": how,
                    "truth": truth.map(|(r, o)| json!([r, o])), "committed": committed,
                    "withdrawn": outcome.withdrawn, "false_apply": wrong});
                writeln!(out, "{line}").unwrap();
                if how == "start" {
                    let end = (ACQUIRE_MIN * FRAMES_PER_MIN).min(frames.len());
                    fit.add(
                        kind,
                        audio::measure(&heard(&title.probs, &frames[..end]), &cues, title.r25),
                    );
                }
            }
        }
    }
    let summary = json!({"summary": {"titles": titles.len(), "plays": counts.plays,
        "failing_titles": counts.failing_titles, "failing_units": counts.failing_units,
        "useful_commits": counts.useful.0, "useful_plays": counts.useful.1}, "fit": fit.result()});
    writeln!(out, "{summary}").unwrap();
    println!("{summary}");
}

type Pair = (&'static str, String, Vec<(u32, u32)>, Option<(f64, i64)>);

/// The pairs of title `t`: its controls, its shifted rows, synthetic
/// positives from its first control, and the first row of every
/// other title as a negative.
fn pairs(titles: &[Title], t: usize) -> Vec<Pair> {
    let title = &titles[t];
    let mut out: Vec<Pair> = Vec::new();
    for (id, cues) in &title.controls {
        out.push(("control", id.clone(), cues.clone(), None));
    }
    for (id, cues, r, o) in &title.shifted {
        out.push(("shifted", id.clone(), cues.clone(), Some((*r, *o))));
    }
    if let Some((id, cues)) = title.controls.first() {
        for o in SYNTHETIC_MS {
            out.push((
                "synthetic",
                format!("{id}{o:+}"),
                moved(cues, 1.0, o),
                Some((1.0, o)),
            ));
        }
        if let Some(r) = title.r25 {
            out.push((
                "synthetic",
                format!("{id}x{r:.4}"),
                moved(cues, r, 0),
                Some((r, 0)),
            ));
        }
    }
    for (o, other) in titles.iter().enumerate().filter(|&(o, _)| o != t) {
        if let Some((id, cues)) = &other.first {
            out.push((
                "negative",
                format!("{}:{id}", titles[o].key),
                cues.clone(),
                None,
            ));
        }
    }
    out
}

fn record(
    c: &mut Counts,
    title: &Title,
    kind: &'static str,
    truth: Option<(f64, i64)>,
    o: &Outcome,
    wrong: bool,
) {
    let entry = c.plays.entry(kind).or_default();
    entry.0 += 1;
    entry.1 += usize::from(wrong);
    if wrong {
        *c.failing_titles.entry(title.key.clone()).or_default() += 1;
        *c.failing_units.entry(title.unit.clone()).or_default() += 1;
    }
    let needs_fix = truth.is_some_and(|(r, off)| r != 1.0 || off.abs() > AUDIO_FITS_MS + 100);
    if needs_fix {
        c.useful.1 += 1;
        c.useful.0 +=
            usize::from(!wrong && matches!(o.committed, Some((Verdict::Fixed { .. }, _))));
    }
}

/// The tuning fit: earshot's lag and the in-sync spread from the
/// controls, and the lone peak and z the negatives reach.
#[derive(Default)]
struct Fit {
    in_sync_ms: Vec<i64>,
    negative_lone: f64,
    negative_z: f64,
}

impl Fit {
    fn add(&mut self, kind: &str, m: Option<Measure>) {
        let Some(m) = m else { return };
        match kind {
            "control" if m.ratio == 1.0 => self.in_sync_ms.push(m.offset_ms),
            "negative" => {
                self.negative_lone = self.negative_lone.max(m.lone);
                self.negative_z = self.negative_z.max(m.z);
            }
            _ => {}
        }
    }

    fn result(&self) -> Value {
        let mut sorted = self.in_sync_ms.clone();
        sorted.sort_unstable();
        let Some(&lag) = sorted.get(sorted.len() / 2) else {
            return json!({"in_sync": 0});
        };
        let spread = sorted.iter().map(|o| (o - lag).abs()).max().unwrap_or(0);
        json!({"in_sync": sorted.len(), "lag_ms": lag, "lag_ms_now": LAG_MS,
            "audio_fits_ms": (spread + 100).min(audio::AUDIO_FITS_CAP_MS),
            "audio_fits_over_cap": spread + 100 > audio::AUDIO_FITS_CAP_MS,
            "negative_lone_max": self.negative_lone, "negative_z_max": self.negative_z})
    }
}
