//! Search: one row per kind ("Movies", "Series") over the addon catalogs that
//! support `search`, in addon order: catalogs of one title are one group, so
//! two "Movies" groups never show (no addon's name tells them apart, the
//! owner, 2026-10-22). A title shown in an earlier row or group is not
//! repeated, so the same film from two metadata addons appears once.
//!
//! The query is debounced here, so every UI types into the same behaviour.
//!
//! A kids profile's search asks no addon: it matches the query over its
//! list's names, in one row (plans/m11-kids.md 4.6).
//!
//! Above the addon rows, "Top results" holds the titles Trakt names for the
//! query, read through the installed meta addons (plans/search-quality.md):
//! it finds what an addon's own search misses (Cinemeta leaves out shorts
//! such as Sintel).

use crate::Core;
use crate::live::{FRAME, snapshots};
use crate::views::home::{
    HomeRow, KIDS_ROW_ID, OTHER_KIND, RowState, Tile, kids_start, kids_tile, kind_label, start_row,
    tile_from_preview,
};
use eyeball::SharedObservable;
use futures_util::Stream;
use mq_addons::InstalledAddon;
use mq_library::Table;
use mq_protocol::{ResourcePath, ResourceResponse, decode_catalog};
use mq_rt::{JoinHandle, JoinSet};
use mq_tracking::trakt::search::Found;
use serde::Serialize;
use std::collections::{HashMap, HashSet};
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use stremio_core::types::addon::ExtraValue;
use tokio::sync::broadcast::Receiver;

const DEBOUNCE: Duration = Duration::from_millis(250);
const SOFT_DEADLINE: Duration = Duration::from_millis(2500);
const HARD_DEADLINE: Duration = Duration::from_secs(12);
const RECENT: usize = 10;
/// Trakt is asked once the text has rested this long (`DEBOUNCE` included).
const TRAKT_SETTLE: Duration = Duration::from_millis(400);
/// The shortest folded query Trakt is asked for.
const TRAKT_MIN_CHARS: usize = 2;
/// The most titles "Top results" leads with.
const TOP_TILES: usize = 5;
pub const TOP_ROW_ID: &str = "top";

#[derive(Debug, Clone, PartialEq, Serialize)]
#[cfg_attr(
    feature = "ts",
    derive(ts_rs::TS),
    ts(export, export_to = "../../../apps/web/src/core/generated/")
)]
#[serde(rename_all = "camelCase")]
pub struct SearchSnapshot {
    pub query: String,
    /// Rows with results, loading or failed; catalogs with no match are left out.
    pub rows: Vec<HomeRow>,
    /// Recent searches, newest first, for the empty state.
    pub recent: Vec<String>,
    /// The installed search catalogs a query goes to ("Top results" not
    /// counted). With none, empty `rows` mean no installed addon can
    /// search, not that nothing matched (web journey review P3-10). Always
    /// 0 for a kids profile, whose search reads its own list.
    pub searchable: u32,
    /// The empty state's shelf of titles to start from: the first Home
    /// catalog that answers, titled as Home titles it, or a kids profile's
    /// list. Null while it loads, offline, with a query typed and when
    /// there is nothing to show.
    pub start: Option<HomeRow>,
}

pub struct SearchView {
    core: Core,
    snapshot: SharedObservable<SearchSnapshot>,
    /// The last shelf read, shown at once when the field is cleared.
    shelf: Arc<Mutex<Option<HomeRow>>>,
    task: Arc<Mutex<Option<JoinHandle<()>>>>,
    watch: JoinHandle<()>,
}

#[derive(Clone)]
struct Slot {
    row_id: String,
    /// The group of a catalog of a known kind ("Movies"); `None` for any
    /// other type, whose results go by their own kind once it answers.
    title: Option<&'static str>,
    addon: InstalledAddon,
    path: ResourcePath,
}

impl SearchView {
    pub fn open(core: &Core) -> Self {
        let snapshot = SharedObservable::new(SearchSnapshot {
            query: String::new(),
            rows: Vec::new(),
            recent: recent(core),
            searchable: searchable(core),
            start: kids_start_for(core),
        });
        let task: Arc<Mutex<Option<JoinHandle<()>>>> = Arc::default();
        let shelf = Arc::default();
        *lock(&task) = Some(mq_rt::spawn(fill_start(
            core.clone(),
            snapshot.clone(),
            Arc::clone(&shelf),
        )));
        let changes = core.library().subscribe();
        let watch = mq_rt::spawn(watch_addons(
            core.clone(),
            snapshot.clone(),
            Arc::clone(&task),
            Arc::clone(&shelf),
            changes,
        ));
        Self {
            core: core.clone(),
            snapshot,
            shelf,
            task,
            watch,
        }
    }

    pub fn snapshot(&self) -> SearchSnapshot {
        self.snapshot.get()
    }

    pub fn subscribe(
        &self,
    ) -> (
        SearchSnapshot,
        Pin<Box<dyn Stream<Item = Vec<SearchSnapshot>> + Send>>,
    ) {
        (
            self.snapshot.get(),
            snapshots(self.snapshot.subscribe(), FRAME),
        )
    }

    /// New text from the search field. Work for the previous text stops.
    pub fn set_query(&self, query: &str) {
        let query = query.trim().to_owned();
        if let Some(old) = lock(&self.task).take() {
            old.abort();
        }
        if query.is_empty() {
            self.snapshot.set(SearchSnapshot {
                query,
                rows: Vec::new(),
                recent: recent(&self.core),
                searchable: searchable(&self.core),
                start: kids_start_for(&self.core).or_else(|| lock(&self.shelf).clone()),
            });
            *lock(&self.task) = Some(mq_rt::spawn(fill_start(
                self.core.clone(),
                self.snapshot.clone(),
                Arc::clone(&self.shelf),
            )));
            return;
        }
        let task = mq_rt::spawn(run(self.core.clone(), query, self.snapshot.clone()));
        *lock(&self.task) = Some(task);
    }

    /// "Clear" on the recent searches: the profile forgets them, and the
    /// empty state shows without the list.
    pub fn clear_recent(&self) -> Result<(), crate::CoreError> {
        self.core.library().clear_searches(self.core.profile())?;
        self.snapshot.update_if(|s| {
            let had = !s.recent.is_empty();
            s.recent.clear();
            had
        });
        Ok(())
    }

    /// The user opened a result: keep the query in recent searches. With
    /// `query`, that text, as the field holds it now: the snapshot's query
    /// waits out the typing debounce, so a result opened (or the page left)
    /// within it would keep the text before the last keystrokes.
    pub fn remember(&self, query: Option<&str>) -> Result<(), crate::CoreError> {
        let query = query.map_or_else(|| self.snapshot.get().query, |q| q.trim().to_owned());
        if !query.is_empty() {
            let now = mq_library::hlc::now_ms() as i64;
            self.core
                .library()
                .record_search(self.core.profile(), &query, now)?;
        }
        Ok(())
    }
}

impl Drop for SearchView {
    fn drop(&mut self) {
        self.watch.abort();
        if let Some(task) = lock(&self.task).take() {
            task.abort();
        }
    }
}

/// Runs the query on screen again when the installed addons change, so a
/// newly installed search catalog shows up without retyping, and when a
/// kids list changes.
async fn watch_addons(
    core: Core,
    snapshot: SharedObservable<SearchSnapshot>,
    task: Arc<Mutex<Option<JoinHandle<()>>>>,
    shelf: Arc<Mutex<Option<HomeRow>>>,
    mut changes: Receiver<Vec<Table>>,
) {
    while let Some(tables) = crate::views::next_change(&mut changes).await {
        let again = tables.iter().any(|t| match t {
            Table::Addons => true,
            Table::Access => core.policy().kids(),
            _ => false,
        });
        if !again {
            continue;
        }
        let shown = snapshot.get();
        let query = shown.query.clone();
        if query.is_empty() {
            let now = searchable(&core);
            if shown.searchable != now {
                snapshot.set(SearchSnapshot {
                    searchable: now,
                    ..shown
                });
            }
            let again = mq_rt::spawn(fill_start(
                core.clone(),
                snapshot.clone(),
                Arc::clone(&shelf),
            ));
            if let Some(old) = lock(&task).replace(again) {
                old.abort();
            }
            continue;
        }
        let again = mq_rt::spawn(run(core.clone(), query, snapshot.clone()));
        if let Some(old) = lock(&task).replace(again) {
            old.abort();
        }
    }
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

/// A kids profile's list as the shelf, at once; None for anyone else, whose
/// shelf is read by `fill_start`.
fn kids_start_for(core: &Core) -> Option<HomeRow> {
    core.policy().kids().then(|| kids_start(core)).flatten()
}

/// Reads the shelf and puts it on the empty state; a query typed meanwhile
/// aborts this task, and the check keeps a late answer off a results page.
async fn fill_start(
    core: Core,
    snapshot: SharedObservable<SearchSnapshot>,
    shelf: Arc<Mutex<Option<HomeRow>>>,
) {
    let row = start_row(&core).await;
    *lock(&shelf) = row.clone();
    snapshot.update_if(|s| {
        let fresh = s.query.is_empty() && s.start != row;
        if fresh {
            s.start = row.clone();
        }
        fresh
    });
}

/// Recent searches, none for a kids profile: an old query can name a title
/// since taken off its list.
fn recent(core: &Core) -> Vec<String> {
    if core.policy().kids() {
        return Vec::new();
    }
    core.library()
        .recent_searches(core.profile(), RECENT)
        .unwrap_or_default()
}

/// How many installed search catalogs a query would go to; 0 for a kids
/// profile.
fn searchable(core: &Core) -> u32 {
    if core.policy().kids() {
        return 0;
    }
    // Any text: whether a catalog takes `search` does not hang on it.
    search_slots(&core.installed_addons().unwrap_or_default(), "query").len() as u32
}

fn search_slots(addons: &[InstalledAddon], query: &str) -> Vec<Slot> {
    let extra = vec![ExtraValue {
        name: "search".into(),
        value: query.to_owned(),
    }];
    addons
        .iter()
        .flat_map(|addon| {
            addon
                .manifest
                .catalogs
                .iter()
                .filter(|c| c.extra.iter().any(|e| e.name == "search"))
                .filter(|c| c.is_extra_supported(&extra))
                .map(|c| Slot {
                    row_id: format!("{}:{}:{}", addon.id(), c.r#type, c.id),
                    title: kind_label(&c.r#type),
                    addon: addon.clone(),
                    path: ResourcePath {
                        resource: "catalog".into(),
                        r#type: c.r#type.clone(),
                        id: c.id.clone(),
                        extra: extra.clone(),
                    },
                })
        })
        .collect()
}

async fn run(core: Core, query: String, snapshot: SharedObservable<SearchSnapshot>) {
    mq_rt::sleep(DEBOUNCE).await;
    if core.policy().kids() {
        snapshot.set(SearchSnapshot {
            rows: kids_matches(&core, &query),
            query,
            recent: Vec::new(),
            searchable: 0,
            start: None,
        });
        return;
    }
    let slots = search_slots(&core.installed_addons().unwrap_or_default(), &query);
    let mut rows: Vec<(RowState, Vec<Tile>)> = vec![(RowState::Loading, Vec::new()); slots.len()];
    let key = fold(&query);
    let mut top_pending = key.chars().count() >= TRAKT_MIN_CHARS && core.trakt_search_ready();
    let mut top: Option<(RowState, Vec<Tile>)> =
        top_pending.then(|| (RowState::Loading, Vec::new()));
    let mut shown = Shown::default();
    let mut publish = |top: &Option<(RowState, Vec<Tile>)>, rows: &[(RowState, Vec<Tile>)]| {
        let rows = render(top.as_ref(), &slots, rows, &mut shown);
        snapshot.set(SearchSnapshot {
            query: query.clone(),
            rows,
            recent: Vec::new(),
            searchable: slots.len() as u32,
            start: None,
        })
    };
    publish(&top, &rows);
    let top_work = mq_rt::timeout(HARD_DEADLINE, top_results(&core, &query, &key));
    tokio::pin!(top_work);
    let mut calls = JoinSet::new();
    for (index, slot) in slots.iter().cloned().enumerate() {
        let client = core.addons().clone();
        calls.spawn(async move {
            let result = client.fetch(&slot.addon, &slot.path, HARD_DEADLINE).await;
            (index, result)
        });
    }
    let soft = mq_rt::sleep(SOFT_DEADLINE);
    tokio::pin!(soft);
    let mut soft_fired = false;
    loop {
        tokio::select! {
            Some(joined) = calls.join_next(), if !calls.is_empty() => {
                let Ok((index, result)) = joined else { continue };
                rows[index] = outcome(&core, result, &query);
                publish(&top, &rows);
            }
            found = &mut top_work, if top_pending => {
                top_pending = false;
                // A source that failed leaves the row out: search then
                // looks as it does without it.
                top = found.ok().flatten().map(|tiles| (RowState::Ready, tiles));
                publish(&top, &rows);
            }
            _ = &mut soft, if !soft_fired => {
                soft_fired = true;
                for row in rows.iter_mut().chain(top.as_mut()).filter(|r| r.0 == RowState::Loading) {
                    row.0 = RowState::Slow;
                }
                publish(&top, &rows);
            }
            else => break,
        }
    }
}

/// "Top results": the titles Trakt names for the query, led as `lead`
/// picks, each read through the installed meta addons (an id none of them
/// knows is left out). None when Trakt gave nothing. Trakt is asked only
/// once the text has rested `TRAKT_SETTLE`, unless memory holds a fresh
/// answer.
async fn top_results(core: &Core, query: &str, key: &str) -> Option<Vec<Tile>> {
    let hits = match core.trakt_titles_held(key) {
        Some(hits) => hits,
        None => {
            mq_rt::sleep(TRAKT_SETTLE.saturating_sub(DEBOUNCE)).await;
            core.trakt_titles(query, key).await?
        }
    };
    let metas = futures_util::future::join_all(
        lead(&hits, key)
            .into_iter()
            .map(|hit| async move { core.fetch_meta(hit.kind, &hit.imdb_id).await }),
    )
    .await;
    let metas: Vec<_> = metas.into_iter().filter_map(Result::ok).collect();
    let covers = core.covers(metas.iter().map(|(m, _)| m.preview.id.as_str()));
    Some(
        metas
            .into_iter()
            .map(|(meta, _)| tile_from_preview(meta.preview, &covers))
            .collect(),
    )
}

/// What "Top results" leads with: the titles named exactly the query, then
/// those whose name starts with it, in Trakt's order, at most `TOP_TILES`;
/// with none of them, Trakt's first hit (a title typed in another language
/// or misspelt).
fn lead(hits: &[Found], key: &str) -> Vec<Found> {
    let named = |exact: bool| {
        hits.iter().filter(move |hit| {
            let name = fold(&hit.title);
            if exact {
                name == key
            } else {
                name != key && name.starts_with(key)
            }
        })
    };
    let led: Vec<Found> = named(true)
        .chain(named(false))
        .take(TOP_TILES)
        .cloned()
        .collect();
    if led.is_empty() {
        hits.iter().take(1).cloned().collect()
    } else {
        led
    }
}

fn outcome(
    core: &Core,
    result: Result<mq_addons::Fetched, mq_addons::AddonError>,
    query: &str,
) -> (RowState, Vec<Tile>) {
    let parsed = result
        .map_err(|e| crate::core::list_failure(&e))
        .and_then(|f| {
            core.learn_imdb_ids(&f.body);
            decode_catalog(&f.body).map_err(crate::core::unreadable_list)
        });
    match parsed {
        Ok(ResourceResponse::Metas { metas }) => {
            let covers = core.covers(metas.iter().map(|m| m.id.as_str()));
            let mut tiles: Vec<Tile> = metas
                .into_iter()
                .map(|m| tile_from_preview(m, &covers))
                .collect();
            // Addon order is kept, except that a title named exactly what was
            // typed goes first (Cinemeta ranks Pixar's "Up" sixth for "up").
            let wanted = fold(query);
            tiles.sort_by_key(|t| fold(&t.name) != wanted);
            (RowState::Ready, tiles)
        }
        Ok(_) => (
            RowState::Failed {
                reason: crate::core::UNREADABLE_LIST.into(),
            },
            Vec::new(),
        ),
        Err(reason) => (RowState::Failed { reason }, Vec::new()),
    }
}

/// "Top results" first, then one row per title in slot order (`merged`); a
/// filled row shows what `Shown` gave it, and a filled row left with nothing
/// is dropped.
fn render(
    top: Option<&(RowState, Vec<Tile>)>,
    slots: &[Slot],
    rows: &[(RowState, Vec<Tile>)],
    shown: &mut Shown,
) -> Vec<HomeRow> {
    let mut row =
        |row_id: &str, title: &str, source: &str, state: &RowState, tiles: &[Tile], dedupe| {
            let tiles = match state {
                RowState::Ready => shown.fill(row_id, tiles, dedupe),
                _ => tiles.to_vec(),
            };
            (*state != RowState::Ready || !tiles.is_empty()).then(|| HomeRow {
                row_id: row_id.into(),
                title: title.into(),
                source: source.into(),
                state: state.clone(),
                tiles,
                ranked: false,
                list: None,
            })
        };
    let top =
        top.and_then(|(state, tiles)| row(TOP_ROW_ID, "Top results", "Trakt", state, tiles, false));
    let addons: Vec<HomeRow> = groups(slots, rows)
        .iter()
        .filter_map(|g| {
            let (state, tiles) = merged(g.members.iter());
            row(&g.row_id, g.title, &g.source, &state, &tiles, true)
        })
        .collect();
    top.into_iter().chain(addons).collect()
}

/// One search group: its title, its row id and addon (its first catalog's,
/// or `kind:<label>` for a group only a catalog of no known kind gave) and
/// its members' answers in slot order.
struct Group {
    title: &'static str,
    row_id: String,
    source: String,
    members: Vec<(RowState, Vec<Tile>)>,
}

/// The groups, one per title: first those of the catalogs of a known kind,
/// in slot order, so their place and id never move. A catalog of any other
/// type (Trakt Tv's "trakt") gives no group of its own: once it answers,
/// each result joins the group of its own kind ("Movies"), or "Other", and
/// while it is asked or when it failed it holds no group back. With no
/// catalog of a known kind, its asking and failing show in the "Other"
/// group instead, so a search never reads as finding nothing while it is
/// still asked or when it failed.
fn groups(slots: &[Slot], rows: &[(RowState, Vec<Tile>)]) -> Vec<Group> {
    let mut groups: Vec<Group> = Vec::new();
    let at =
        |groups: &mut Vec<Group>, title: &'static str, row_id: String, slot: &Slot| match groups
            .iter()
            .position(|g| g.title == title)
        {
            Some(i) => i,
            None => {
                groups.push(Group {
                    title,
                    row_id,
                    source: slot.addon.manifest.name.clone(),
                    members: Vec::new(),
                });
                groups.len() - 1
            }
        };
    for slot in slots {
        if let Some(title) = slot.title {
            at(&mut groups, title, slot.row_id.clone(), slot);
        }
    }
    let known = !groups.is_empty();
    for (slot, (state, tiles)) in slots.iter().zip(rows) {
        if let Some(title) = slot.title {
            let i = at(&mut groups, title, slot.row_id.clone(), slot);
            groups[i].members.push((state.clone(), tiles.clone()));
            continue;
        }
        if *state != RowState::Ready {
            if !known {
                let i = at(
                    &mut groups,
                    OTHER_KIND.1,
                    format!("kind:{}", OTHER_KIND.1.to_lowercase()),
                    slot,
                );
                groups[i].members.push((state.clone(), Vec::new()));
            }
            continue;
        }
        let mut by_kind: Vec<(&'static str, Vec<Tile>)> = Vec::new();
        for tile in tiles {
            let title = kind_label(&tile.kind).unwrap_or(OTHER_KIND.1);
            match by_kind.iter_mut().find(|(t, _)| *t == title) {
                Some((_, own)) => own.push(tile.clone()),
                None => by_kind.push((title, vec![tile.clone()])),
            }
        }
        for (title, own) in by_kind {
            let i = at(
                &mut groups,
                title,
                format!("kind:{}", title.to_lowercase()),
                slot,
            );
            groups[i].members.push((RowState::Ready, own));
        }
    }
    groups
}

/// One group from its catalogs' answers, in addon order: the results of
/// those that answered before the first still loading, so a later catalog
/// only adds at the end. A catalog past the soft deadline (`Slow`) holds
/// none after it back: its answer, if it comes, adds at the end too. Ready
/// once there are results, slow while a slow catalog may still bring some,
/// failed only when every catalog failed.
fn merged<'a>(members: impl Iterator<Item = &'a (RowState, Vec<Tile>)>) -> (RowState, Vec<Tile>) {
    let mut tiles = Vec::new();
    let (mut ready, mut slow, mut failed) = (false, false, None);
    for (state, own) in members {
        match state {
            RowState::Loading if tiles.is_empty() => return (state.clone(), tiles),
            RowState::Loading => break,
            RowState::Slow => slow = true,
            RowState::Ready => {
                ready = true;
                tiles.extend(own.iter().cloned());
            }
            _ => {
                failed.get_or_insert_with(|| state.clone());
            }
        }
    }
    let state = match failed {
        _ if !tiles.is_empty() => RowState::Ready,
        _ if slow => RowState::Slow,
        Some(state) if !ready => state,
        _ => RowState::Ready,
    };
    (state, tiles)
}

/// What each row showed once it filled, so the layout holds while the
/// rest arrives (web journey review r2 P2-4): a title never leaves a row
/// on screen, a group only grows at its end as its later catalogs answer,
/// and a row that fills later leaves out the titles already shown. "Top
/// results" keeps all of its own, so a title another row showed first stays
/// there too.
#[derive(Default)]
struct Shown {
    /// The titles on screen.
    titles: HashSet<String>,
    /// Each filled row's tiles as first shown, by row id.
    rows: HashMap<String, Vec<Tile>>,
}

impl Shown {
    /// The row's tiles: those it showed before, then the new ones in
    /// `tiles`, each id once and, with `dedupe`, none another row showed.
    fn fill(&mut self, row_id: &str, tiles: &[Tile], dedupe: bool) -> Vec<Tile> {
        let shown = self.rows.entry(row_id.to_owned()).or_default();
        let mut own: HashSet<String> = shown.iter().map(|t| t.id.clone()).collect();
        for tile in tiles {
            if own.insert(tile.id.clone()) && !(dedupe && self.titles.contains(&tile.id)) {
                self.titles.insert(tile.id.clone());
                shown.push(tile.clone());
            }
        }
        shown.clone()
    }
}

/// The counted titles whose name or other names hold the folded query, a
/// title named exactly that first; no row when none does.
fn kids_matches(core: &Core, query: &str) -> Vec<HomeRow> {
    let wanted = fold(query);
    let counted = core
        .library()
        .allowed_list(core.profile())
        .map(|l| l.counted)
        .unwrap_or_default();
    let covers = core.covers(counted.iter().map(|r| r.item_id.as_str()));
    let mut found: Vec<(bool, Tile)> = counted
        .iter()
        .filter_map(|row| {
            let names: Vec<String> = std::iter::once(&row.name)
                .chain(&row.names)
                .map(|n| fold(n))
                .collect();
            names
                .iter()
                .any(|n| n.contains(&wanted))
                .then(|| (!names.contains(&wanted), kids_tile(row, &covers)))
        })
        .collect();
    found.sort_by_key(|(inexact, _)| *inexact);
    if found.is_empty() {
        return Vec::new();
    }
    vec![HomeRow {
        row_id: KIDS_ROW_ID.into(),
        title: "Your shows and movies".into(),
        source: "Your list".into(),
        state: RowState::Ready,
        tiles: found.into_iter().map(|(_, t)| t).collect(),
        ranked: false,
        list: None,
    }]
}

/// Lowercase letters and digits only, words joined by single spaces.
pub(crate) fn fold(text: &str) -> String {
    text.to_lowercase()
        // A capital dotted I lowercases to "i" and a combining dot, which
        // would split the word.
        .replace('\u{307}', "")
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hit(title: &str) -> Found {
        Found {
            kind: "movie",
            imdb_id: format!("tt-{title}"),
            title: title.into(),
        }
    }

    fn titles(found: Vec<Found>) -> Vec<String> {
        found.into_iter().map(|f| f.title).collect()
    }

    /// Exact names first, then names that start with the query, in Trakt's
    /// order, at most five; with neither, Trakt's first hit alone.
    fn answer(ids: &[&str]) -> (RowState, Vec<Tile>) {
        let tiles = ids
            .iter()
            .map(|id| {
                tile_from_preview(
                    serde_json::from_value(
                        serde_json::json!({"id": id, "type": "movie", "name": id}),
                    )
                    .unwrap(),
                    &crate::covers::Covers::default(),
                )
            })
            .collect();
        (RowState::Ready, tiles)
    }

    fn failed() -> (RowState, Vec<Tile>) {
        (
            RowState::Failed {
                reason: "timed out".into(),
            },
            Vec::new(),
        )
    }

    fn waiting(state: RowState) -> (RowState, Vec<Tile>) {
        (state, Vec::new())
    }

    fn group(members: &[(RowState, Vec<Tile>)]) -> (RowState, Vec<String>) {
        let (state, tiles) = merged(members.iter());
        (state, tiles.into_iter().map(|t| t.id).collect())
    }

    /// A group fails only when every catalog failed, waits on a catalog
    /// still loading before it, and past the soft deadline a slow catalog
    /// no longer holds the ones after it back.
    #[test]
    fn a_group_fails_only_whole_and_a_slow_catalog_holds_nothing_back() {
        let none: Vec<String> = Vec::new();
        assert_eq!(group(&[failed(), failed()]), (failed().0, none.clone()));
        assert_eq!(
            group(&[failed(), answer(&["tt1"])]),
            (RowState::Ready, vec!["tt1".into()])
        );
        assert_eq!(
            group(&[answer(&["tt1"]), waiting(RowState::Loading)]),
            (RowState::Ready, vec!["tt1".into()])
        );
        assert_eq!(
            group(&[failed(), waiting(RowState::Loading)]),
            (RowState::Loading, none.clone())
        );
        assert_eq!(
            group(&[waiting(RowState::Loading), answer(&["tt2"])]),
            (RowState::Loading, none.clone())
        );
        // Past the soft deadline: the later answers show, in their order.
        assert_eq!(
            group(&[waiting(RowState::Slow), answer(&["tt2"]), answer(&["tt3"])]),
            (RowState::Ready, vec!["tt2".into(), "tt3".into()])
        );
        // A slow catalog may still answer: the group waits slow, not failed.
        assert_eq!(
            group(&[waiting(RowState::Slow), failed()]),
            (RowState::Slow, none.clone())
        );
        assert_eq!(
            group(&[answer(&[]), waiting(RowState::Slow)]),
            (RowState::Slow, none)
        );
    }

    #[test]
    fn the_lead_is_exact_names_then_prefixes_else_the_first_hit() {
        let hits = [
            "Sintel Rising",
            "Interstellar",
            "Sintel",
            "Sintel: 2",
            "The Sintel",
        ]
        .map(hit);
        assert_eq!(
            titles(lead(&hits, "sintel")),
            ["Sintel", "Sintel Rising", "Sintel: 2"]
        );
        assert_eq!(titles(lead(&hits, "money heist")), ["Sintel Rising"]);
        assert!(lead(&[], "sintel").is_empty());
        let many: Vec<Found> = (0..8).map(|i| hit(&format!("Dune {i}"))).collect();
        assert_eq!(lead(&many, "dune").len(), TOP_TILES);
    }
}
