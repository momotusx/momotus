//! Records the fixtures tests/build.rs replays: runs the build against the
//! live services and writes every answer it read, trimmed to the parts the
//! build reads, plus the facts it made.
//!
//! cargo run -p mq-deck --features fetch --example record [ids...]
//!
//! Without ids it records the five titles the tests use. Each title goes to
//! tests/fixtures/<id with ":" as "-">/: answers.json maps a request (the
//! source's name, then the URL past the source's base, as the fake host sees
//! it) to its trimmed answer, or null for a 404; facts.json is the build's
//! result. Requests go one at a time, as the relay's do.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use mq_deck::DeckId;
use mq_deck::build::{Sources, build, user_agent};
use mq_http::{ClientConfig, HttpClient};

const TITLES: [&str; 5] = [
    "tt0083658",
    "tt1856101",
    "tt0903747",
    "tt0903747:1:1",
    "tt2281299",
];

#[tokio::main]
async fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let ids: Vec<String> = if args.is_empty() {
        TITLES.map(String::from).to_vec()
    } else {
        args
    };
    let http = HttpClient::new(ClientConfig {
        user_agent: user_agent(),
        ..Default::default()
    })
    .expect("http client");
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    for id in ids {
        let deck_id = DeckId::parse(&id).expect("an IMDb id");
        let tap = Arc::new(Mutex::new(Vec::new()));
        let sources = Sources {
            record: Some(tap.clone()),
            ..Default::default()
        };
        let started = std::time::Instant::now();
        let facts = build(&http, &sources, &deck_id).await;
        let bases = [
            ("wikidata", sources.wikidata.as_str()),
            ("tvmaze/", sources.tvmaze.as_str()),
            ("cinemeta/", sources.cinemeta.as_str()),
        ];
        let mut answers = BTreeMap::new();
        let taken = std::mem::take(&mut *tap.lock().expect("tap"));
        let requests = taken.len();
        for (url, body) in taken {
            let (name, base) = bases
                .iter()
                .find(|(_, base)| url.as_str().starts_with(base))
                .expect("a known source");
            let key = format!("{name}{}", &url.as_str()[base.len()..]);
            let value: Option<serde_json::Value> =
                body.map(|b| serde_json::from_str(&b).expect("recorded json"));
            answers.insert(key, value);
        }
        let dir = root.join(id.replace(':', "-"));
        std::fs::create_dir_all(&dir).expect("fixture dir");
        // One answer a line, so a re-recording diffs by request.
        let lines: Vec<String> = answers
            .iter()
            .map(|(k, v)| {
                format!(
                    "{}:{}",
                    serde_json::to_string(k).expect("key"),
                    serde_json::to_string(v).expect("answer")
                )
            })
            .collect();
        std::fs::write(
            dir.join("answers.json"),
            format!("{{\n{}\n}}\n", lines.join(",\n")),
        )
        .expect("answers.json");
        std::fs::write(
            dir.join("facts.json"),
            serde_json::to_string_pretty(&facts).expect("facts") + "\n",
        )
        .expect("facts.json");
        println!(
            "{id}: {requests} requests in {:.0} s, complete {}",
            started.elapsed().as_secs_f64(),
            facts.complete
        );
    }
}
