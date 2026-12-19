//! `GET /v1/deck/{id}` through a real relay (plans/loading-deck-build.md 4).

use mq_deck::{DeckId, FACTS_VERSION, TitleFacts};
use mq_sync_server::{Config, DeckBuild, router};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicI64, AtomicUsize, Ordering};
use std::time::Duration;

const DAY_MS: i64 = 24 * 60 * 60 * 1000;

/// A relay behind the trusted proxy with the deck at `deck.sqlite`; every
/// request comes from `from` as Cloudflare names it.
async fn relay(config: Config, from: &'static str) -> (String, PathBuf) {
    let mut b = [0u8; 8];
    getrandom::fill(&mut b).unwrap();
    let dir = std::env::temp_dir().join(format!("mq-deck-{}", hex::encode(b)));
    std::fs::create_dir_all(&dir).unwrap();
    let deck = dir.join("deck.sqlite");
    let config = Config {
        trust_proxy: true,
        deck: config.deck.map(|_| deck.clone()),
        ..config
    };
    let app = router(&dir.join("relay.sqlite"), config)
        .unwrap()
        .layer(axum::middleware::from_fn(
            move |mut request: axum::extract::Request, next: axum::middleware::Next| {
                request
                    .headers_mut()
                    .insert("cf-connecting-ip", from.parse().unwrap());
                next.run(request)
            },
        ));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { mq_sync_server::serve(listener, app).await.unwrap() });
    (base, deck)
}

/// A deck relay whose builds take `delay` and give `facts`, counted.
fn with_build(delay: Duration, facts: fn(&DeckId) -> TitleFacts) -> (Config, Arc<AtomicUsize>) {
    let builds = Arc::new(AtomicUsize::new(0));
    let count = builds.clone();
    let build = DeckBuild(Arc::new(move |id: DeckId| {
        count.fetch_add(1, Ordering::SeqCst);
        Box::pin(async move {
            tokio::time::sleep(delay).await;
            facts(&id)
        })
    }));
    let config = Config {
        deck: Some(PathBuf::new()),
        deck_build: Some(build),
        ..Config::default()
    };
    (config, builds)
}

fn found(id: &DeckId) -> TitleFacts {
    TitleFacts {
        version: FACTS_VERSION,
        complete: true,
        name: id.to_string(),
        ratio: Some("2.39:1".into()),
        ..TitleFacts::default()
    }
}

fn partial(id: &DeckId) -> TitleFacts {
    TitleFacts {
        complete: false,
        ..found(id)
    }
}

fn nothing(id: &DeckId) -> TitleFacts {
    TitleFacts {
        version: FACTS_VERSION,
        complete: true,
        name: id.to_string(),
        ..TitleFacts::default()
    }
}

/// The tests' browser. reqwest takes rustls without a crypto provider here;
/// mq-http's client installs the one the workspace uses (ring), once.
fn browser() -> reqwest::Client {
    let _ = mq_http::HttpClient::new(mq_http::ClientConfig::default());
    reqwest::Client::new()
}

async fn get(base: &str, id: &str) -> (u16, Option<String>, serde_json::Value) {
    let response = browser()
        .get(format!("{base}/v1/deck/{id}"))
        .send()
        .await
        .unwrap();
    let status = response.status().as_u16();
    let retry = response
        .headers()
        .get("retry-after")
        .map(|v| v.to_str().unwrap().to_owned());
    let text = response.text().await.unwrap_or_default();
    (
        status,
        retry,
        serde_json::from_str(&text).unwrap_or_default(),
    )
}

fn today() -> i64 {
    mq_library::hlc::now_ms() as i64 / DAY_MS
}

#[tokio::test]
async fn without_the_flag_there_is_no_route() {
    let (base, _) = relay(Config::default(), "203.0.113.9").await;
    assert_eq!(get(&base, "tt0083658").await.0, 404);
}

#[tokio::test]
async fn anything_but_a_title_id_is_refused() {
    let (config, builds) = with_build(Duration::ZERO, found);
    let (base, _) = relay(config, "203.0.113.9").await;
    for bad in [
        "tt123456",
        "tt1234567890",
        "nm0000001",
        "tt0083658:1",
        "tt0083658:1:1:1",
        "tt0083658:1234:1",
        "tt0083658:1:12345",
        "tt0083658:a:1",
        "TT0083658",
    ] {
        let (status, _, answer) = get(&base, bad).await;
        assert_eq!(
            (status, answer["code"].as_str()),
            (400, Some("badId")),
            "{bad}"
        );
    }
    assert_eq!(builds.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn a_miss_builds_and_the_next_ask_is_a_hit() {
    let (config, builds) = with_build(Duration::ZERO, found);
    let (base, _) = relay(config, "203.0.113.9").await;
    for id in ["tt0083658", "tt0903747:1:1"] {
        for _ in 0..3 {
            let (status, _, facts) = get(&base, id).await;
            assert_eq!(status, 200);
            assert_eq!(facts["name"], id);
            assert_eq!(facts["version"], FACTS_VERSION);
        }
    }
    // A series and its episode are rows of their own.
    assert_eq!(builds.load(Ordering::SeqCst), 2);
}

#[tokio::test]
async fn ten_askers_for_one_title_cause_one_build() {
    let (config, builds) = with_build(Duration::from_millis(500), found);
    let (base, _) = relay(config, "203.0.113.9").await;
    let asks: Vec<_> = (0..10)
        .map(|_| {
            let base = base.clone();
            tokio::spawn(async move { get(&base, "tt0083658").await })
        })
        .collect();
    for ask in asks {
        let (status, _, facts) = ask.await.unwrap();
        assert_eq!((status, facts["name"].as_str()), (200, Some("tt0083658")));
    }
    assert_eq!(builds.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn another_title_while_busy_waits_and_starts_nothing() {
    let (config, builds) = with_build(Duration::from_millis(1500), found);
    let (base, _) = relay(config, "203.0.113.9").await;
    let first = {
        let base = base.clone();
        tokio::spawn(async move { get(&base, "tt0083658").await })
    };
    tokio::time::sleep(Duration::from_millis(300)).await;
    let (status, retry, answer) = get(&base, "tt1856101").await;
    assert_eq!(
        (status, retry.as_deref(), answer["code"].as_str()),
        (503, Some("5"), Some("deckBusy"))
    );
    assert_eq!(first.await.unwrap().0, 200);
    assert_eq!(builds.load(Ordering::SeqCst), 1);
    // Free again: the second title builds now.
    assert_eq!(get(&base, "tt1856101").await.0, 200);
    assert_eq!(builds.load(Ordering::SeqCst), 2);
}

#[tokio::test]
async fn misses_over_the_address_budget_get_429_and_hits_stay_free() {
    let (config, builds) = with_build(Duration::ZERO, found);
    let (base, _) = relay(config, "203.0.113.9").await;
    for n in 0..6 {
        assert_eq!(get(&base, &format!("tt100000{n}")).await.0, 200, "{n}");
    }
    let (status, retry, answer) = get(&base, "tt1000009").await;
    assert_eq!(
        (status, retry.as_deref(), answer["code"].as_str()),
        (429, Some("60"), Some("busy"))
    );
    assert_eq!(builds.load(Ordering::SeqCst), 6);
    for _ in 0..10 {
        assert_eq!(get(&base, "tt1000000").await.0, 200);
    }
}

#[tokio::test]
async fn a_slow_build_answers_later_from_the_cache() {
    let (config, builds) = with_build(Duration::from_secs(22), found);
    let (base, _) = relay(config, "203.0.113.9").await;
    let (status, retry, answer) = get(&base, "tt0083658").await;
    assert_eq!(
        (status, retry.as_deref(), answer["code"].as_str()),
        (503, Some("10"), Some("deckBuilding"))
    );
    // The build goes on without the asker and fills the row.
    tokio::time::sleep(Duration::from_secs(3)).await;
    let (status, _, facts) = get(&base, "tt0083658").await;
    assert_eq!((status, facts["name"].as_str()), (200, Some("tt0083658")));
    assert_eq!(builds.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn a_row_of_an_older_version_is_built_again() {
    let (config, builds) = with_build(Duration::ZERO, found);
    let (base, db) = relay(config, "203.0.113.9").await;
    assert_eq!(get(&base, "tt0083658").await.0, 200);
    rusqlite::Connection::open(&db)
        .unwrap()
        .execute(
            "UPDATE decks SET version = ?1",
            [i64::from(FACTS_VERSION) - 1],
        )
        .unwrap();
    assert_eq!(get(&base, "tt0083658").await.0, 200);
    assert_eq!(builds.load(Ordering::SeqCst), 2);
}

/// Complete facts keep 30 days, incomplete ones a day, a title nothing was
/// found for a week.
#[tokio::test]
async fn rows_expire_by_what_their_build_found() {
    for (facts, days) in [
        (partial as fn(&DeckId) -> TitleFacts, 1),
        (nothing, 7),
        (found, 30),
    ] {
        let clock = Arc::new(AtomicI64::new(0));
        let (config, builds) = with_build(Duration::ZERO, facts);
        let config = Config {
            clock_offset_ms: clock.clone(),
            ..config
        };
        let (base, _) = relay(config, "203.0.113.9").await;
        assert_eq!(get(&base, "tt0083658").await.0, 200);
        // Still fresh on its last day (built at the day's start at the latest).
        clock.store((days - 1) * DAY_MS, Ordering::SeqCst);
        assert_eq!(get(&base, "tt0083658").await.0, 200);
        assert_eq!(builds.load(Ordering::SeqCst), 1, "{days} days");
        clock.store(days * DAY_MS, Ordering::SeqCst);
        assert_eq!(get(&base, "tt0083658").await.0, 200);
        assert_eq!(builds.load(Ordering::SeqCst), 2, "{days} days");
    }
}

#[tokio::test]
async fn the_file_holds_no_address_and_no_time_finer_than_a_day() {
    let (config, _) = with_build(Duration::ZERO, found);
    let (base, db) = relay(config, "203.0.113.9").await;
    assert_eq!(get(&base, "tt0083658").await.0, 200);
    let conn = rusqlite::Connection::open(&db).unwrap();
    let columns: Vec<String> = conn
        .prepare("SELECT name FROM pragma_table_info('decks')")
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap();
    assert_eq!(
        columns,
        ["id", "facts_json", "built_day", "keep_days", "version"]
    );
    let day: i64 = conn
        .query_row("SELECT built_day FROM decks", [], |r| r.get(0))
        .unwrap();
    assert!((today() - 1..=today()).contains(&day), "{day}");
    drop(conn);
    for file in [db.clone(), db.with_extension("sqlite-wal")] {
        let bytes = std::fs::read(&file).unwrap_or_default();
        assert!(
            !String::from_utf8_lossy(&bytes).contains("203.0.113.9"),
            "{}",
            file.display()
        );
    }
}

#[tokio::test]
async fn rows_past_60_days_go_in_the_hourly_pass() {
    let (config, _) = with_build(Duration::ZERO, found);
    let config = Config {
        housekeeping_every: Duration::from_millis(100),
        ..config
    };
    let (base, db) = relay(config, "203.0.113.9").await;
    assert_eq!(get(&base, "tt0083658").await.0, 200);
    rusqlite::Connection::open(&db)
        .unwrap()
        .execute(
            "INSERT INTO decks (id, facts_json, built_day, keep_days, version)
             VALUES ('tt0000001', '{}', ?1, 30, ?2)",
            [today() - 61, i64::from(FACTS_VERSION)],
        )
        .unwrap();
    tokio::time::sleep(Duration::from_millis(500)).await;
    let ids: Vec<String> = rusqlite::Connection::open(&db)
        .unwrap()
        .prepare("SELECT id FROM decks")
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap();
    assert_eq!(ids, ["tt0083658"]);
}

/// The real build against a host that knows nothing still answers, with
/// facts of this version.
#[tokio::test]
async fn the_real_build_answers_from_a_host_that_knows_nothing() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let upstream = format!("http://{}/", listener.local_addr().unwrap());
    tokio::spawn(async move {
        let app = axum::Router::new().fallback(|| async { axum::http::StatusCode::NOT_FOUND });
        axum::serve(listener, app).await.unwrap();
    });
    let url = url::Url::parse(&upstream).unwrap();
    let config = Config {
        deck: Some(PathBuf::new()),
        deck_sources: mq_deck::build::Sources {
            wikidata: url.join("w/api.php").unwrap(),
            tvmaze: url.clone(),
            cinemeta: url,
            private_ok: true,
            ..Default::default()
        },
        ..Config::default()
    };
    let (base, _) = relay(config, "203.0.113.9").await;
    let (status, _, facts) = get(&base, "tt0083658").await;
    assert_eq!(
        (status, facts["version"].as_u64()),
        (200, Some(u64::from(FACTS_VERSION)))
    );
}

/// A refresh that came back incomplete keeps the complete facts it would
/// replace, and is tried again a day later.
#[tokio::test]
async fn a_worse_refresh_keeps_the_complete_facts() {
    let builds = Arc::new(AtomicUsize::new(0));
    let count = builds.clone();
    let build = DeckBuild(Arc::new(move |id: DeckId| {
        let n = count.fetch_add(1, Ordering::SeqCst);
        Box::pin(async move { if n == 0 { found(&id) } else { partial(&id) } })
    }));
    let clock = Arc::new(AtomicI64::new(0));
    let config = Config {
        deck: Some(PathBuf::new()),
        deck_build: Some(build),
        clock_offset_ms: clock.clone(),
        ..Config::default()
    };
    let (base, _) = relay(config, "203.0.113.9").await;
    assert_eq!(get(&base, "tt0083658").await.2["ratio"], "2.39:1");
    clock.store(30 * DAY_MS, Ordering::SeqCst);
    let (status, _, facts) = get(&base, "tt0083658").await;
    assert_eq!((status, builds.load(Ordering::SeqCst)), (200, 2));
    assert_eq!(facts["ratio"], "2.39:1");
    assert_eq!(facts["complete"], true);
    clock.store(31 * DAY_MS, Ordering::SeqCst);
    get(&base, "tt0083658").await;
    assert_eq!(builds.load(Ordering::SeqCst), 3);
}
