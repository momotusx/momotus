//! `POST /v1/reports` (plans/error-reports.md 7, 8): error and crash reports
//! from the apps, kept 30 days in their own database beside the relay's.
//!
//! Nothing here can reach sync: its own file, its own connection and lock,
//! its own budget slot. No client address is written anywhere: the limits
//! live in memory, as the rest of the relay's do. A report carries no
//! identifier; `batch` is a number this relay draws per request, so the
//! nightly summary can bound how many devices a group touched.

use crate::{AppState, client, identity, limited};
use axum::body::Bytes;
use axum::extract::{ConnectInfo, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use rusqlite::{Connection, params};
use serde_json::json;
use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr};
use std::path::Path;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};

/// Requests a minute per address and relay-wide.
pub(crate) const REPORTS: (usize, u32, u32) = (8, 6, 600);
/// Reports one address may have stored in a day (the honest app sends far
/// fewer: its queue holds 30); the last 20 are for crash kinds only.
pub(crate) const PER_ADDRESS_DAY: u32 = 100;
const PER_ADDRESS_OTHER: u32 = 80;
/// Reports stored in a day across the relay; the last 2,000 are for crash
/// kinds only, and `playback` rows (up to 6 KB with a session) stop at 5,000
/// (plans/telemetry-v2-2026-12-13.md 2.4).
pub(crate) const RELAY_DAY: i64 = 20_000;
const RELAY_DAY_OTHER: i64 = 18_000;
pub(crate) const PLAYBACK_DAY: i64 = 5_000;
/// Live pages of the database, in bytes; the last 64 MB are for crash kinds.
pub(crate) const MAX_LIVE_BYTES: i64 = 2 * 1024 * 1024 * 1024;
const CRASH_BYTES: i64 = 64 * 1024 * 1024;
/// Days a report is kept.
pub(crate) const KEEP_DAYS: i64 = 30;
const DAY_MS: u64 = 24 * 60 * 60 * 1000;
const SCHEMA_VERSION: i64 = 1;

/// What `admit` did with a batch.
struct Admitted {
    stored: usize,
    dropped: usize,
    /// A row met the store's own caps (rows a day, bytes).
    full: bool,
    /// A row met a reserve kept for crash kinds (relay-wide or the
    /// address's), or the day cap for plays.
    reserved: bool,
}

/// Seconds until the next UTC day, when the day caps start over.
fn until_tomorrow(now: u64) -> u32 {
    ((DAY_MS - now % DAY_MS) / 1000).max(1) as u32
}

pub(crate) struct Reports {
    db: Mutex<Connection>,
    /// Reports stored per address in the current day window: (start, count).
    daily: Mutex<HashMap<IpAddr, (u64, u32)>>,
    accepted: AtomicU64,
    refused: AtomicU64,
    capped: AtomicU64,
    /// When the relay-wide cap was last logged, so a flood logs once an hour.
    full_logged_ms: AtomicU64,
}

impl Reports {
    /// Opens or creates the database. `auto_vacuum` only takes effect on a
    /// file with no table yet, so it is set first; `secure_delete` overwrites
    /// what retention deletes.
    pub(crate) fn open(path: &Path) -> rusqlite::Result<Self> {
        let db = Connection::open(path)?;
        db.execute_batch(
            "PRAGMA auto_vacuum = INCREMENTAL;
             PRAGMA journal_mode = WAL;
             PRAGMA secure_delete = ON;
             CREATE TABLE IF NOT EXISTS report (
                 id       INTEGER PRIMARY KEY,
                 day      INTEGER NOT NULL,
                 hour     INTEGER NOT NULL,
                 batch    INTEGER NOT NULL,
                 app      TEXT NOT NULL,
                 version  TEXT NOT NULL,
                 kind     TEXT NOT NULL,
                 grp      TEXT NOT NULL,
                 count    INTEGER NOT NULL,
                 body     TEXT NOT NULL
             );
             CREATE INDEX IF NOT EXISTS report_day ON report (day);
             CREATE INDEX IF NOT EXISTS report_grp ON report (grp);",
        )?;
        let version: i64 = db.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        match version {
            0 => db.execute_batch(&format!("PRAGMA user_version = {SCHEMA_VERSION}"))?,
            SCHEMA_VERSION => {}
            other => {
                return Err(rusqlite::Error::InvalidParameterName(format!(
                    "reports database version {other}, this build writes {SCHEMA_VERSION}"
                )));
            }
        }
        Ok(Self {
            db: Mutex::new(db),
            daily: Mutex::default(),
            accepted: AtomicU64::new(0),
            refused: AtomicU64::new(0),
            capped: AtomicU64::new(0),
            full_logged_ms: AtomicU64::new(0),
        })
    }

    fn db(&self) -> std::sync::MutexGuard<'_, Connection> {
        self.db.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Stores what the caps let in, crash kinds first, under one lock, and
    /// spends the address's day only on the rows stored.
    fn admit(
        &self,
        batch: &mq_reports::Batch,
        address: IpAddr,
        now: u64,
    ) -> rusqlite::Result<Admitted> {
        let day = (now / DAY_MS) as i64;
        let mut db = self.db();
        let (mut today, mut playback): (i64, i64) = db.query_row(
            "SELECT COUNT(*), COALESCE(SUM(kind = 'playback'), 0) FROM report WHERE day = ?1",
            params![day],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        let live: i64 = db
            .query_row(
                "SELECT (page_count - freelist_count) * page_size
                 FROM pragma_page_count(), pragma_freelist_count(), pragma_page_size()",
                [],
                |r| r.get(0),
            )
            .unwrap_or(0);
        let mut daily = self.daily.lock().unwrap_or_else(|p| p.into_inner());
        if daily.len() > 50_000 {
            daily.retain(|_, (start, _)| now < *start + DAY_MS);
        }
        // The UTC day, as the relay-wide caps and `reportsFull`'s retry.
        let day_start = now - now % DAY_MS;
        let slot = daily.entry(address).or_insert((day_start, 0));
        if slot.0 < day_start {
            *slot = (day_start, 0);
        }
        let mut used = slot.1;
        let (mut full, mut reserved) = (false, false);
        let crash_first = batch
            .reports
            .iter()
            .filter(|r| r.kind.is_crash())
            .chain(batch.reports.iter().filter(|r| !r.kind.is_crash()));
        let mut keep = Vec::new();
        for report in crash_first {
            let play = report.kind == mq_reports::Kind::Playback;
            let room = today < RELAY_DAY && live < MAX_LIVE_BYTES;
            let (relay_ok, address_ok) = if report.kind.is_crash() {
                (room, used < PER_ADDRESS_DAY)
            } else {
                let kept = today < RELAY_DAY_OTHER
                    && live < MAX_LIVE_BYTES - CRASH_BYTES
                    && (!play || playback < PLAYBACK_DAY);
                let address_ok = used < PER_ADDRESS_OTHER;
                // Refused for a reserve kept for crash kinds, relay-wide or
                // the address's: a version 2 app holds its plays for a day.
                reserved |= room && !(kept && address_ok);
                (room && kept, address_ok)
            };
            full |= !room;
            if relay_ok && address_ok {
                keep.push(report);
                today += 1;
                used += 1;
                playback += i64::from(play);
            }
        }
        if !keep.is_empty() {
            let mut number = [0u8; 4];
            getrandom::fill(&mut number).map_err(|e| {
                rusqlite::Error::InvalidParameterName(format!("no random number: {e}"))
            })?;
            let number = u32::from_le_bytes(number);
            let app = serde_json::to_value(batch.device.app).unwrap_or_default();
            let tx = db.transaction()?;
            for report in &keep {
                let kind = serde_json::to_value(report.kind).unwrap_or_default();
                let body = json!({ "device": &batch.device, "report": report });
                tx.execute(
                    "INSERT INTO report (day, hour, batch, app, version, kind, grp, count, body)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
                    params![
                        day,
                        ((now % DAY_MS) / (60 * 60 * 1000)) as i64,
                        number,
                        app.as_str().unwrap_or(""),
                        batch.device.version,
                        kind.as_str().unwrap_or(""),
                        report.group,
                        report.count,
                        body.to_string(),
                    ],
                )?;
            }
            tx.commit()?;
            slot.1 = used;
        }
        Ok(Admitted {
            stored: keep.len(),
            dropped: batch.reports.len() - keep.len(),
            full,
            reserved,
        })
    }

    /// Hourly: rows past `KEEP_DAYS` go, their pages are overwritten
    /// (`secure_delete`) and given back, and the write-ahead log is emptied.
    /// Logs the counts since the last run, never an address.
    pub(crate) fn housekeeping(&self, now: u64) {
        let cutoff = (now / DAY_MS) as i64 - KEEP_DAYS;
        let db = self.db();
        match db.execute("DELETE FROM report WHERE day < ?1", params![cutoff]) {
            Ok(0) => {}
            Ok(gone) => {
                tracing::info!("{gone} reports past {KEEP_DAYS} days deleted");
                if let Err(e) = db.execute_batch("PRAGMA incremental_vacuum;") {
                    tracing::warn!("reports vacuum: {e}");
                }
            }
            Err(e) => tracing::error!("reports retention: {e}"),
        }
        if let Err(e) = db.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(())) {
            tracing::warn!("reports checkpoint: {e}");
        }
        let counts =
            [&self.accepted, &self.refused, &self.capped].map(|c| c.swap(0, Ordering::Relaxed));
        if counts.iter().any(|&c| c > 0) {
            tracing::info!(
                "reports: {} accepted, {} refused, {} over a cap",
                counts[0],
                counts[1],
                counts[2]
            );
        }
    }
}

fn retry_after(mut response: Response, seconds: u32) -> Response {
    response
        .headers_mut()
        .insert(header::RETRY_AFTER, HeaderValue::from(seconds));
    response
}

pub(crate) async fn receive(
    State(state): State<AppState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let Some(reports) = state.reports.clone() else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let address = match client(&state, peer, &headers) {
        Ok(address) => address,
        Err(refused) => return refused,
    };
    if limited(&state, address, REPORTS) {
        let busy = identity::coded(StatusCode::TOO_MANY_REQUESTS, "busy", "too many reports");
        return retry_after(busy, 60);
    }
    let batch = match mq_reports::parse_batch(&body) {
        Ok(batch) => batch,
        Err(refusal) => {
            reports.refused.fetch_add(1, Ordering::Relaxed);
            let why = match refusal {
                mq_reports::Refusal::BadVersion => "a report version this relay does not take",
                mq_reports::Refusal::BadReport(why) => why,
            };
            return identity::coded(StatusCode::BAD_REQUEST, refusal.code(), why);
        }
    };
    let now = state.now_ms();
    let Admitted {
        stored,
        dropped,
        full,
        reserved,
    } = match reports.admit(&batch, address, now) {
        Ok(admitted) => admitted,
        Err(e) => {
            tracing::error!("reports store: {e}");
            return identity::coded(
                StatusCode::SERVICE_UNAVAILABLE,
                "reportsDown",
                "reports cannot be stored now",
            );
        }
    };
    if dropped > 0 {
        reports.capped.fetch_add(dropped as u64, Ordering::Relaxed);
    }
    reports.accepted.fetch_add(stored as u64, Ordering::Relaxed);
    // A version 1 app holds its whole queue on `reportsFull`, crashes too:
    // it hears it only when the store itself is full. A version 2 app holds
    // only its plays, so a batch of plays alone that met the plays' cap or
    // a crash reserve waits for the next day (plans/telemetry-v2-2026-12-13.md 2.4).
    let plays_only = batch
        .reports
        .iter()
        .all(|r| r.kind == mq_reports::Kind::Playback);
    let held = reserved && batch.v >= 2 && plays_only;
    if stored == 0 && (full || held) {
        let last = reports.full_logged_ms.load(Ordering::Relaxed);
        if now >= last + 60 * 60 * 1000 {
            reports.full_logged_ms.store(now, Ordering::Relaxed);
            tracing::warn!("reports: a relay-wide cap is reached; new reports wait a day");
        }
        let answer = identity::coded(
            StatusCode::SERVICE_UNAVAILABLE,
            "reportsFull",
            "the report store is full",
        );
        return retry_after(answer, until_tomorrow(now));
    }
    axum::Json(json!({ "accepted": stored, "dropped": dropped })).into_response()
}
