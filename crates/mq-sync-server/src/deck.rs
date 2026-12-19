//! `GET /v1/deck/{id}` (plans/loading-deck-build.md 4): a title's facts for
//! the loading deck, built from Wikidata and TVmaze and kept per title in
//! their own database beside the relay's.
//!
//! Nothing here can reach sync: its own file, its own connection and lock,
//! its own budget slot. The relay keeps titles, never who asked: no address
//! and no time finer than a day is written, and no log line names a title.
//! One build runs relay-wide at a time, so a cold title costs Wikimedia a
//! few dozen sequential calls and never more at once.

use crate::{AppState, client, identity, limited, per_address};
use axum::extract::{ConnectInfo, Path as UrlPath, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use mq_deck::build::Sources;
use mq_deck::{DeckId, FACTS_VERSION, TitleFacts};
use mq_http::{ClientConfig, HttpClient};
use rusqlite::{Connection, OptionalExtension, params};
use std::future::Future;
use std::net::SocketAddr;
use std::path::Path;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::watch;

/// Builds started a minute per address and relay-wide; cache hits, a wait
/// for the build already running and "busy" answers cost nothing upstream
/// and are free.
pub(crate) const DECK: (usize, u32, u32) = (9, 6, 120);
const DAY_MS: u64 = 24 * 60 * 60 * 1000;
/// Days a row stays fresh: complete facts, facts a failed lookup left
/// incomplete, and a title nothing was found for.
const COMPLETE_DAYS: i64 = 30;
const INCOMPLETE_DAYS: i64 = 1;
const EMPTY_DAYS: i64 = 7;
/// Rows older than this go in the hourly pass.
pub(crate) const KEEP_DAYS: i64 = 60;
/// How long a request waits for a build before it hears "try again".
const ANSWER_WAIT: Duration = Duration::from_secs(20);
/// The longest any build runs.
const BUILD_CAP: Duration = Duration::from_secs(120);
const SCHEMA_VERSION: i64 = 1;

/// A build in place of [`mq_deck::build::build`]: tests count builds and
/// make them slow with it.
type BuildFn = dyn Fn(DeckId) -> Pin<Box<dyn Future<Output = TitleFacts> + Send>> + Send + Sync;

#[derive(Clone)]
pub struct DeckBuild(pub Arc<BuildFn>);

impl std::fmt::Debug for DeckBuild {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("DeckBuild")
    }
}

/// Where a running build's answer comes: the facts as JSON once stored.
type Answer = watch::Receiver<Option<Arc<str>>>;

pub(crate) struct Deck {
    db: Mutex<Connection>,
    http: HttpClient,
    sources: Sources,
    build: Option<DeckBuild>,
    /// The one build running relay-wide: its title and its answer.
    building: Mutex<Option<(String, Answer)>>,
}

impl Deck {
    pub(crate) fn open(
        path: &Path,
        sources: Sources,
        build: Option<DeckBuild>,
    ) -> Result<Self, String> {
        let db = Connection::open(path).map_err(|e| e.to_string())?;
        db.execute_batch(
            "PRAGMA journal_mode = WAL;
             CREATE TABLE IF NOT EXISTS decks (
                 id         TEXT PRIMARY KEY,
                 facts_json TEXT NOT NULL,
                 built_day  INTEGER NOT NULL,
                 keep_days  INTEGER NOT NULL,
                 version    INTEGER NOT NULL
             );
             CREATE INDEX IF NOT EXISTS decks_day ON decks (built_day);",
        )
        .map_err(|e| e.to_string())?;
        let version: i64 = db
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .map_err(|e| e.to_string())?;
        match version {
            0 => db
                .execute_batch(&format!("PRAGMA user_version = {SCHEMA_VERSION}"))
                .map_err(|e| e.to_string())?,
            SCHEMA_VERSION => {}
            other => {
                return Err(format!(
                    "deck database version {other}, this build writes {SCHEMA_VERSION}"
                ));
            }
        }
        let http = HttpClient::new(ClientConfig {
            user_agent: mq_deck::build::user_agent(),
            ..ClientConfig::default()
        })
        .map_err(|e| e.to_string())?;
        Ok(Self {
            db: Mutex::new(db),
            http,
            sources,
            build,
            building: Mutex::default(),
        })
    }

    fn db(&self) -> std::sync::MutexGuard<'_, Connection> {
        self.db.lock().unwrap_or_else(|p| p.into_inner())
    }

    fn building(&self) -> std::sync::MutexGuard<'_, Option<(String, Answer)>> {
        self.building.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// The row for `id` when it is of this build's version and still fresh.
    fn fresh(&self, id: &str, today: i64) -> Option<String> {
        self.db()
            .query_row(
                "SELECT facts_json FROM decks
                 WHERE id = ?1 AND version = ?2 AND built_day + keep_days > ?3",
                params![id, FACTS_VERSION, today],
                |r| r.get(0),
            )
            .optional()
            .unwrap_or_else(|e| {
                tracing::error!("deck read: {e}");
                None
            })
    }

    /// The row for `id` of this build's version, however old: served when
    /// the builder is busy, and kept when a refresh came back worse.
    fn kept(&self, id: &str) -> Option<String> {
        self.db()
            .query_row(
                "SELECT facts_json FROM decks WHERE id = ?1 AND version = ?2",
                params![id, FACTS_VERSION],
                |r| r.get(0),
            )
            .optional()
            .unwrap_or_else(|e| {
                tracing::error!("deck read: {e}");
                None
            })
    }

    fn store(&self, id: &str, json: &str, today: i64, keep: i64) -> rusqlite::Result<()> {
        self.db().execute(
            "INSERT OR REPLACE INTO decks (id, facts_json, built_day, keep_days, version)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![id, json, today, keep, FACTS_VERSION],
        )?;
        Ok(())
    }

    async fn build(&self, id: &DeckId) -> TitleFacts {
        match &self.build {
            Some(build) => (build.0)(id.clone()).await,
            None => mq_deck::build::build(&self.http, &self.sources, id).await,
        }
    }

    /// Hourly: rows past `KEEP_DAYS` go, and the write-ahead log is emptied.
    pub(crate) fn housekeeping(&self, now: u64) {
        let db = self.db();
        if let Err(e) = db.execute(
            "DELETE FROM decks WHERE built_day < ?1",
            params![day(now) - KEEP_DAYS],
        ) {
            tracing::error!("deck retention: {e}");
        }
        if let Err(e) = db.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(())) {
            tracing::warn!("deck checkpoint: {e}");
        }
    }
}

fn day(now: u64) -> i64 {
    (now / DAY_MS) as i64
}

/// How long a build's row stays fresh. The name and year come from the
/// meta addon, so facts with nothing else are a title nothing was found for.
fn keep_days(facts: &TitleFacts) -> i64 {
    // An episode's row always names its season and number, a series' always
    // has its (maybe empty) block: neither counts as found.
    let bare = TitleFacts {
        version: facts.version,
        complete: facts.complete,
        name: facts.name.clone(),
        year: facts.year,
        episode: facts
            .episode
            .as_ref()
            .map(|e| mq_deck::facts::EpisodeFacts {
                season: e.season,
                number: e.number,
                ..Default::default()
            }),
        series: facts
            .series
            .clone()
            .filter(|s| *s == mq_deck::facts::SeriesFacts::default()),
        ..TitleFacts::default()
    };
    match () {
        _ if !facts.complete => INCOMPLETE_DAYS,
        _ if *facts == bare => EMPTY_DAYS,
        _ => COMPLETE_DAYS,
    }
}

fn facts(json: impl Into<String>) -> Response {
    ([(header::CONTENT_TYPE, "application/json")], json.into()).into_response()
}

fn retry_after(mut response: Response, seconds: u32) -> Response {
    response
        .headers_mut()
        .insert(header::RETRY_AFTER, HeaderValue::from(seconds));
    response
}

pub(crate) async fn answer(
    State(state): State<AppState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    UrlPath(id): UrlPath<String>,
) -> Response {
    let Some(deck) = state.deck.clone() else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let Some(id) = DeckId::parse(&id) else {
        return identity::coded(StatusCode::BAD_REQUEST, "badId", "not a title id");
    };
    let key = id.to_string();
    if let Some(found) = deck.fresh(&key, day(state.now_ms())) {
        return facts(found);
    }
    let address = match client(&state, peer, &headers) {
        Ok(address) => address,
        Err(refused) => return refused,
    };
    let mut wait = {
        let mut building = deck.building();
        match &*building {
            Some((title, answer)) if *title == key => answer.clone(),
            Some(_) => {
                // Old facts beat none while another title is looked up.
                if let Some(old) = deck.kept(&key) {
                    return facts(old);
                }
                let busy = identity::coded(
                    StatusCode::SERVICE_UNAVAILABLE,
                    "deckBusy",
                    "another title is being looked up",
                );
                return retry_after(busy, 5);
            }
            None => {
                // A build that ended between the look above and this lock
                // left its row.
                if let Some(found) = deck.fresh(&key, day(state.now_ms())) {
                    return facts(found);
                }
                if limited(&state, address, per_address(&state, DECK)) {
                    let over =
                        identity::coded(StatusCode::TOO_MANY_REQUESTS, "busy", "too many titles");
                    return retry_after(over, 60);
                }
                let (done, answer) = watch::channel(None);
                *building = Some((key.clone(), answer.clone()));
                tokio::spawn(run(state.clone(), deck.clone(), id, key.clone(), done));
                answer
            }
        }
    };
    match tokio::time::timeout(ANSWER_WAIT, wait.wait_for(Option::is_some)).await {
        Ok(Ok(found)) => facts(found.as_deref().unwrap_or_default()),
        // Still building (it fills the row when done), or the build died:
        // an expired row's old facts in the meantime.
        _ => {
            if let Some(old) = deck.kept(&key) {
                return facts(old);
            }
            let later = identity::coded(
                StatusCode::SERVICE_UNAVAILABLE,
                "deckBuilding",
                "the facts are still being looked up",
            );
            retry_after(later, 10)
        }
    }
}

/// One build: stored, then answered, then the builder is free, however the
/// build ends (a panic included).
async fn run(
    state: AppState,
    deck: Arc<Deck>,
    id: DeckId,
    key: String,
    done: watch::Sender<Option<Arc<str>>>,
) {
    struct Free<'a>(&'a Deck);
    impl Drop for Free<'_> {
        fn drop(&mut self) {
            *self.0.building() = None;
        }
    }
    let _free = Free(&deck);
    let facts = match tokio::time::timeout(BUILD_CAP, deck.build(&id)).await {
        Ok(facts) => facts,
        Err(_) => {
            tracing::warn!(
                "a deck build ran past {} s; kept as incomplete",
                BUILD_CAP.as_secs()
            );
            TitleFacts {
                version: FACTS_VERSION,
                ..TitleFacts::default()
            }
        }
    };
    let json: Arc<str> = match serde_json::to_string(&facts) {
        Ok(json) => json.into(),
        Err(e) => {
            tracing::error!("deck facts: {e}");
            return;
        }
    };
    // A refresh that came back incomplete (rate limits, the cap) keeps the
    // complete facts it would replace, and tries again after a day.
    let old_complete = (!facts.complete)
        .then(|| deck.kept(&key))
        .flatten()
        .filter(|old| serde_json::from_str::<TitleFacts>(old).is_ok_and(|f| f.complete));
    let (json, keep) = match old_complete {
        Some(old) => (Arc::<str>::from(old), INCOMPLETE_DAYS),
        None => (json, keep_days(&facts)),
    };
    if let Err(e) = deck.store(&key, &json, day(state.now_ms()), keep) {
        tracing::error!("deck store: {e}");
    }
    done.send_replace(Some(json));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rows_keep_by_what_the_build_found() {
        let mut found = TitleFacts {
            version: FACTS_VERSION,
            complete: true,
            name: "Blade Runner".into(),
            year: Some(1982),
            ..TitleFacts::default()
        };
        assert_eq!(keep_days(&found), EMPTY_DAYS);
        found.ratio = Some("2.39:1".into());
        assert_eq!(keep_days(&found), COMPLETE_DAYS);
        found.complete = false;
        assert_eq!(keep_days(&found), INCOMPLETE_DAYS);
    }

    #[test]
    fn an_episode_or_series_nothing_was_found_for_keeps_a_week() {
        let mut episode = TitleFacts {
            version: FACTS_VERSION,
            complete: true,
            name: "Pilot".into(),
            episode: Some(mq_deck::facts::EpisodeFacts {
                season: 1,
                number: 1,
                ..Default::default()
            }),
            series: Some(mq_deck::facts::SeriesFacts::default()),
            ..TitleFacts::default()
        };
        assert_eq!(keep_days(&episode), EMPTY_DAYS);
        if let Some(e) = episode.episode.as_mut() {
            e.title = "Pilot".into();
        }
        assert_eq!(keep_days(&episode), COMPLETE_DAYS);
    }
}
