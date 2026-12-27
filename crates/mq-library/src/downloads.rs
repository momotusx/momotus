//! Offline downloads (plans/offline-downloads.md 4.1): one row per video
//! kept on this device. Device-local: no sync collection, no outbox, and no
//! change notification (the runtime's downloads manager publishes its own
//! state; a checkpoint write every 8 MiB would wake every view).

use crate::store::{Library, LibraryError};
use rusqlite::{OptionalExtension, Row, params};

/// One download as stored. The JSON columns (`facts`, `request`, `version`,
/// `subtitles`, `smart`) belong to the runtime.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DownloadRecord {
    pub id: String,
    pub added_by: String,
    pub kind: String,
    pub item_id: String,
    pub video_id: String,
    pub season: Option<i64>,
    pub episode: Option<i64>,
    pub facts: String,
    pub request: String,
    pub version: Option<String>,
    pub state: String,
    pub reason: Option<String>,
    pub mobile_data: bool,
    pub hand_picked: bool,
    pub bytes_done: i64,
    pub bytes_total: Option<i64>,
    pub moves: i64,
    pub subtitles: String,
    pub subtitles_state: String,
    pub position: i64,
    pub created_ms: i64,
    pub done_ms: Option<i64>,
    /// A smart download's step on the episode it finished: kept here so a
    /// relaunch goes on with it.
    pub smart: Option<String>,
}

const COLUMNS: &str = "id, added_by, kind, item_id, video_id, season, episode, facts, request, \
     version, state, reason, mobile_data, hand_picked, bytes_done, bytes_total, moves, \
     subtitles, subtitles_state, position, created_ms, done_ms, smart";

fn record(r: &Row<'_>) -> rusqlite::Result<DownloadRecord> {
    Ok(DownloadRecord {
        id: r.get(0)?,
        added_by: r.get(1)?,
        kind: r.get(2)?,
        item_id: r.get(3)?,
        video_id: r.get(4)?,
        season: r.get(5)?,
        episode: r.get(6)?,
        facts: r.get(7)?,
        request: r.get(8)?,
        version: r.get(9)?,
        state: r.get(10)?,
        reason: r.get(11)?,
        mobile_data: r.get(12)?,
        hand_picked: r.get(13)?,
        bytes_done: r.get(14)?,
        bytes_total: r.get(15)?,
        moves: r.get(16)?,
        subtitles: r.get(17)?,
        subtitles_state: r.get(18)?,
        position: r.get(19)?,
        created_ms: r.get(20)?,
        done_ms: r.get(21)?,
        smart: r.get(22)?,
    })
}

impl Library {
    /// Every download, in queue order.
    pub fn downloads(&self) -> Result<Vec<DownloadRecord>, LibraryError> {
        self.read(|c| {
            let mut stmt = c.prepare_cached(&format!(
                "SELECT {COLUMNS} FROM downloads ORDER BY position"
            ))?;
            stmt.query_map([], record)?.collect()
        })
    }

    /// The download of `video_id` of `item_id`, if any.
    pub fn download_of(
        &self,
        item_id: &str,
        video_id: &str,
    ) -> Result<Option<DownloadRecord>, LibraryError> {
        self.read(|c| {
            c.query_row(
                &format!("SELECT {COLUMNS} FROM downloads WHERE item_id = ?1 AND video_id = ?2"),
                params![item_id, video_id],
                record,
            )
            .optional()
        })
    }

    /// Adds `row` at the end of the queue (its `position` is set here), or,
    /// when its video already has a download, changes nothing and gives
    /// that one: one row per video.
    pub fn add_download(&self, row: &DownloadRecord) -> Result<DownloadRecord, LibraryError> {
        self.write(|c| {
            let existing = c
                .query_row(
                    &format!(
                        "SELECT {COLUMNS} FROM downloads WHERE item_id = ?1 AND video_id = ?2"
                    ),
                    params![row.item_id, row.video_id],
                    record,
                )
                .optional()?;
            if let Some(existing) = existing {
                return Ok(existing);
            }
            let position: i64 = c.query_row(
                "SELECT COALESCE(MAX(position), 0) + 1 FROM downloads",
                [],
                |r| r.get(0),
            )?;
            let row = DownloadRecord {
                position,
                ..row.clone()
            };
            put(c, &row)?;
            Ok(row)
        })
    }

    /// Changes the stored row `id` in one write: `change` gets the row as it
    /// is now and says whether it changed it. Every writer goes through
    /// this, touching only its own fields on the fresh row, so a pause, a
    /// checkpoint and a state change never undo one another. The row as
    /// written, or `None` when it is gone or `change` left it.
    pub fn update_download(
        &self,
        id: &str,
        change: impl FnOnce(&mut DownloadRecord) -> bool,
    ) -> Result<Option<DownloadRecord>, LibraryError> {
        self.write(|c| {
            let row = c
                .query_row(
                    &format!("SELECT {COLUMNS} FROM downloads WHERE id = ?1"),
                    params![id],
                    record,
                )
                .optional()?;
            let Some(mut row) = row else {
                return Ok(None);
            };
            if !change(&mut row) {
                return Ok(None);
            }
            put(c, &row)?;
            Ok(Some(row))
        })
    }

    /// Replaces the download `id` in one write, so a crash never loses it:
    /// `replace` turns a copy of it into the row that takes its place (a new
    /// id, the same position), and `repoint` changes any other row that
    /// named the old one. The old row and the new one, or `None` when `id`
    /// is gone.
    pub fn replace_download(
        &self,
        id: &str,
        replace: impl FnOnce(&mut DownloadRecord),
        repoint: impl Fn(&mut DownloadRecord) -> bool,
    ) -> Result<Option<(DownloadRecord, DownloadRecord)>, LibraryError> {
        self.write(|c| {
            let old = c
                .query_row(
                    &format!("SELECT {COLUMNS} FROM downloads WHERE id = ?1"),
                    params![id],
                    record,
                )
                .optional()?;
            let Some(old) = old else {
                return Ok(None);
            };
            let mut new = old.clone();
            replace(&mut new);
            c.execute("DELETE FROM downloads WHERE id = ?1", params![id])?;
            put(c, &new)?;
            let others = c
                .prepare_cached(&format!("SELECT {COLUMNS} FROM downloads"))?
                .query_map([], record)?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            for mut other in others {
                if repoint(&mut other) {
                    put(c, &other)?;
                }
            }
            Ok(Some((old, new)))
        })
    }

    /// Removes the download `id`; true when there was one.
    pub fn delete_download(&self, id: &str) -> Result<bool, LibraryError> {
        self.write(|c| Ok(c.execute("DELETE FROM downloads WHERE id = ?1", params![id])? > 0))
    }
}

fn put(c: &rusqlite::Connection, r: &DownloadRecord) -> rusqlite::Result<()> {
    c.execute(
        &format!(
            "INSERT OR REPLACE INTO downloads ({COLUMNS}) VALUES \
             (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20, ?21, ?22, \
             ?23)"
        ),
        params![
            r.id,
            r.added_by,
            r.kind,
            r.item_id,
            r.video_id,
            r.season,
            r.episode,
            r.facts,
            r.request,
            r.version,
            r.state,
            r.reason,
            r.mobile_data,
            r.hand_picked,
            r.bytes_done,
            r.bytes_total,
            r.moves,
            r.subtitles,
            r.subtitles_state,
            r.position,
            r.created_ms,
            r.done_ms,
            r.smart,
        ],
    )?;
    Ok(())
}
