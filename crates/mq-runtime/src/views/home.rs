//! Home: Continue Watching first, then one row per addon catalog in the
//! user's addon order. Row positions are fixed at open so focus never jumps
//! while catalogs arrive; empty and failed rows stay as explained states.
//!
//! A kids profile's Home asks no catalog and has no hero: Continue Watching
//! of allowed titles, then its list's 20 newest (plans/m11-kids.md 5).

use crate::core::{KeptMeta, MetaMiss, TitleKey};
use crate::covers::{Covers, RPDB};
use crate::debrid::AccountChanges;
use crate::live::{FRAME, ListDiff, coalesce};
use crate::ratings::Ratings;
use crate::views::playback::{NextEpisode, next_after};
use crate::views::settings::HomeRows;
use crate::views::title::{PlayTarget, play_target};
use crate::{Core, CoreError};
use eyeball::SharedObservable;
use eyeball_im::ObservableVector;
use futures_util::stream::FuturesUnordered;
use futures_util::{FutureExt, Stream, StreamExt};
use mq_addons::InstalledAddon;
use mq_library::{AllowedRow, ContinueItem, Policy, Table};
use mq_protocol::{MetaItem, ResourcePath, ResourceResponse, decode_catalog_head};
use mq_rt::JoinSet;
use serde::Serialize;
use std::collections::hash_map::Entry;
use std::collections::{HashMap, HashSet};
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::time::Duration;

pub const CONTINUE_ROW_ID: &str = "continue-watching";
/// A kids profile's own titles, on Home and in Search.
pub const KIDS_ROW_ID: &str = "kids-titles";
const ROW_TILES: usize = 20;
/// Home's hero carousel: at most this many pages, and at most `HERO_PER_ROW`
/// from one row, so one catalog that answers first never fills it.
const HERO_MAX: usize = 8;
const HERO_PER_ROW: usize = 2;
/// A Top 10 row's tiles.
const RANKED_TILES: usize = 10;
/// Catalogs that are a popularity ranking, by addon manifest id and catalog
/// id: only these read "Top 10" and "#3 in" (the lead, 2026-10-24). Cinemeta's
/// Popular is sorted by popularity; another catalog joins only once its
/// order is checked.
const RANKED: &[(&str, &str)] = &[("com.linvo.cinemeta", "top")];
const SOFT_DEADLINE: Duration = Duration::from_millis(2500);
const HARD_DEADLINE: Duration = Duration::from_secs(12);

#[derive(Debug, Clone, PartialEq, Serialize)]
#[cfg_attr(
    feature = "ts",
    derive(ts_rs::TS),
    ts(export, export_to = "../../../apps/web/src/core/generated/")
)]
#[serde(rename_all = "camelCase")]
pub struct Tile {
    pub id: String,
    pub kind: String,
    pub name: String,
    /// For a poster of an IMDb title, RPDB's cover with the ratings band
    /// drawn in (`Tile::rated_cover`); otherwise the addon's poster.
    pub poster: Option<String>,
    /// The addon's own poster, for when `poster` is RPDB's and that image
    /// does not load (an id RPDB does not know answers 404). `None` when
    /// `poster` is the addon's own already.
    pub poster_fallback: Option<String>,
    pub background: Option<String>,
    pub logo: Option<String>,
    pub poster_shape: String,
    pub release_info: Option<String>,
    /// 0.0 to 1.0 for items in progress.
    pub progress: Option<f32>,
    /// Video to resume for Continue Watching tiles.
    pub video_id: Option<String>,
    /// The IMDb rating the addon gave, as written ("8.4").
    pub rating: Option<String>,
    /// The IMDb score to show, from the addon's own rating (`rating`).
    pub ratings: Ratings,
    /// The tile's place, 1 to 10, in a Top 10 row (`HomeRow::ranked`); none
    /// anywhere else.
    pub rank: Option<u8>,
    /// The tile's first genre, under a Top 10 tile; none anywhere else.
    pub genre: Option<String>,
    /// What the hero shows beyond the tile; kept off the wire for rows.
    #[serde(skip)]
    #[cfg_attr(feature = "ts", ts(skip))]
    pub(crate) blurb: Option<Blurb>,
    /// The shape the addon gave, kept while `rated_cover` shows RPDB's 2:3
    /// cover in its place, so a tile the key no longer covers gets it back.
    #[serde(skip)]
    #[cfg_attr(feature = "ts", ts(skip))]
    pub(crate) own_shape: Option<String>,
}

impl Tile {
    /// The cover every tile shows whose title has an IMDb id (its own, or
    /// the one its addon gave), whatever shape its addon gave (the owner,
    /// 2026-10-22), when an enabled addon gave an RPDB key (`covers`):
    /// RPDB's 2:3 poster with the IMDb, Metacritic and Rotten Tomatoes band
    /// drawn in, so its shape becomes "poster"; the addon's own poster is kept in
    /// `poster_fallback` for when it does not load. `?fallback=true` makes
    /// RPDB answer its plain poster for a title it has no ratings for; an
    /// id it does not know still answers 404. Any other tile, or any tile
    /// without a key, keeps the addon's poster and shape. A poster that is
    /// RPDB's already (an app sent a cover back, as `playback`'s `poster`)
    /// is no fallback. Background and still are never touched (Continue
    /// Watching's 16:9 art). Every tile builder ends here.
    pub(crate) fn rated_cover(mut self, covers: &Covers) -> Self {
        if let Some(cover) = covers.url(&self.id) {
            if self.own_shape.is_none() {
                self.own_shape = Some(std::mem::replace(&mut self.poster_shape, "poster".into()));
            }
            self.poster_fallback = self.poster.take().filter(|p| !p.starts_with(RPDB));
            self.poster = Some(cover);
        }
        self
    }

    /// `rated_cover` for a tile built from a stored row (Continue Watching,
    /// Library, a kids list): an RPDB cover stored before (an older play
    /// record) goes when no key draws one now, so the band never outlives
    /// the key. A catalog tile keeps an RPDB poster its addon serves itself.
    pub(crate) fn rated_stored_cover(mut self, covers: &Covers) -> Self {
        self.poster = self.poster.filter(|p| !p.starts_with(RPDB));
        self.rated_cover(covers)
    }

    /// The tile's cover drawn again after the RPDB key changed (`old` and
    /// `new` hold the keys): a cover `old` drew goes back to the addon's
    /// poster and shape, then `new` draws its band, if it has a key. Nothing
    /// else on the tile changes. ponytail: a catalog load in flight when the
    /// key changes lands with the key it read at its start; the next key
    /// change or reload fixes it.
    pub(crate) fn recovered(mut self, old: &Covers, new: &Covers) -> Self {
        if self.poster.is_some() && old.url(&self.id) == self.poster {
            self.poster = self.poster_fallback.take();
            if let Some(shape) = self.own_shape.take() {
                self.poster_shape = shape;
            }
        }
        self.rated_cover(new)
    }
}

/// A catalog item's synopsis, genres and runtime, for when it becomes the hero.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Blurb {
    pub description: Option<String>,
    pub genres: Vec<String>,
    pub runtime: Option<String>,
    /// The first trailer the addon names, a checked YouTube id.
    pub trailer: Option<String>,
}

/// A YouTube video id as YouTube writes it (11 letters, digits, `-` or
/// `_`), or none: it goes into a player's page and URLs, so an addon's
/// free text never does.
pub(crate) fn youtube_id(raw: &str) -> Option<&str> {
    (raw.len() == 11
        && raw
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_'))
    .then_some(raw)
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[cfg_attr(
    feature = "ts",
    derive(ts_rs::TS),
    ts(export, export_to = "../../../apps/web/src/core/generated/")
)]
#[serde(tag = "state", rename_all = "camelCase")]
pub enum RowState {
    Loading,
    Slow,
    Ready,
    Empty,
    Failed { reason: String },
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[cfg_attr(
    feature = "ts",
    derive(ts_rs::TS),
    ts(export, export_to = "../../../apps/web/src/core/generated/")
)]
#[serde(rename_all = "camelCase")]
pub struct HomeRow {
    pub row_id: String,
    pub title: String,
    pub source: String,
    pub state: RowState,
    pub tiles: Vec<Tile>,
    /// A Top 10 row: the first ranked catalog of its kind, titled "Top 10
    /// Movies", its 10 tiles carrying `rank` and `genre`.
    pub ranked: bool,
    /// A Top 10 row's catalog as its own row would read ("Popular Movies"),
    /// for the hero's reason.
    #[serde(skip)]
    #[cfg_attr(feature = "ts", ts(skip))]
    pub(crate) list: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[cfg_attr(
    feature = "ts",
    derive(ts_rs::TS),
    ts(export, export_to = "../../../apps/web/src/core/generated/")
)]
#[serde(rename_all = "camelCase")]
pub struct HomeHeader {
    /// The hero carousel's pages, in order, at most `HERO_MAX`; empty while
    /// nothing is ready and on a kids profile. It only grows, except that a
    /// page whose row no longer holds its title leaves.
    pub heroes: Vec<Hero>,
    /// No network, and this many downloads play: "You're offline. Your
    /// downloads still play." with Go to Downloads (plans/offline-downloads.md
    /// 3.5). Null online or with nothing downloaded.
    pub offline: Option<HomeOffline>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[cfg_attr(
    feature = "ts",
    derive(ts_rs::TS),
    ts(export, export_to = "../../../apps/web/src/core/generated/")
)]
#[serde(rename_all = "camelCase")]
pub struct HomeOffline {
    pub downloads: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[cfg_attr(
    feature = "ts",
    derive(ts_rs::TS),
    ts(export, export_to = "../../../apps/web/src/core/generated/")
)]
#[serde(rename_all = "camelCase")]
pub struct Hero {
    pub tile: Tile,
    /// The row it was taken from.
    pub row_id: String,
    /// One line telling the user why this title is here, never with the
    /// addon's name: "#3 in Popular Movies" from a ranked catalog, else the
    /// row's title.
    pub reason: String,
    pub description: Option<String>,
    /// At most three, in the addon's order.
    pub genres: Vec<String>,
    pub runtime: Option<String>,
    /// A YouTube video id to play muted in the hero, when the addon names a
    /// trailer.
    pub trailer: Option<String>,
    /// What the hero's Play plays, as the title page's primary button reads
    /// it ("Play", "Resume S2:E3", "Play S1:E1"), so every app plays the same
    /// video. None until a series' episodes are read from its meta, while its
    /// next episode is not out, and when no addon gives its meta: the hero
    /// then offers Details alone.
    pub play: Option<PlayTarget>,
    /// The page's meta is still being read: Play may come. Apps keep Play's
    /// place meanwhile, so it never pushes the buttons when it lands.
    pub play_pending: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[cfg_attr(
    feature = "ts",
    derive(ts_rs::TS),
    ts(export, export_to = "../../../apps/web/src/core/generated/")
)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum HomeUpdate {
    Header { header: Box<HomeHeader> },
    Rows { diffs: Vec<ListDiff<HomeRow>> },
}

struct CatalogSlot {
    row_id: String,
    /// The first ranked catalog of its kind (`RANKED`): a Top 10 row.
    ranked: bool,
    addon: InstalledAddon,
    path: ResourcePath,
}

/// A live Home screen. Dropping it cancels all of its work.
pub struct HomeView {
    core: Core,
    rows: Arc<Mutex<ObservableVector<HomeRow>>>,
    header: SharedObservable<HomeHeader>,
    _tasks: JoinSet<()>,
    /// Rows loading again (`retry_row`).
    retries: Mutex<JoinSet<()>>,
}

#[derive(Debug, Clone, Serialize)]
#[cfg_attr(
    feature = "ts",
    derive(ts_rs::TS),
    ts(export, export_to = "../../../apps/web/src/core/generated/")
)]
#[serde(rename_all = "camelCase")]
pub struct HomeSnapshot {
    pub header: HomeHeader,
    pub rows: Vec<HomeRow>,
}

impl HomeView {
    pub fn open(core: &Core) -> Self {
        // Subscribed before reading, so no addon change falls in between.
        let changes = core.library().subscribe();
        let kids = core.policy().kids();
        let access = core.library().subscribe();
        let slots = board(core);
        let ids = slots.iter().map(|s| s.row_id.clone()).collect();
        // Room for every row's answer and a removal in one burst: a push
        // that falls further behind than its buffer gets every row again
        // as a reset (850 KB on a 118-catalog Home).
        let mut initial = ObservableVector::with_capacity(16.max(slots.len() * 2 + 8));
        if kids {
            initial.push_back(kids_row(core));
        }
        for slot in &slots {
            initial.push_back(loading_row(slot));
        }
        let rows = Arc::new(Mutex::new(initial));
        let header = SharedObservable::new(HomeHeader::default());
        let mut tasks = JoinSet::new();
        if kids {
            tasks.spawn(watch_kids_row(core.clone(), access, rows.clone()));
        }
        // Continue Watching is in the first snapshot, from the library and
        // what is kept. Subscribed before reading, as above.
        let watched = (core.library().subscribe(), core.account_changes());
        let mut shelf = Continue::new(core);
        shelf.recall_newest();
        // The frames it misses are asked for by `watch_continue`'s own draw.
        shelf.draw(&rows);
        tasks.spawn(watch_continue(
            shelf,
            kids,
            watched.0,
            watched.1,
            rows.clone(),
            header.clone(),
        ));
        tasks.spawn(watch_offline(core.clone(), header.clone()));
        tasks.spawn(load_catalogs(
            core.clone(),
            slots,
            rows.clone(),
            header.clone(),
        ));
        tasks.spawn(watch_addons(
            core.clone(),
            changes,
            ids,
            rows.clone(),
            header.clone(),
        ));
        tasks.spawn(watch_hero_play(core.clone(), header.clone()));
        tasks.spawn(watch_hero_backdrops(core.clone(), header.clone()));
        Self {
            core: core.clone(),
            rows,
            header,
            _tasks: tasks,
            retries: Mutex::default(),
        }
    }

    /// "Try again" on one catalog row (Apple journey review r2 P3-8): only
    /// that catalog is asked again. The row shows loading, then the answer;
    /// a retry that fails leaves the row failed. False when no shown
    /// catalog row has this id.
    pub fn retry_row(&self, row_id: &str) -> bool {
        let Some(slot) = board(&self.core).into_iter().find(|s| s.row_id == row_id) else {
            return false;
        };
        update_row(&self.rows, row_id, |row| {
            row.state = RowState::Loading;
            row.tiles.clear();
        });
        let mut retries = lock(&self.retries);
        while retries.try_join_next().is_some() {}
        retries.spawn(load_catalogs(
            self.core.clone(),
            vec![slot],
            self.rows.clone(),
            self.header.clone(),
        ));
        true
    }

    pub fn snapshot(&self) -> HomeSnapshot {
        HomeSnapshot {
            header: self.header.get(),
            rows: lock(&self.rows).iter().cloned().collect(),
        }
    }

    /// Snapshot plus a stream of coalesced updates (at most one per frame).
    pub fn subscribe(
        &self,
    ) -> (
        HomeSnapshot,
        Pin<Box<dyn Stream<Item = Vec<HomeUpdate>> + Send>>,
    ) {
        let (values, row_stream) = lock(&self.rows)
            .subscribe()
            .into_values_and_batched_stream();
        let header_stream = self.header.subscribe();
        let snapshot = HomeSnapshot {
            header: self.header.get(),
            rows: values.into_iter().collect(),
        };
        let rows = row_stream.map(|batch| {
            vec![HomeUpdate::Rows {
                diffs: batch.into_iter().map(ListDiff::from).collect(),
            }]
        });
        let headers = header_stream.map(|header| {
            vec![HomeUpdate::Header {
                header: Box::new(header),
            }]
        });
        let merged = futures_util::stream::select(rows, headers);
        (snapshot, Box::pin(coalesce(Box::pin(merged), FRAME)))
    }
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

/// Board catalogs: those whose required extras all have defaults (search-only
/// catalogs are skipped), in addon then catalog order.
fn catalog_slots(addons: &[InstalledAddon]) -> Vec<CatalogSlot> {
    let mut slots = Vec::new();
    let mut ranked_kinds = HashSet::new();
    for addon in addons {
        for catalog in &addon.manifest.catalogs {
            let Some(extra) = catalog.default_required_extra() else {
                continue;
            };
            // Only a catalog listed in `RANKED`, with nothing to pick, and of a
            // kind Home names; the first such of each kind in addon order.
            let ranked = extra.is_empty()
                && kind_label(&catalog.r#type).is_some()
                && RANKED
                    .iter()
                    .any(|&(a, c)| a == addon.id() && c == catalog.id)
                && ranked_kinds.insert(catalog.r#type.clone());
            slots.push(CatalogSlot {
                row_id: row_id(addon, &catalog.r#type, &catalog.id),
                ranked,
                addon: addon.clone(),
                path: ResourcePath {
                    resource: "catalog".into(),
                    r#type: catalog.r#type.clone(),
                    id: catalog.id.clone(),
                    extra,
                },
            });
        }
    }
    slots
}

/// The user's order first (ids that still exist, first mention wins), then
/// every other catalog in addon order; each with whether it is hidden. A
/// twin, a catalog titled as one before it in addon order (in any case), is
/// hidden until the user shows it: no addon's name tells the two apart (the
/// owner, 2026-10-22). The catalog's own title decides, not the row's: a
/// Top 10 row's "Top 10 Movies" leaves the twins as they were. The user's
/// own choice wins either way.
fn arrange(slots: Vec<CatalogSlot>, prefs: &HomeRows) -> Vec<(CatalogSlot, bool)> {
    let mut titles = HashSet::new();
    let twins: Vec<bool> = slots
        .iter()
        .map(|s| !titles.insert(list_title(s).to_lowercase()))
        .collect();
    let rank = |id: &str| prefs.order.iter().position(|o| o == id);
    let mut slots: Vec<(usize, CatalogSlot)> = slots.into_iter().enumerate().collect();
    // Stable: unordered rows keep addon order after all ordered ones.
    slots.sort_by_key(|(i, s)| (rank(&s.row_id).unwrap_or(usize::MAX), *i));
    slots
        .into_iter()
        .map(|(i, s)| {
            let off_by_default = twins[i] || added_service(&s);
            let hidden = prefs.hidden.contains(&s.row_id)
                || (off_by_default && !prefs.shown.contains(&s.row_id));
            (s, hidden)
        })
        .collect()
}

/// A service list the default Streaming Catalogs link brought for
/// Discover's service filter (plans/discover-v2.md section 5): off Home
/// until the user turns it on, so Home keeps the five it showed. Only the
/// default link itself: a link or an addon the user added keeps its rows.
fn added_service(slot: &CatalogSlot) -> bool {
    const HOME: [&str; 5] = ["nfx", "hbm", "dnp", "amp", "atp"];
    slot.addon.id() == "pw.ers.netflix-catalog"
        && !HOME.contains(&slot.path.id.as_str())
        && crate::defaults::list()
            .iter()
            .any(|d| d.key == "streamingcatalogs" && d.url == slot.addon.transport_url.as_str())
}

fn shown(arranged: Vec<(CatalogSlot, bool)>) -> Vec<CatalogSlot> {
    arranged
        .into_iter()
        .filter_map(|(s, hidden)| (!hidden).then_some(s))
        .collect()
}

/// The catalog rows Home shows: none for a kids profile, so it never asks
/// an addon for a catalog (plans/m11-kids.md 14.1).
fn board(core: &Core) -> Vec<CatalogSlot> {
    if core.policy().kids() {
        return Vec::new();
    }
    let addons = core.installed_addons().unwrap_or_default();
    shown(arrange(catalog_slots(&addons), &core.prefs().home_rows))
}

/// One catalog as the "Customize Home" screen lists it.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[cfg_attr(
    feature = "ts",
    derive(ts_rs::TS),
    ts(export, export_to = "../../../apps/web/src/core/generated/")
)]
#[serde(rename_all = "camelCase")]
pub struct HomeCatalog {
    pub row_id: String,
    pub title: String,
    pub source: String,
    pub hidden: bool,
}

impl Core {
    /// "Remove from Continue Watching": the title leaves Continue Watching
    /// and Next Up on every synced device until it is played again (journey
    /// reviews 2026-10-20, web P2-10, Apple P2-3, Android P2-1).
    pub fn remove_from_continue(&self, item_id: &str) -> Result<(), CoreError> {
        self.library()
            .dismiss(self.profile(), item_id, self.clock())?;
        Ok(())
    }

    /// Hides or shows one Home row. Only `homeRows.hidden` and
    /// `homeRows.shown` (a twin shown on purpose) are written, and ids of
    /// catalogs that are gone stay in them.
    pub fn set_home_row_hidden(
        &self,
        row_id: &str,
        hidden: bool,
    ) -> Result<Vec<HomeCatalog>, CoreError> {
        let rows = self.prefs().home_rows;
        let (mut on, mut off) = (rows.shown, rows.hidden);
        on.retain(|id| id != row_id);
        off.retain(|id| id != row_id);
        if hidden { &mut off } else { &mut on }.push(row_id.to_owned());
        self.set_prefs(&serde_json::json!({"homeRows": {"hidden": off, "shown": on}}))?;
        Ok(self.home_catalogs())
    }

    /// Moves one Home row `by` places (negative is up) among all Home rows,
    /// hidden ones included. Only `homeRows.order` is written; ids of
    /// catalogs that are gone are kept after the rest. Two devices moving
    /// rows at once: the later order wins as a whole.
    pub fn move_home_row(&self, row_id: &str, by: i64) -> Result<Vec<HomeCatalog>, CoreError> {
        let mut ids: Vec<String> = self.home_catalogs().into_iter().map(|c| c.row_id).collect();
        let Some(from) = ids.iter().position(|id| id == row_id) else {
            return Err(CoreError::BadPrefs(format!("no Home row {row_id}")));
        };
        let to = (from as i64)
            .saturating_add(by)
            .clamp(0, ids.len() as i64 - 1) as usize;
        let moved = ids.remove(from);
        ids.insert(to, moved);
        let gone = self
            .prefs()
            .home_rows
            .order
            .into_iter()
            .filter(|id| !ids.contains(id));
        let order: Vec<String> = ids.iter().cloned().chain(gone).collect();
        self.set_prefs(&serde_json::json!({"homeRows": {"order": order}}))?;
        Ok(self.home_catalogs())
    }

    /// Home's row choices follow an addon whose link changed from `old` to
    /// `new`: the ids made from the old link take the new one's tag. Only
    /// the `homeRows` leaves that change are written, so another device's
    /// edit of the others stands.
    pub(crate) fn move_home_rows(&self, old: &str, new: &str) -> Result<(), CoreError> {
        let (from, to) = (
            format!("@{}:", install_tag(old)),
            format!("@{}:", install_tag(new)),
        );
        let rows = self.prefs().home_rows;
        let mut patch = serde_json::Map::new();
        for (leaf, ids) in [
            ("hidden", &rows.hidden),
            ("order", &rows.order),
            ("shown", &rows.shown),
        ] {
            let moved: Vec<String> = ids.iter().map(|id| id.replacen(&from, &to, 1)).collect();
            if moved != *ids {
                patch.insert(leaf.into(), moved.into());
            }
        }
        if !patch.is_empty() {
            self.set_prefs(&serde_json::json!({ "homeRows": patch }))?;
        }
        Ok(())
    }

    /// Every Home catalog in the order Home uses, hidden ones included where
    /// they would sit.
    pub fn home_catalogs(&self) -> Vec<HomeCatalog> {
        let slots = catalog_slots(&self.installed_addons().unwrap_or_default());
        arrange(slots, &self.prefs().home_rows)
            .into_iter()
            .map(|(slot, hidden)| HomeCatalog {
                title: row_title(&slot),
                source: slot.addon.manifest.name.clone(),
                row_id: slot.row_id,
                hidden,
            })
            .collect()
    }
}

/// Home follows addon changes and the user's row choices (a preference).
pub(crate) async fn home_changed(
    changes: &mut tokio::sync::broadcast::Receiver<Vec<Table>>,
) -> bool {
    use tokio::sync::broadcast::error::RecvError;
    loop {
        match changes.recv().await {
            Ok(tables)
                if tables
                    .iter()
                    .any(|t| matches!(t, Table::Addons | Table::Settings)) =>
            {
                return true;
            }
            Ok(_) => {}
            Err(RecvError::Lagged(_)) => return true,
            Err(RecvError::Closed) => return false,
        }
    }
}

/// A Home row's id: the addon, its installation, the kind and the catalog.
pub(crate) fn row_id(addon: &InstalledAddon, kind: &str, catalog: &str) -> String {
    format!(
        "{}@{}:{kind}:{catalog}",
        addon.id(),
        install_tag(addon.transport_url.as_str())
    )
}

/// Tells installations of the same addon apart (two configurations share a
/// manifest id) without putting the URL, which can hold keys, in the row id.
pub(crate) fn install_tag(transport_url: &str) -> String {
    // FNV-1a, 64 bit: stable across versions and platforms.
    let hash = transport_url
        .bytes()
        .fold(0xcbf2_9ce4_8422_2325_u64, |h, b| {
            (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)
        });
    format!("{:08x}", hash >> 32)
}

/// How many Home catalogs Search's shelf tries before giving up.
const START_TRIES: usize = 3;

/// Search's shelf to start from when nothing is typed: a kids profile's own
/// list, else the first Home catalog that answers with titles, as the row
/// Home shows it (its title, never an addon's name). None offline, with no
/// catalog and with an empty kids list.
pub(crate) async fn start_row(core: &Core) -> Option<HomeRow> {
    if core.policy().kids() {
        return kids_start(core);
    }
    for slot in board(core).into_iter().take(START_TRIES) {
        let result = core
            .addons()
            .fetch(&slot.addon, &slot.path, SOFT_DEADLINE)
            .await;
        let mut one = ObservableVector::new();
        one.push_back(loading_row(&slot));
        let rows = Mutex::new(one);
        apply_catalog(core, &rows, &slot.row_id, result);
        let ready = lock(&rows)
            .iter()
            .find(|r| r.state == RowState::Ready)
            .cloned();
        if ready.is_some() {
            return ready;
        }
    }
    None
}

/// A kids profile's list as a shelf; None while it is empty.
pub(crate) fn kids_start(core: &Core) -> Option<HomeRow> {
    Some(kids_row(core)).filter(|r| r.state == RowState::Ready)
}

fn loading_row(slot: &CatalogSlot) -> HomeRow {
    HomeRow {
        row_id: slot.row_id.clone(),
        title: row_title(slot),
        source: slot.addon.manifest.name.clone(),
        state: RowState::Loading,
        tiles: Vec::new(),
        ranked: slot.ranked,
        list: slot.ranked.then(|| list_title(slot)),
    }
}

/// Follows the installed addons: rows of catalogs that stay keep their tiles
/// (so nothing flashes), new catalogs load, removed ones go, and the order
/// follows the addon order. The swap is one batch of diffs.
async fn watch_addons(
    core: Core,
    mut changes: tokio::sync::broadcast::Receiver<Vec<Table>>,
    mut ids: Vec<String>,
    rows: Arc<Mutex<ObservableVector<HomeRow>>>,
    header: SharedObservable<HomeHeader>,
) {
    let mut loads = JoinSet::new();
    let mut key = core.rpdb_key();
    while home_changed(&mut changes).await {
        while loads.try_join_next().is_some() {}
        // The RPDB key comes from an addon: added, removed or switched, every
        // tile already drawn takes the band as it is now.
        let now = core.rpdb_key();
        if now != key {
            recover_home(&core, key.take(), now.clone(), &rows, &header);
            key = now;
        }
        let slots = board(&core);
        let next: Vec<String> = slots.iter().map(|s| s.row_id.clone()).collect();
        if next == ids {
            continue;
        }
        let before = std::mem::replace(&mut ids, next);
        let mut fresh = Vec::new();
        {
            let mut rows = lock(&rows);
            let mut swapped: Vec<HomeRow> = find_row(&rows, CONTINUE_ROW_ID)
                .map(|i| rows[i].clone())
                .into_iter()
                .collect();
            for slot in slots {
                match find_row(&rows, &slot.row_id) {
                    Some(i) => swapped.push(rows[i].clone()),
                    // On the board before and gone: its catalog answered
                    // with nothing, and stays off Home.
                    None if before.contains(&slot.row_id) => {}
                    None => {
                        swapped.push(loading_row(&slot));
                        fresh.push(slot);
                    }
                }
            }
            rows.clear();
            rows.append(swapped.into_iter().collect());
        }
        maybe_pick_hero(&rows, &header);
        // Hiding, showing or moving rows that kept their tiles loads nothing.
        if !fresh.is_empty() {
            loads.spawn(load_catalogs(
                core.clone(),
                fresh,
                rows.clone(),
                header.clone(),
            ));
        }
    }
}

/// Draws these tiles again after the RPDB key changed from `old` to `new`
/// (`Tile::recovered`): Home's rows and hero, Discover's items.
pub(crate) fn recover_tiles<'a>(
    core: &Core,
    old: Option<String>,
    new: Option<String>,
    tiles: impl IntoIterator<Item = &'a mut Tile>,
) {
    let tiles: Vec<&mut Tile> = tiles.into_iter().collect();
    let ids: Vec<String> = tiles.iter().map(|t| t.id.clone()).collect();
    let old = core.covers_with(old, ids.iter().map(String::as_str));
    let new = core.covers_with(new, ids.iter().map(String::as_str));
    for tile in tiles {
        *tile = tile.clone().recovered(&old, &new);
    }
}

/// Every tile of Home and the hero drawn again with the key `new` in place
/// of `old`, as one batch of row diffs.
fn recover_home(
    core: &Core,
    old: Option<String>,
    new: Option<String>,
    rows: &Arc<Mutex<ObservableVector<HomeRow>>>,
    header: &SharedObservable<HomeHeader>,
) {
    let mut rows = lock(rows);
    let mut next: Vec<HomeRow> = rows.iter().cloned().collect();
    let mut heroes = header.get().heroes;
    recover_tiles(
        core,
        old,
        new,
        next.iter_mut()
            .flat_map(|r| r.tiles.iter_mut())
            .chain(heroes.iter_mut().map(|h| &mut h.tile)),
    );
    for (i, row) in next.into_iter().enumerate() {
        if row != rows[i] {
            rows.set(i, row);
        }
    }
    if heroes != header.get().heroes {
        // The offline banner stays as it is.
        header.update(|h| h.heroes = heroes);
    }
}

/// A row's title; a Top 10 row reads "Top 10 Movies".
fn row_title(slot: &CatalogSlot) -> String {
    match kind_label(&slot.path.r#type) {
        Some(label) if slot.ranked => format!("Top 10 {label}"),
        _ => list_title(slot),
    }
}

/// The catalog's own title ("Popular Movies").
fn list_title(slot: &CatalogSlot) -> String {
    let name = slot
        .addon
        .manifest
        .catalogs
        .iter()
        .find(|c| c.id == slot.path.id && c.r#type == slot.path.r#type)
        .and_then(|c| c.name.clone())
        .unwrap_or_else(|| slot.path.id.clone());
    catalog_title(&name, &slot.path.r#type, &slot.addon.manifest.name)
}

/// A row's title: the catalog's name and the kind it lists ("Popular Movies"), with its spaces made
/// single (Streaming Catalogs' "Prime  Video"). No addon's name shows on Home, so a name that starts with
/// the addon's name ("trakt - Popular movies" from Trakt Tv) drops that start, and a kind the name already
/// says is not added. A kind Marquee does not know is never added: it is often the addon's own name
/// (Trakt Tv's type "trakt"), and the name says what the row lists. A known kind stays even when the
/// addon's name holds it (The Movie Database Addon's "Popular Movies").
pub(crate) fn catalog_title(name: &str, kind: &str, source: &str) -> String {
    let name = without_source(
        &name.split_whitespace().collect::<Vec<_>>().join(" "),
        source,
    );
    match kind_label(kind) {
        Some(label) if !says_kind(&name, label) => format!("{name} {label}"),
        _ => name,
    }
}

/// Whether `name` already says the kind `label`, in its own word or the usual other one ("Fresh TV Shows" says
/// Series, "Classic Films" says Movies).
fn says_kind(name: &str, label: &str) -> bool {
    let other = match label {
        "Series" => "Shows",
        "Movies" => "Films",
        _ => "",
    };
    has_words(name, label) || has_words(name, other)
}

/// Words that only say a kind: what is left of a name after an addon's word must say more than these.
const KIND_WORDS: [&str; 12] = [
    "movie", "movies", "film", "films", "series", "show", "shows", "tv", "live", "channel",
    "channels", "anime",
];

/// The hero's caption, never with the addon's name (the owner, 2026-10-22):
/// "#3 in Popular Movies", the tile's real place, only in a ranked catalog;
/// any other row's title alone, since a place there ranks nothing.
fn hero_reason(row: &HomeRow, place: usize) -> String {
    match &row.list {
        Some(list) => format!("#{place} in {list}"),
        None => row.title.clone(),
    }
}

/// Lowercase words of letters and digits.
fn words(text: &str) -> Vec<String> {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(str::to_lowercase)
        .collect()
}

/// The words that name an addon: its name less the generic ones ("Trakt Tv" is "trakt").
fn source_words(source: &str) -> Vec<String> {
    const GENERIC: [&str; 7] = [
        "tv", "addon", "catalog", "catalogs", "stremio", "the", "for",
    ];
    words(source)
        .into_iter()
        .filter(|w| !GENERIC.contains(&w.as_str()))
        .collect()
}

/// Whether every word of `part` is in `text`, a plural matching its singular ("Random Movie" says "Movies").
fn has_words(text: &str, part: &str) -> bool {
    let stem = |w: &String| w.strip_suffix('s').unwrap_or(w).to_owned();
    let text: Vec<String> = words(text).iter().map(stem).collect();
    let part = words(part);
    !part.is_empty() && part.iter().all(|w| text.contains(&stem(w)))
}

/// A catalog's `name` without a leading addon name and its separator ("trakt - ", "Trakt: ", "Game Cinema
/// \u{2014} "), for a list that names the addon beside it (Home rows, Discover's catalogs). The addon's full
/// name is tried first ("Trakt Tv - Popular"), then its own words ("trakt - Popular"); the name stays as it
/// is unless what is left starts with a letter or digit ("Trakt's Picks", "Trakt.tv Popular").
///
/// Then two shorter marks of the addon (QA round 1: Home rows read "Kitsu Trending Anime" and "RT: Fresh TV Shows
/// Series"): its initials before a separator ("RT: " of Rotten Tomatoes), and one of its own words at the start
/// ("Kitsu " of Anime Kitsu) when what is left says more than a kind ("Trending", never "Movies" alone).
pub(crate) fn without_source(name: &str, source: &str) -> String {
    [words(source), source_words(source)]
        .iter()
        .find_map(|own| past_words(name, own))
        .or_else(|| past_initials(name, source))
        .or_else(|| past_one_word(name, source))
        .unwrap_or_else(|| name.to_owned())
}

/// Separators between an addon's mark and the catalog's own name.
const SEPARATORS: [char; 6] = ['-', ':', '|', '\u{b7}', '\u{2013}', '\u{2014}'];

/// What follows the addon's initials and a separator ("RT: Certified Fresh"); two initials at least, and the
/// separator is required, so a word that happens to spell them ("Up Next"'s "Un Certain Regard") stays.
fn past_initials(name: &str, source: &str) -> Option<String> {
    let initials: String = words(source)
        .iter()
        .filter_map(|w| w.chars().next())
        .collect();
    if initials.chars().count() < 2 {
        return None;
    }
    let rest = name.trim_start();
    let head = rest.get(..initials.len())?;
    let after = rest[initials.len()..].trim_start();
    if head.to_lowercase() != initials || !after.starts_with(SEPARATORS) {
        return None;
    }
    let rest = after.trim_start_matches(SEPARATORS).trim();
    rest.starts_with(char::is_alphanumeric)
        .then(|| rest.to_owned())
}

/// What follows one of the addon's own words at the start ("Kitsu Trending" of Anime Kitsu), when it still
/// says more than a kind. A name made only of the addon's words is its whole name ("Rotten Tomatoes" of Rotten
/// Tomatoes): it stays whole, never cut to "Tomatoes".
fn past_one_word(name: &str, source: &str) -> Option<String> {
    let own = words(source);
    if words(name).iter().all(|w| own.contains(w)) {
        return None;
    }
    source_words(source).into_iter().find_map(|word| {
        let rest = past_words(name, std::slice::from_ref(&word))?;
        words(&rest)
            .iter()
            .any(|w| !KIND_WORDS.contains(&w.as_str()))
            .then_some(rest)
    })
}

/// What follows `own` and one separator at the start of `name`, when it starts with a letter or digit.
fn past_words(name: &str, own: &[String]) -> Option<String> {
    if own.is_empty() {
        return None;
    }
    let mut rest = name.trim_start();
    for word in own {
        let head = rest.get(..word.len())?;
        let after = &rest[word.len()..];
        if head.to_lowercase() != *word || after.starts_with(char::is_alphanumeric) {
            return None;
        }
        rest = after.trim_start();
    }
    let rest = rest.trim_start_matches(SEPARATORS).trim();
    rest.starts_with(char::is_alphanumeric)
        .then(|| rest.to_owned())
}

/// The label of a kind Marquee knows; `None` for any other type, which is
/// never shown as is (an addon's own type is often its name: Trakt Tv's
/// "trakt").
pub(crate) fn kind_label(kind: &str) -> Option<&'static str> {
    match kind {
        "movie" => Some("Movies"),
        "series" => Some("Series"),
        "channel" => Some("Channels"),
        "tv" => Some("Live TV"),
        "anime" => Some("Anime"),
        _ => None,
    }
}

/// Where what is of no known kind is shown, in Search and Discover.
pub(crate) const OTHER_KIND: (&str, &str) = ("other", "Other");

/// The label of a known kind, else the neutral one (`OTHER_KIND`).
pub(crate) fn type_label(kind: &str) -> &'static str {
    kind_label(kind).unwrap_or(OTHER_KIND.1)
}

fn find_row(rows: &ObservableVector<HomeRow>, row_id: &str) -> Option<usize> {
    rows.iter().position(|r| r.row_id == row_id)
}

fn update_row(rows: &Mutex<ObservableVector<HomeRow>>, row_id: &str, f: impl FnOnce(&mut HomeRow)) {
    let mut rows = lock(rows);
    if let Some(index) = find_row(&rows, row_id) {
        let mut row = rows[index].clone();
        f(&mut row);
        if row != rows[index] {
            rows.set(index, row);
        }
    }
}

async fn load_catalogs(
    core: Core,
    slots: Vec<CatalogSlot>,
    rows: Arc<Mutex<ObservableVector<HomeRow>>>,
    header: SharedObservable<HomeHeader>,
) {
    let mut calls = JoinSet::new();
    let mine: Vec<String> = slots.iter().map(|s| s.row_id.clone()).collect();
    // Answers are read off the core's workers, one per CPU at a time: read
    // on the workers, a hundred catalogs from the cache kept every other
    // task (this view's own push, the next request) waiting behind them.
    let readers = Arc::new(tokio::sync::Semaphore::new(mq_rt::parallelism()));
    for slot in slots {
        let (core, readers) = (core.clone(), readers.clone());
        calls.spawn(async move {
            let result = core
                .addons()
                .fetch(&slot.addon, &slot.path, HARD_DEADLINE)
                .await;
            let _turn = readers.acquire_owned().await;
            let tiles = mq_rt::spawn_blocking(move || catalog_tiles(&core, result)).await;
            (
                slot.row_id,
                tiles.unwrap_or_else(|_| Err(crate::core::UNREADABLE_LIST.to_owned())),
            )
        });
    }
    let soft = mq_rt::sleep(SOFT_DEADLINE);
    tokio::pin!(soft);
    let mut soft_fired = false;
    loop {
        tokio::select! {
            joined = calls.join_next() => {
                let Some(joined) = joined else { break };
                let Ok((row_id, outcome)) = joined else { continue };
                apply_tiles(&rows, &row_id, outcome);
                maybe_pick_hero(&rows, &header);
            }
            _ = &mut soft, if !soft_fired => {
                soft_fired = true;
                let mut rows = lock(&rows);
                let slow: Vec<usize> = rows.iter().enumerate()
                    .filter(|(_, r)| r.state == RowState::Loading && mine.contains(&r.row_id))
                    .map(|(i, _)| i)
                    .collect();
                for index in slow {
                    let mut row = rows[index].clone();
                    row.state = RowState::Slow;
                    rows.set(index, row);
                }
            }
        }
    }
}

/// Fills the row from the catalog's answer.
fn apply_catalog(
    core: &Core,
    rows: &Mutex<ObservableVector<HomeRow>>,
    row_id: &str,
    result: Result<mq_addons::Fetched, mq_addons::AddonError>,
) {
    apply_tiles(rows, row_id, catalog_tiles(core, result));
}

/// A catalog's answer as a row's tiles, or why the row failed.
fn catalog_tiles(
    core: &Core,
    result: Result<mq_addons::Fetched, mq_addons::AddonError>,
) -> Result<Vec<Tile>, String> {
    result
        .map_err(|e| crate::core::list_failure(&e))
        .and_then(|f| {
            core.learn_imdb_ids(&f.body);
            // Each title once, where it first shows: a history catalog lists a
            // series once per episode watched (Trakt History Series, DARK five times).
            decode_catalog_head(&f.body, ROW_TILES).map_err(crate::core::unreadable_list)
        })
        .and_then(|response| match response {
            ResourceResponse::Metas { metas } => {
                let covers = core.covers(metas.iter().map(|m| m.id.as_str()));
                Ok(metas
                    .into_iter()
                    .map(|m| tile_from_preview(m, &covers))
                    .collect::<Vec<Tile>>())
            }
            _ => Err(crate::core::UNREADABLE_LIST.to_owned()),
        })
}

/// Fills the row with a catalog's tiles or its failure.
fn apply_tiles(
    rows: &Mutex<ObservableVector<HomeRow>>,
    row_id: &str,
    outcome: Result<Vec<Tile>, String>,
) {
    let mut rows = lock(rows);
    let Some(index) = find_row(&rows, row_id) else {
        return;
    };
    let mut row = rows[index].clone();
    // A row shown again loads again. The first answer fills it; a later
    // success may still replace a failure (an older load that failed
    // first), but nothing replaces tiles.
    let open = matches!(row.state, RowState::Loading | RowState::Slow);
    let recovers = matches!(row.state, RowState::Failed { .. }) && outcome.is_ok();
    if !open && !recovers {
        return;
    }
    // A catalog with nothing in it leaves Home, never a blank row (the
    // owner's rule: empty sections collapse).
    if outcome.as_ref().is_ok_and(Vec::is_empty) {
        rows.remove(index);
        return;
    }
    match outcome {
        Ok(mut tiles) => {
            if row.ranked {
                tiles.truncate(RANKED_TILES);
                for (place, tile) in (1u8..).zip(tiles.iter_mut()) {
                    tile.rank = Some(place);
                    tile.genre = tile.blurb.as_ref().and_then(|b| b.genres.first().cloned());
                }
            }
            row.tiles = tiles;
            row.state = RowState::Ready;
        }
        Err(reason) => row.state = RowState::Failed { reason },
    }
    if row != rows[index] {
        rows.set(index, row);
    }
}

/// A title's year line as the apps show it, with no dash (core backlog
/// C37): an open range ("2023" then a dash, as Cinemeta ends a running
/// series) reads "Since 2023", a closed one ("2008-2020", "2008 – 2020")
/// "2008 to 2020", and one year twice that year once. Anything else passes
/// as the addon wrote it; an empty line is none.
pub(crate) fn year_line(raw: Option<&str>) -> Option<String> {
    fn year(s: &str) -> Option<&str> {
        (s.len() == 4 && s.bytes().all(|b| b.is_ascii_digit())).then_some(s)
    }
    let raw = raw?.trim();
    if raw.is_empty() {
        return None;
    }
    let Some((from, to)) = raw.split_once(['-', '\u{2013}', '\u{2014}']) else {
        return Some(raw.to_owned());
    };
    let (from, to) = (from.trim(), to.trim());
    Some(match (year(from), year(to)) {
        (Some(from), None) if to.is_empty() => format!("Since {from}"),
        (Some(from), Some(to)) if from == to => from.to_owned(),
        (Some(from), Some(to)) => format!("{from} to {to}"),
        _ => raw.to_owned(),
    })
}

/// TMDB's image links, sizes and all.
const TMDB_IMAGES: &str = "https://image.tmdb.org/t/p/";
/// metahub's backdrops: `medium` and `large` are 1920x1080.
const METAHUB_BACKDROPS: &str = "https://images.metahub.space/background/";

/// A TMDB poster at a tile's size: addons link `original` (1365x2048,
/// 315 KB), decoded whole by every app while it scrolls; `w500` (500x750,
/// 81 KB) covers the largest tile drawn (a phone's 447 px, a desktop
/// retina shelf, a TV's 326 px). Any other link stays.
fn tile_poster(url: &str) -> String {
    match url
        .strip_prefix(TMDB_IMAGES)
        .and_then(|rest| rest.split_once('/'))
    {
        Some(("original" | "w780", path)) => format!("{TMDB_IMAGES}w500/{path}"),
        _ => url.to_owned(),
    }
}

/// A Continue Watching card's TMDB backdrop past w780 at w780 (780x439,
/// enough for a phone's 717 px card, where `original` runs to 3840 px).
/// Any other link stays.
fn card_backdrop(url: &str) -> String {
    match url
        .strip_prefix(TMDB_IMAGES)
        .and_then(|rest| rest.split_once('/'))
    {
        Some(("original" | "w1280", path)) => format!("{TMDB_IMAGES}w780/{path}"),
        _ => url.to_owned(),
    }
}

pub(crate) fn tile_from_preview(m: mq_protocol::MetaItemPreview, covers: &Covers) -> Tile {
    let links = |category: &str| -> Vec<String> {
        m.links
            .iter()
            .filter(|l| l.category.eq_ignore_ascii_case(category))
            .map(|l| l.name.clone())
            .collect()
    };
    let rating = imdb_rating(&m);
    let blurb = Blurb {
        description: m.description.clone(),
        genres: links("Genres").into_iter().take(3).collect(),
        runtime: m.runtime.clone(),
        trailer: m.trailer_streams.iter().find_map(|s| match &s.source {
            stremio_core::types::resource::StreamSource::YouTube { yt_id } => {
                youtube_id(yt_id).map(str::to_owned)
            }
            _ => None,
        }),
    };
    Tile {
        id: m.id,
        kind: m.r#type,
        name: m.name,
        poster: m.poster.map(|u| tile_poster(u.as_str())),
        background: m.background.map(|u| u.to_string()),
        logo: m.logo.map(|u| u.to_string()),
        poster_shape: serde_json::to_value(&m.poster_shape)
            .ok()
            .and_then(|v| v.as_str().map(str::to_owned))
            .unwrap_or_else(|| "poster".into()),
        release_info: year_line(m.release_info.as_deref()),
        progress: None,
        video_id: None,
        ratings: Ratings::of(rating.as_deref()),
        rating,
        blurb: Some(blurb),
        own_shape: None,
        poster_fallback: None,
        rank: None,
        genre: None,
    }
    .rated_cover(covers)
}

/// The hero carousel's pages. Rows count in display order only up to the
/// first one still loading, so a page never comes from a row further down
/// just because it answered first; Continue Watching never feeds it (the
/// hero repeating its first tile reads as a mistake). Round one takes each
/// such row's first tile with a background; once no row is loading, later
/// rounds take each row's next one, at most `HERO_PER_ROW` from a row and
/// `HERO_MAX` in all, with no title twice. Pages only grow: one stays while
/// its row holds its title, and new ones join at the end, so nothing moves
/// under the user. A kids Home has none: its tiles carry no background.
fn maybe_pick_hero(rows: &Mutex<ObservableVector<HomeRow>>, header: &SharedObservable<HomeHeader>) {
    let rows = lock(rows);
    let settled = rows.iter().all(|row| row.state != RowState::Loading);
    let ready: Vec<&HomeRow> = rows
        .iter()
        .take_while(|row| row.state != RowState::Loading)
        .filter(|row| row.row_id != CONTINUE_ROW_ID)
        .collect();
    let current = header.get().heroes;
    // A kept page takes its row's reason afresh: a ranked catalog that moved
    // its title from #3 to #5 says #5, as its Top 10 row does.
    let mut next: Vec<Hero> = current
        .iter()
        .filter_map(|hero| {
            rows.iter().find_map(|r| {
                let index = r
                    .tiles
                    .iter()
                    .position(|t| t.id == hero.tile.id && t.background.is_some());
                (r.row_id == hero.row_id)
                    .then_some(index)
                    .flatten()
                    .map(|index| Hero {
                        reason: hero_reason(r, index + 1),
                        ..hero.clone()
                    })
            })
        })
        .collect();
    let rounds = if settled { HERO_PER_ROW } else { 1 };
    for round in 1..=rounds {
        for row in &ready {
            if next.len() >= HERO_MAX {
                break;
            }
            if next.iter().filter(|h| h.row_id == row.row_id).count() >= round {
                continue;
            }
            let pick =
                row.tiles.iter().enumerate().find(|(_, t)| {
                    t.background.is_some() && !next.iter().any(|h| h.tile.id == t.id)
                });
            if let Some((index, tile)) = pick {
                let blurb = tile.blurb.clone().unwrap_or_default();
                next.push(Hero {
                    tile: tile.clone(),
                    row_id: row.row_id.clone(),
                    reason: hero_reason(row, index + 1),
                    description: blurb.description,
                    genres: blurb.genres,
                    runtime: blurb.runtime,
                    trailer: blurb.trailer,
                    play: None,
                    play_pending: true,
                });
            }
        }
    }
    if current != next {
        header.update(|h| h.heroes = next);
    }
}

/// The offline banner follows the network and the downloads.
async fn watch_offline(core: Core, header: SharedObservable<HomeHeader>) {
    let downloads = core.downloads();
    let mut boards = downloads.board().subscribe();
    let mut board = downloads.board().get();
    loop {
        let done = crate::views::downloads::visible(&core, &board)
            .iter()
            .filter(|r| r.state == crate::downloads::DownloadState::Done)
            .count() as u32;
        let offline = (board.link.offline && done > 0).then_some(HomeOffline { downloads: done });
        if header.get().offline != offline {
            header.update(|h| h.offline = offline);
        }
        match boards.next().await {
            Some(next) => board = next,
            None => return,
        }
    }
}

/// A series meta that did not answer is asked again only this long after.
const HERO_META_RETRY: Duration = Duration::from_secs(60);
/// Progress is written every few seconds while something plays: the pages'
/// Play is read again once the writes pause this long.
const HERO_PLAY_SETTLE: Duration = Duration::from_secs(1);

/// Gives each hero page its Play, each as soon as its own meta answers, so a
/// slow addon holds back only its page. A series' meta is read once and kept
/// for the view's life (a movie needs none); a change of progress or watched
/// marks reads Play again from the kept metas, with no fetch.
async fn watch_hero_play(core: Core, header: SharedObservable<HomeHeader>) {
    let mut pages = header.subscribe();
    let mut changes = core.library().subscribe();
    let mut metas: HashMap<String, MetaItem> = HashMap::new();
    // Asked and not answered (yet, or at all), by tile id: when it was asked.
    let mut asked: HashMap<String, mq_rt::Instant> = HashMap::new();
    let mut waiting: HashSet<String> = HashSet::new();
    let mut fetches = futures_util::stream::FuturesUnordered::new();
    let mut dirty = true;
    // Progress written while something plays: Play is read again once the writes pause.
    let mut settle: Option<mq_rt::Instant> = None;
    loop {
        if dirty {
            dirty = false;
            let heroes = header.get().heroes;
            asked.retain(|id, _| waiting.contains(id) || heroes.iter().any(|h| h.tile.id == *id));
            for hero in &heroes {
                let tile = &hero.tile;
                if metas.contains_key(&tile.id) {
                    continue;
                }
                if tile.kind == "movie" {
                    // A movie plays itself: its meta adds nothing to the target.
                    if let Ok(meta) = serde_json::from_value(serde_json::json!(
                        {"id": tile.id, "type": tile.kind, "name": tile.name}
                    )) {
                        metas.insert(tile.id.clone(), meta);
                    }
                    continue;
                }
                if asked
                    .get(&tile.id)
                    .is_some_and(|at| at.elapsed() < HERO_META_RETRY)
                {
                    continue;
                }
                asked.insert(tile.id.clone(), mq_rt::Instant::now());
                waiting.insert(tile.id.clone());
                let (core, kind, id) = (core.clone(), tile.kind.clone(), tile.id.clone());
                fetches.push(async move {
                    let meta = core.fetch_meta(&kind, &id).await.ok().map(|(m, _)| m);
                    (id, meta)
                });
            }
            publish_hero_play(&core, &header, &heroes, &metas, &waiting);
        }
        // A page whose meta did not answer is asked again on its own, not only when something else happens.
        let retry = asked
            .iter()
            .filter(|(id, _)| !waiting.contains(*id))
            .map(|(_, at)| *at + HERO_META_RETRY)
            .min();
        tokio::select! {
            Some((id, meta)) = fetches.next() => {
                waiting.remove(&id);
                if let Some(meta) = meta {
                    asked.remove(&id);
                    metas.insert(id, meta);
                }
                dirty = true;
            }
            page = pages.next() => match page {
                Some(_) => dirty = true,
                None => return,
            },
            tables = crate::views::next_change(&mut changes) => match tables {
                Some(t) if t.iter().any(|t| matches!(t, Table::Progress | Table::Watched)) => {
                    settle = Some(mq_rt::Instant::now() + HERO_PLAY_SETTLE);
                }
                Some(_) => {}
                None => return,
            },
            () = mq_rt::sleep_until(settle.unwrap_or_else(mq_rt::Instant::now)), if settle.is_some() => {
                settle = None;
                dirty = true;
            }
            () = mq_rt::sleep_until(retry.unwrap_or_else(mq_rt::Instant::now)), if retry.is_some() => {
                dirty = true;
            }
        }
    }
}

/// Each hero page's backdrop is TMDB's textless scene frame of its title
/// when TMDB holds one, the rule first run's still follows
/// (plans/batch-2.md F7): a catalog's own background is often key art, a
/// collage on a flat ground. A page shows its addon's background until the
/// frame is known and keeps it when TMDB has none or cannot be asked, so
/// nothing waits for TMDB. Each title is asked once per view; TMDB's answers
/// are kept a day (`tmdb_textless_backdrop`). ponytail: a failed ask keeps
/// the addon's background for the view's life; retry it if that shows.
async fn watch_hero_backdrops(core: Core, header: SharedObservable<HomeHeader>) {
    // No token, or a kids profile (whose Home has no hero): nothing to ask, for the view's life.
    if !core.tmdb_ready() {
        return;
    }
    let mut pages = header.subscribe();
    // Answered, by tile id: the frame, or none.
    let mut frames: HashMap<String, Option<String>> = HashMap::new();
    let mut asked: HashSet<String> = HashSet::new();
    let mut asks = futures_util::stream::FuturesUnordered::new();
    loop {
        for hero in header.get().heroes {
            let tile = hero.tile;
            if asked.insert(tile.id.clone()) {
                let core = core.clone();
                asks.push(async move {
                    let frame = core.tmdb_textless_backdrop(&tile.kind, &tile.id).await;
                    (tile.id, frame)
                });
            }
        }
        header.update_if(|current| {
            let mut changed = false;
            for hero in &mut current.heroes {
                if let Some(Some(frame)) = frames.get(&hero.tile.id)
                    && hero.tile.background.as_ref() != Some(frame)
                {
                    hero.tile.background = Some(frame.clone());
                    changed = true;
                }
            }
            changed
        });
        tokio::select! {
            Some((id, frame)) = asks.next() => {
                frames.insert(id, frame);
            }
            page = pages.next() => if page.is_none() {
                return;
            },
        }
    }
}

/// Each page's Play from its kept meta, merged into the pages as they are
/// now; a page whose meta is still on its way says so (`play_pending`).
fn publish_hero_play(
    core: &Core,
    header: &SharedObservable<HomeHeader>,
    heroes: &[Hero],
    metas: &HashMap<String, MetaItem>,
    waiting: &HashSet<String>,
) {
    let found: HashMap<&str, Option<PlayTarget>> = heroes
        .iter()
        .filter_map(|h| Some((h, metas.get(&h.tile.id)?)))
        .map(|(h, meta)| (h.tile.id.as_str(), hero_play(core, &h.tile, meta)))
        .collect();
    header.update_if(|current| {
        let mut changed = false;
        for hero in &mut current.heroes {
            let id = hero.tile.id.as_str();
            let (play, pending) = match found.get(id) {
                Some(play) => (play.clone(), false),
                None if waiting.contains(id) => (None, true),
                // No meta came: Details alone, until a later ask answers.
                None if heroes.iter().any(|h| h.tile.id == id) => (None, false),
                // Picked meanwhile: the round its own change starts has it.
                None => continue,
            };
            if hero.play != play || hero.play_pending != pending {
                hero.play = play;
                hero.play_pending = pending;
                changed = true;
            }
        }
        changed
    });
}

/// The title page's primary button for one hero page, on this profile, from
/// its meta. A series watched to its end says "Play again", the episode it
/// starts from being on its own page.
fn hero_play(core: &Core, tile: &Tile, meta: &MetaItem) -> Option<PlayTarget> {
    // Progress is kept under the id the page asked for, as the title page reads it; an addon may write its
    // meta's id another way.
    let (id, kind) = (&tile.id, &tile.kind);
    let profile = core.profile();
    let library = core.library();
    let resume = library.latest_progress(profile, id).unwrap_or(None);
    let watched: HashSet<String> = library
        .watched_videos(profile, id)
        .unwrap_or_default()
        .into_iter()
        .collect();
    let now = mq_library::hlc::now_ms() as i64;
    let mut target = play_target(meta, kind, resume, &watched, now).0?;
    if target.label.starts_with("Play again") {
        target.label = "Play again".into();
    }
    Some(target)
}

async fn watch_continue(
    mut shelf: Continue,
    kids: bool,
    mut changes: tokio::sync::broadcast::Receiver<Vec<Table>>,
    mut accounts: AccountChanges,
    rows: Arc<Mutex<ObservableVector<HomeRow>>>,
    header: SharedObservable<HomeHeader>,
) {
    // A streaming account coming or going changes " · On this device"
    // (`kept_here`): the row is read again then too.
    let mut open = true;
    // While something plays, its progress saves (every few seconds) show
    // here at most once per `PLAYING_REFRESH`, and at once when the play
    // ends (batch 13 perf C2): each refresh reads every tile's meta.
    let (mut plays, mut counting) = (shelf.core.plays(), true);
    let mut waiting: Option<mq_rt::Instant> = None;
    // Look-ups run beside the loop, so a change never waits for an addon.
    let mut pending = FuturesUnordered::new();
    let mut busy: HashMap<Job, bool> = HashMap::new();
    let mut jobs = {
        shelf.recall().await;
        shelf.wanted(true)
    };
    let mut last = mq_rt::Instant::now();
    loop {
        jobs.extend(shelf.draw(&rows));
        maybe_pick_hero(&rows, &header);
        let drawn = mq_rt::Instant::now();
        let mut redraw: Option<mq_rt::Instant> = None;
        // Waits until the row is to be drawn again.
        loop {
            for job in jobs.drain(..) {
                match busy.entry(job) {
                    // Asked before the change: asked once more when it lands.
                    // A frame does not change with the library.
                    Entry::Occupied(mut again) => {
                        *again.get_mut() = !matches!(again.key(), Job::Frame(_));
                    }
                    Entry::Vacant(new) => {
                        pending.push(look_up(shelf.core.clone(), new.key().clone()));
                        new.insert(false);
                    }
                }
            }
            let refresh = tokio::select! {
                tables = crate::views::next_change(&mut changes) => {
                    let Some(tables) = tables else { return };
                    let now = tables.iter().any(|t| {
                        matches!(t, Table::Watched | Table::LibraryItems | Table::Addons)
                            || (kids && *t == Table::Access)
                    });
                    if now || !tables.contains(&Table::Progress) {
                        now
                    } else if *plays.borrow() == 0 || last.elapsed() >= PLAYING_REFRESH {
                        true
                    } else {
                        waiting.get_or_insert(last + PLAYING_REFRESH);
                        false
                    }
                }
                moved = accounts.changed(), if open => {
                    open = moved.is_ok();
                    open
                }
                ended = plays.changed(), if counting => {
                    counting = ended.is_ok();
                    let open_plays = *plays.borrow_and_update();
                    waiting.is_some() && open_plays == 0
                }
                () = mq_rt::sleep_until(waiting.unwrap_or_else(mq_rt::Instant::now)),
                    if waiting.is_some() => true,
                Some(found) = pending.next(), if !pending.is_empty() => {
                    let mut found = Some(found);
                    while let Some((job, answer)) = found {
                        if busy.remove(&job) == Some(true) {
                            jobs.push(job.clone());
                        }
                        shelf.learn(job, answer);
                        found = pending.next().now_or_never().flatten();
                    }
                    // Answers close together are drawn together.
                    if pending.is_empty() {
                        break;
                    }
                    redraw.get_or_insert(drawn + DRAW_EVERY);
                    false
                }
                () = mq_rt::sleep_until(redraw.unwrap_or_else(mq_rt::Instant::now)),
                    if redraw.is_some() => break,
            };
            if refresh {
                waiting = None;
                last = mq_rt::Instant::now();
                shelf.read();
                shelf.recall().await;
                jobs.extend(shelf.wanted(false));
                break;
            }
        }
    }
}

/// How often Continue Watching shows a play's progress while it plays.
const PLAYING_REFRESH: Duration = Duration::from_secs(60);

/// A kids Home follows the list at once, before any network work: its own
/// row is read again, and Continue Watching and Next Up tiles off the list
/// go (a refresh waiting on metas puts back nothing, `apply_continue`).
async fn watch_kids_row(
    core: Core,
    mut changes: tokio::sync::broadcast::Receiver<Vec<Table>>,
    rows: Arc<Mutex<ObservableVector<HomeRow>>>,
) {
    while let Some(tables) = crate::views::next_change(&mut changes).await {
        if tables.contains(&Table::Access) {
            let next = kids_row(&core);
            update_row(&rows, KIDS_ROW_ID, |row| *row = next);
            let policy = core.policy();
            let mut rows = lock(&rows);
            if let Some(index) = find_row(&rows, CONTINUE_ROW_ID) {
                let mut row = rows[index].clone();
                row.tiles.retain(|t| {
                    let video = t.video_id.as_deref().unwrap_or(&t.id);
                    shows(&policy, &t.kind, &t.id, video)
                });
                if row.tiles.is_empty() {
                    rows.remove(index);
                } else if row != rows[index] {
                    rows.set(index, row);
                }
            }
        }
    }
}

/// "Your shows and movies": the 20 most recently allowed of the counted list.
fn kids_row(core: &Core) -> HomeRow {
    let list = core.library().allowed_list(core.profile());
    let counted: Vec<AllowedRow> = list
        .map(|l| l.counted)
        .unwrap_or_default()
        .into_iter()
        .rev()
        .take(ROW_TILES)
        .collect();
    let covers = core.covers(counted.iter().map(|r| r.item_id.as_str()));
    let tiles: Vec<Tile> = counted.iter().map(|row| kids_tile(row, &covers)).collect();
    HomeRow {
        row_id: KIDS_ROW_ID.into(),
        title: "Your shows and movies".into(),
        source: "Your list".into(),
        state: if tiles.is_empty() {
            RowState::Empty
        } else {
            RowState::Ready
        },
        tiles,
        ranked: false,
        list: None,
    }
}

pub(crate) fn kids_tile(row: &AllowedRow, covers: &Covers) -> Tile {
    Tile {
        id: row.item_id.clone(),
        kind: row.kind.clone(),
        name: row.name.clone(),
        poster: row.poster.clone(),
        background: None,
        logo: None,
        poster_shape: "poster".into(),
        release_info: None,
        progress: None,
        video_id: None,
        rating: None,
        ratings: Ratings::default(),
        blurb: None,
        own_shape: None,
        poster_fallback: None,
        rank: None,
        genre: None,
    }
    .rated_stored_cover(covers)
}

/// Whether a Continue Watching tile may show: the title passes the policy,
/// and for kids its video is one of the title's (a row that pairs an
/// allowed id with another title's video does not).
pub(crate) fn shows(policy: &Policy, kind: &str, id: &str, video: &str) -> bool {
    policy.allows(kind, id) && (!policy.kids() || Policy::belongs(id, video))
}

/// How many of the newest titles have their kept details read before the
/// first snapshot: the tiles on screen, without holding up the call for the
/// whole row (webOS reads through its one connection).
const FIRST_KEPT: usize = 6;

/// How often answers that trickle in redraw Continue Watching.
const DRAW_EVERY: Duration = Duration::from_millis(150);

/// What is known of a title beyond its library rows.
#[derive(Default)]
struct Known {
    meta: Option<MetaItem>,
    /// The kept meta is still fresh: the first look need not ask.
    fresh: bool,
    /// TMDB's frame, once it was asked for.
    frame: Option<Option<String>>,
}

#[derive(Clone, PartialEq, Eq, Hash)]
enum Job {
    Meta(TitleKey),
    Frame(TitleKey),
    /// Whether the video starts from what this device keeps.
    Here {
        item: String,
        video: String,
    },
}

enum Answer {
    Meta(Result<Box<MetaItem>, MetaMiss>),
    Frame(Option<String>),
    Here(bool),
}

async fn look_up(core: Core, job: Job) -> (Job, Answer) {
    let answer = match &job {
        Job::Meta((kind, id)) => {
            Answer::Meta(core.fetch_meta_or_miss(kind, id).await.map(Box::new))
        }
        Job::Frame((kind, id)) => Answer::Frame(core.tmdb_textless_backdrop(kind, id).await),
        Job::Here { item, video } => Answer::Here(kept_here(&core, item, video).await),
    };
    (job, answer)
}

/// Continue Watching as one Home holds it: unfinished videos plus Next Up
/// (the released episode after a finished one), newest activity first, from
/// the last library read and what is known of each title. Drawing it never
/// waits. For kids, titles off the list are left out before any meta is
/// asked for, and again when the tiles land (plans/m11-kids.md 4.2).
struct Continue {
    core: Core,
    rpdb: Option<String>,
    unfinished: Vec<ContinueItem>,
    finished: Vec<ContinueItem>,
    titles: HashMap<TitleKey, Known>,
    /// Item and video ids that start from this device.
    here: HashSet<(String, String)>,
}

impl Continue {
    fn new(core: &Core) -> Self {
        let mut shelf = Self {
            core: core.clone(),
            rpdb: None,
            unfinished: Vec::new(),
            finished: Vec::new(),
            titles: HashMap::new(),
            here: HashSet::new(),
        };
        shelf.read();
        shelf
    }

    // ponytail: runs the indexed queries on the async thread; each is a single
    // LIMIT 20 read, move to spawn_blocking if traces show it on the hot path.
    // A kids profile reads every played title and filters before taking 20, so
    // newer plays of titles off the list never crowd out allowed ones.
    fn read(&mut self) {
        let core = &self.core;
        // Incognito shows no Continue Watching row (plans/batch-10-incognito.md
        // 2.4); its resume points still work on the title.
        if core.incognito() {
            return;
        }
        let library = core.library();
        let policy = core.policy();
        // Read once: the tiles each read their kept IMDb id when drawn.
        self.rpdb = core.rpdb_key();
        let read = if policy.kids() {
            usize::MAX >> 1
        } else {
            ROW_TILES
        };
        // A kid's tile wears its allowlist entry's name and poster: a library
        // row (an import, a sync) may pair an allowed id with another title's.
        let entries: HashMap<String, AllowedRow> = if policy.kids() {
            library
                .allowed_list(core.profile())
                .map(|l| l.counted)
                .unwrap_or_default()
                .into_iter()
                .map(|r| (r.item_id.clone(), r))
                .collect()
        } else {
            HashMap::new()
        };
        self.unfinished = library
            .continue_watching(core.profile(), read)
            .unwrap_or_default()
            .into_iter()
            .filter(|item| shows(&policy, &item.kind, &item.item_id, &item.video_id))
            .take(ROW_TILES)
            .map(|mut item| {
                if let Some(entry) = entries.get(&item.item_id) {
                    item.name = entry.name.clone();
                    item.poster = entry.poster.clone();
                }
                item
            })
            .collect();
        self.finished = library
            .finished_series(core.profile(), read)
            .unwrap_or_default()
            .into_iter()
            .filter(|done| shows(&policy, &done.kind, &done.item_id, &done.video_id))
            .take(ROW_TILES)
            .collect();
    }

    /// The titles of the row not yet looked up, newest first.
    fn unknown(&self) -> Vec<TitleKey> {
        let mut items: Vec<&ContinueItem> = self.unfinished.iter().chain(&self.finished).collect();
        items.sort_by_key(|i| std::cmp::Reverse(i.updated_ms));
        let mut seen = HashSet::new();
        items
            .into_iter()
            .map(|i| (i.kind.clone(), i.item_id.clone()))
            .filter(|key| !self.titles.contains_key(key) && seen.insert(key.clone()))
            .collect()
    }

    fn keep(&mut self, found: Vec<KeptMeta>) {
        for (key, meta) in found {
            let known = self.titles.entry(key).or_default();
            if let Some((meta, fresh)) = meta {
                known.meta = Some(meta);
                known.fresh = fresh;
            }
        }
    }

    /// Kept details of the newest titles, at once (`FIRST_KEPT`).
    fn recall_newest(&mut self) {
        let mut titles = self.unknown();
        titles.truncate(FIRST_KEPT);
        self.keep(self.core.kept_metas(titles));
    }

    /// Kept details of every title new to the row, off the core's workers.
    async fn recall(&mut self) {
        let titles = self.unknown();
        if titles.is_empty() {
            return;
        }
        let core = self.core.clone();
        let found = mq_rt::spawn_blocking(move || core.kept_metas(titles)).await;
        self.keep(found.unwrap_or_default());
    }

    /// What to ask after a library read. The `first` look takes a fresh kept
    /// meta as the answer.
    fn wanted(&self, first: bool) -> Vec<Job> {
        let mut jobs = Vec::new();
        let mut seen = HashSet::new();
        for item in self.unfinished.iter().chain(&self.finished) {
            let key = (item.kind.clone(), item.item_id.clone());
            if !seen.insert(key.clone()) {
                continue;
            }
            let known = self.titles.get(&key);
            if !(first && known.is_some_and(|k| k.fresh)) {
                jobs.push(Job::Meta(key.clone()));
            }
            // A frame TMDB did not give is asked for again.
            if known.is_some_and(|k| k.frame == Some(None)) {
                jobs.push(Job::Frame(key));
            }
        }
        for item in self.unfinished.iter().filter(|i| i.duration_ms > 0) {
            jobs.push(Job::Here {
                item: item.item_id.clone(),
                video: item.video_id.clone(),
            });
        }
        jobs
    }

    fn learn(&mut self, job: Job, answer: Answer) {
        match (job, answer) {
            (Job::Meta(key), Answer::Meta(found)) => {
                let known = self.titles.entry(key).or_default();
                match found {
                    Ok(meta) => known.meta = Some(*meta),
                    Err(miss) if miss.gone => known.meta = None,
                    // A failure says nothing about the title: what was kept
                    // stands.
                    Err(_) => {}
                }
            }
            (Job::Frame(key), Answer::Frame(frame)) => {
                self.titles.entry(key).or_default().frame = Some(frame);
            }
            (Job::Here { item, video }, Answer::Here(here)) => {
                if here {
                    self.here.insert((item, video));
                } else {
                    self.here.remove(&(item, video));
                }
            }
            _ => {}
        }
    }

    /// Draws the row from what is held, and says which frames it is missing.
    /// Artwork is the episode's still, else the backdrop, and for a backdrop
    /// TMDB's textless frame where there is one: left empty until TMDB has
    /// answered, so the art never changes twice.
    fn draw(&self, rows: &Mutex<ObservableVector<HomeRow>>) -> Vec<Job> {
        let core = &self.core;
        if core.incognito() {
            return Vec::new();
        }
        let ids = self.unfinished.iter().chain(&self.finished);
        let covers = core.covers_with(self.rpdb.clone(), ids.map(|i| i.item_id.as_str()));
        let frames = core.tmdb_ready();
        let mut missing = Vec::new();
        let mut frame = |tile: &mut Tile, key: &TitleKey| {
            let metahub = tile
                .background
                .as_deref()
                .is_some_and(|b| b.starts_with(METAHUB_BACKDROPS));
            if !frames || !metahub || !tile.id.starts_with("tt") {
                return;
            }
            match self.titles.get(key).and_then(|k| k.frame.as_ref()) {
                Some(Some(url)) => tile.background = Some(card_backdrop(url)),
                Some(None) => {}
                None => {
                    tile.background = None;
                    missing.push(Job::Frame(key.clone()));
                }
            }
        };
        let meta = |key: &TitleKey| self.titles.get(key).and_then(|k| k.meta.as_ref());
        let mut items: Vec<(i64, Tile)> = Vec::new();
        for item in &self.unfinished {
            let key = (item.kind.clone(), item.item_id.clone());
            let here = self
                .here
                .contains(&(item.item_id.clone(), item.video_id.clone()));
            let mut tile = tile_from_continue(item.clone(), meta(&key), &covers);
            frame(&mut tile, &key);
            if here {
                let words = crate::views::playback::ON_DEVICE;
                tile.release_info = tile.release_info.map(|c| format!("{c} \u{b7} {words}"));
            }
            items.push((item.updated_ms, tile));
        }
        // A series or an anime (Kitsu's kind), read where its kind is.
        for done in &self.finished {
            let key = (done.kind.clone(), done.item_id.clone());
            let Some(meta) = meta(&key) else { continue };
            let Some(next) = next_after(meta, &done.video_id, || {
                crate::views::playback::seen_videos(core, &done.item_id)
            }) else {
                continue;
            };
            let mut tile = tile_for_next(meta, next, &covers);
            frame(&mut tile, &key);
            items.push((done.updated_ms, tile));
        }
        apply_continue(core, rows, items);
        missing
    }
}

/// A video in progress whose torrent starts from what this device keeps
/// says so after its caption: "S1:E3 · 12 min left · On this device"
/// (plans/player-polish.md 2b). With no engine running the data folder
/// answers, so a launch starts none for it.
async fn kept_here(core: &Core, item: &str, video: &str) -> bool {
    // With a streaming account the service may take the title, as a
    // Versions row says (round 2 N5): only the engine starts from here.
    #[cfg(feature = "torrent")]
    return core.debrid().is_none()
        && crate::views::playback::kept_start(core, item, video)
            .await
            .is_some();
    #[cfg(not(feature = "torrent"))]
    {
        let _ = (core, item, video);
        false
    }
}

/// Puts the newest tiles in the Continue Watching row, adding or removing
/// the row as needed. The policy is read again here: a title taken off a
/// kids list while its meta was on the way never comes back.
fn apply_continue(
    core: &Core,
    rows: &Mutex<ObservableVector<HomeRow>>,
    mut items: Vec<(i64, Tile)>,
) {
    let policy = core.policy();
    items.retain(|(_, t)| {
        let video = t.video_id.as_deref().unwrap_or(&t.id);
        shows(&policy, &t.kind, &t.id, video)
    });
    items.sort_by_key(|(at, _)| std::cmp::Reverse(*at));
    let tiles: Vec<Tile> = items.into_iter().take(ROW_TILES).map(|(_, t)| t).collect();
    let mut rows = lock(rows);
    let existing = find_row(&rows, CONTINUE_ROW_ID);
    match (existing, tiles.is_empty()) {
        (Some(index), true) => {
            rows.remove(index);
        }
        (Some(index), false) => {
            if rows[index].tiles != tiles {
                let mut row = rows[index].clone();
                row.tiles = tiles;
                rows.set(index, row);
            }
        }
        (None, false) => rows.push_front(HomeRow {
            row_id: CONTINUE_ROW_ID.into(),
            title: "Continue Watching".into(),
            source: "Library".into(),
            state: RowState::Ready,
            tiles,
            ranked: false,
            list: None,
        }),
        (None, true) => {}
    }
}

fn tile_for_next(meta: &mq_protocol::MetaItem, next: NextEpisode, covers: &Covers) -> Tile {
    let p = &meta.preview;
    Tile {
        id: p.id.clone(),
        kind: p.r#type.clone(),
        name: p.name.clone(),
        poster: p.poster.as_ref().map(|u| u.to_string()),
        background: next
            .thumbnail
            .clone()
            .or_else(|| p.background.as_ref().map(|u| card_backdrop(u.as_str()))),
        logo: p.logo.as_ref().map(|u| u.to_string()),
        poster_shape: "poster".into(),
        release_info: Some(format!("Next: S{}:E{}", next.season, next.episode)),
        progress: None,
        video_id: Some(next.video_id),
        rating: imdb_rating(p),
        ratings: Ratings::of(imdb_rating(p).as_deref()),
        blurb: None,
        own_shape: None,
        poster_fallback: None,
        rank: None,
        genre: None,
    }
    .rated_cover(covers)
}

/// The one caption every app shows under a Continue Watching tile:
/// "S2:E3 · 36 min left" for an episode, "36 min left" for a movie.
fn continue_caption(item: &ContinueItem) -> String {
    let left = if item.duration_ms > item.position_ms {
        let minutes = (item.duration_ms - item.position_ms + 59_999) / 60_000;
        format!("{minutes} min left")
    } else {
        "In progress".to_owned()
    };
    with_episode(&item.kind, &item.video_id, left)
}

/// "S2:E3 · <rest>" for an episode of a series, else `rest`.
pub(crate) fn with_episode(kind: &str, video_id: &str, rest: String) -> String {
    match episode_of(kind, video_id) {
        Some((s, e)) => format!("S{s}:E{e} \u{b7} {rest}"),
        None => rest,
    }
}

/// A series video id's season and episode (its last two `:` parts); none
/// for a film or an anime, whose ids carry no season.
pub(crate) fn episode_of(kind: &str, video_id: &str) -> Option<(u32, u32)> {
    let mut parts = video_id.rsplit(':');
    let episode = parts.next()?.parse::<u32>().ok()?;
    let season = parts.next()?.parse::<u32>().ok()?;
    (kind == "series").then_some((season, episode))
}

fn tile_from_continue(
    item: ContinueItem,
    meta: Option<&mq_protocol::MetaItem>,
    covers: &Covers,
) -> Tile {
    let progress = (item.duration_ms > 0)
        .then(|| (item.position_ms as f32 / item.duration_ms as f32).clamp(0.0, 1.0));
    let caption = continue_caption(&item);
    let still = meta
        .and_then(|m| m.videos.iter().find(|v| v.id == item.video_id))
        .and_then(|v| v.thumbnail.clone());
    let preview = meta.map(|m| &m.preview);
    Tile {
        id: item.item_id,
        kind: item.kind,
        name: item.name,
        // A stored RPDB cover never stands in for the addon's (`rated_stored_cover`).
        poster: item.poster.filter(|p| !p.starts_with(RPDB)).or_else(|| {
            preview
                .and_then(|p| p.poster.as_ref())
                .map(|u| u.to_string())
        }),
        background: still.or_else(|| {
            preview
                .and_then(|p| p.background.as_ref())
                .map(|u| card_backdrop(u.as_str()))
        }),
        logo: preview.and_then(|p| p.logo.as_ref()).map(|u| u.to_string()),
        poster_shape: "poster".into(),
        release_info: Some(caption),
        progress,
        video_id: Some(item.video_id),
        ratings: Ratings::of(preview.and_then(imdb_rating).as_deref()),
        rating: preview.and_then(imdb_rating),
        blurb: None,
        own_shape: None,
        poster_fallback: None,
        rank: None,
        genre: None,
    }
    .rated_cover(covers)
}

/// The IMDb rating an item's links give: a link of category `imdb` that
/// points at imdb.com. Anime Kitsu files Kitsu's own score under `imdb`
/// with a kitsu.io link, which is not IMDb's and never shows as it.
pub(crate) fn imdb_rating(p: &mq_protocol::MetaItemPreview) -> Option<String> {
    p.links
        .iter()
        .find(|l| l.category.eq_ignore_ascii_case("imdb") && is_imdb_host(&l.url))
        .map(|l| l.name.clone())
}

/// A link to imdb.com or one of its hosts (www, m).
fn is_imdb_host(url: &url::Url) -> bool {
    url.host_str()
        .is_some_and(|h| h == "imdb.com" || h.ends_with(".imdb.com"))
}

#[cfg(test)]
mod tests {
    use super::{catalog_title, episode_of, without_source, year_line};

    /// A series' last two id parts are its season and episode; a film and a
    /// Kitsu anime have none.
    #[test]
    fn only_a_series_video_has_an_episode() {
        assert_eq!(episode_of("series", "tt1:4:2"), Some((4, 2)));
        assert_eq!(episode_of("movie", "tt1"), None);
        assert_eq!(episode_of("anime", "kitsu:123:4"), None);
        assert_eq!(episode_of("series", "tt1"), None);
    }

    /// Review r2: a kept hero page takes its row's reason afresh, so a title
    /// that moved from #3 to #5 in a ranked catalog says #5, as its Top 10
    /// row does, and stays the same page.
    #[test]
    fn a_kept_page_takes_its_rows_reason_afresh() {
        use super::{HomeHeader, HomeRow, RowState, Tile, maybe_pick_hero};
        use eyeball::SharedObservable;
        use eyeball_im::ObservableVector;
        use std::sync::Mutex;
        let tile = |id: &str, backdrop: bool| Tile {
            id: id.into(),
            kind: "movie".into(),
            name: id.into(),
            poster: None,
            poster_fallback: None,
            rank: None,
            genre: None,
            background: backdrop.then(|| "https://example.org/backdrop.jpg".to_owned()),
            logo: None,
            poster_shape: "poster".into(),
            release_info: None,
            progress: None,
            video_id: None,
            rating: None,
            ratings: Default::default(),
            blurb: None,
            own_shape: None,
        };
        let row = |tiles: Vec<Tile>| HomeRow {
            row_id: "top".into(),
            title: "Top 10 Movies".into(),
            source: String::new(),
            state: RowState::Ready,
            tiles,
            ranked: true,
            list: Some("Popular Movies".into()),
        };
        let rows = Mutex::new(ObservableVector::new());
        rows.lock().unwrap().push_back(row(vec![
            tile("a", false),
            tile("b", false),
            tile("c", true),
        ]));
        let header = SharedObservable::new(HomeHeader::default());
        maybe_pick_hero(&rows, &header);
        assert_eq!(header.get().heroes[0].reason, "#3 in Popular Movies");
        rows.lock().unwrap().set(
            0,
            row(vec![
                tile("a", false),
                tile("b", false),
                tile("d", false),
                tile("e", false),
                tile("c", true),
            ]),
        );
        maybe_pick_hero(&rows, &header);
        let heroes = header.get().heroes;
        assert_eq!(
            (heroes[0].tile.id.as_str(), heroes[0].reason.as_str()),
            ("c", "#5 in Popular Movies")
        );
    }

    /// Tiles get images at least as wide as they are drawn and no wider than
    /// that needs: a TMDB poster at w500, a Continue Watching card a TMDB
    /// backdrop at w780; any other link stays.
    #[test]
    fn tiles_get_images_at_their_size() {
        use super::{card_backdrop, tile_poster};
        let tmdb = "https://image.tmdb.org/t/p";
        for size in ["original", "w780"] {
            assert_eq!(
                tile_poster(&format!("{tmdb}/{size}/a.jpg")),
                format!("{tmdb}/w500/a.jpg")
            );
        }
        for kept in [
            format!("{tmdb}/w185/a.jpg"),
            format!("{tmdb}/w342/a.jpg"),
            format!("{tmdb}/w500/a.jpg"),
            "https://images.metahub.space/poster/small/tt1/img".to_owned(),
            "https://image.tmdb.org.evil.example/t/p/original/a.jpg".to_owned(),
        ] {
            assert_eq!(tile_poster(&kept), kept);
        }
        let bg = "https://images.metahub.space/background";
        for size in ["original", "w1280"] {
            assert_eq!(
                card_backdrop(&format!("{tmdb}/{size}/b.jpg")),
                format!("{tmdb}/w780/b.jpg")
            );
        }
        for kept in [
            format!("{bg}/medium/tt1/img"),
            format!("{tmdb}/w780/b.jpg"),
            "https://episodes.metahub.space/tt1/1/1/w780.jpg".to_owned(),
            "https://images.metahub.space/poster/medium/tt1/img".to_owned(),
        ] {
            assert_eq!(card_backdrop(&kept), kept);
        }
    }

    /// Core backlog C37: the year line never carries a dash.
    #[test]
    fn the_year_line_has_no_dash() {
        let line = |raw: &str| year_line(Some(raw));
        assert_eq!(line("2023\u{2013}").as_deref(), Some("Since 2023"));
        assert_eq!(line("2023-").as_deref(), Some("Since 2023"));
        assert_eq!(line("2008\u{2013}2020").as_deref(), Some("2008 to 2020"));
        assert_eq!(line("2008-2020").as_deref(), Some("2008 to 2020"));
        assert_eq!(line("2008 \u{2014} 2020").as_deref(), Some("2008 to 2020"));
        assert_eq!(line("2020-2020").as_deref(), Some("2020"));
        assert_eq!(line("2019").as_deref(), Some("2019"));
        assert_eq!(line("TBA").as_deref(), Some("TBA"));
        // A date is no range: it passes as the addon wrote it.
        assert_eq!(line("2019-05-01").as_deref(), Some("2019-05-01"));
        assert_eq!(line("  "), None);
        assert_eq!(year_line(None), None);
    }

    /// C37: a catalog tile (Home, Discover and Search make theirs here)
    /// carries the year line.
    #[test]
    fn a_tile_carries_the_year_line() {
        let body = br#"{"metas":[{"id":"tt3581920","type":"series","name":"The Last of Us","releaseInfo":"2023\u2013"}]}"#;
        let mq_protocol::ResourceResponse::Metas { metas } =
            mq_protocol::decode_catalog(body).unwrap()
        else {
            panic!("metas");
        };
        let tile =
            super::tile_from_preview(metas.into_iter().next().unwrap(), &super::Covers::default());
        assert_eq!(tile.release_info.as_deref(), Some("Since 2023"));
    }

    /// Anime Kitsu writes Kitsu's own score as an `imdb` link to kitsu.io
    /// (Attack on Titan "8.4", where IMDb says 9.1): no tile shows it as
    /// IMDb's. Cinemeta's link to imdb.com still counts.
    #[test]
    fn only_a_link_to_imdb_com_is_an_imdb_score() {
        let body = br#"{"metas":[
            {"id":"kitsu:7442","type":"series","name":"Attack on Titan","imdbRating":"8.4",
             "links":[{"name":"8.4","category":"imdb","url":"https://kitsu.io/anime/attack-on-titan"}]},
            {"id":"tt2560140","type":"series","name":"Attack on Titan",
             "links":[{"name":"9.1","category":"imdb","url":"https://imdb.com/title/tt2560140"}]},
            {"id":"tt0903747","type":"series","name":"Breaking Bad",
             "links":[{"name":"9.5","category":"imdb","url":"https://www.imdb.com/title/tt0903747/"}]}
        ]}"#;
        let mq_protocol::ResourceResponse::Metas { metas } =
            mq_protocol::decode_catalog(body).unwrap()
        else {
            panic!("metas");
        };
        let tiles: Vec<_> = metas
            .into_iter()
            .map(|m| super::tile_from_preview(m, &super::Covers::default()))
            .collect();
        assert_eq!(tiles[0].rating, None);
        assert_eq!(tiles[0].ratings.imdb, None);
        assert_eq!(tiles[1].ratings.imdb.as_deref(), Some("9.1"));
        assert_eq!(tiles[2].ratings.imdb.as_deref(), Some("9.5"));
    }

    #[test]
    fn imdb_hosts_and_their_lookalikes() {
        let host = |u: &str| super::is_imdb_host(&url::Url::parse(u).unwrap());
        for ok in [
            "https://imdb.com/title/tt1",
            "https://www.imdb.com/title/tt1/",
            "http://m.imdb.com/title/tt1",
        ] {
            assert!(host(ok), "{ok}");
        }
        for not in [
            "https://imdb.com.evil.net/title/tt1",
            "https://evilimdb.com/title/tt1",
            "https://imdb.com@evil.net/title/tt1",
            "https://kitsu.io/anime/x",
            "stremio:///detail/movie/tt1",
            "data:text/plain,imdb.com",
        ] {
            assert!(!host(not), "{not}");
        }
    }

    #[test]
    fn a_row_title_names_the_catalog_and_its_kind() {
        assert_eq!(
            catalog_title("Popular", "movie", "Cinemeta"),
            "Popular Movies"
        );
        assert_eq!(catalog_title("Top", "series", "Cinemeta"), "Top Series");
    }

    #[test]
    fn streaming_catalogs_rows_read_as_their_services() {
        let d = crate::defaults::list()
            .iter()
            .find(|d| d.key == "streamingcatalogs")
            .unwrap();
        let titles: Vec<String> = d
            .manifest
            .catalogs
            .iter()
            .map(|c| catalog_title(c.name.as_deref().unwrap(), &c.r#type, &d.manifest.name))
            .collect();
        assert_eq!(
            titles,
            [
                "Netflix Movies",
                "Netflix Series",
                "HBO Max Movies",
                "HBO Max Series",
                "Disney+ Movies",
                "Disney+ Series",
                "Prime Video Movies",
                "Prime Video Series",
                "Apple TV+ Movies",
                "Apple TV+ Series",
                "Paramount+ Movies",
                "Paramount+ Series",
                "Peacock Movies",
                "Peacock Series",
                "Hulu Movies",
                "Hulu Series",
                "Crunchyroll Movies",
                "Crunchyroll Series",
                "Mubi Movies"
            ]
        );
    }

    /// A type Marquee does not know is never shown as is: no Home title
    /// adds it, and its label is the neutral one.
    #[test]
    fn a_type_marquee_does_not_know_is_never_shown() {
        assert_eq!(catalog_title("Top picks", "trakt", "Lists"), "Top picks");
        assert_eq!(catalog_title("Top", "podcasts", "Pod"), "Top");
        assert_eq!(super::kind_label("trakt"), None);
        assert_eq!(super::type_label("trakt"), "Other");
        assert_eq!(super::type_label("series"), "Series");
    }

    /// The owner, 2026-10-22: a poster of an IMDb title is RPDB's cover with
    /// the ratings band, the addon's poster kept as its fallback; any other
    /// tile keeps the addon's poster.
    #[test]
    fn an_imdb_poster_is_rpdbs_cover_with_the_addons_as_fallback() {
        let bare = |id: &str, shape: &str, poster: Option<&str>| super::Tile {
            id: id.into(),
            kind: "movie".into(),
            name: "x".into(),
            poster: poster.map(str::to_owned),
            poster_fallback: None,
            rank: None,
            genre: None,
            background: None,
            logo: None,
            poster_shape: shape.into(),
            release_info: None,
            progress: None,
            video_id: None,
            rating: None,
            ratings: Default::default(),
            blurb: None,
            own_shape: None,
        };
        let covers =
            |rpdb: Option<&str>| super::Covers::with(rpdb, &[("kitsu:50016", "tt12590266")]);
        let keyed = |id: &str, shape: &str, poster: Option<&str>, rpdb: Option<&str>| {
            bare(id, shape, poster).rated_cover(&covers(rpdb))
        };
        let tile = |id: &str, shape: &str, poster: Option<&str>| {
            keyed(id, shape, poster, Some("t0-free-rpdb"))
        };
        let own = "https://images.metahub.space/poster/small/tt0111161/img";
        let cover = tile("tt0111161", "poster", Some(own));
        assert_eq!(
            cover.poster.as_deref(),
            Some(
                "https://api.ratingposterdb.com/t0-free-rpdb/imdb/poster-default/tt0111161.jpg?fallback=true"
            )
        );
        assert_eq!(cover.poster_fallback.as_deref(), Some(own));
        // An IMDb title with no poster of its own still gets the cover.
        assert!(tile("tt1", "poster", None).poster.is_some());
        // Whatever the addon's shape, an IMDb title's cover is RPDB's 2:3.
        let wide = tile("tt0111161", "landscape", Some(own));
        assert_eq!(wide.poster, cover.poster);
        assert_eq!(wide.poster_shape, "poster");
        assert_eq!(wide.poster_fallback.as_deref(), Some(own));
        // An anime its addon gave an IMDb id: that id's cover.
        let anime = tile("kitsu:50016", "poster", Some(own));
        assert_eq!(
            anime.poster.as_deref(),
            Some(
                "https://api.ratingposterdb.com/t0-free-rpdb/imdb/poster-default/tt12590266.jpg?fallback=true"
            )
        );
        assert_eq!(anime.poster_fallback.as_deref(), Some(own));
        // No IMDb id at all: the addon's poster and shape, no fallback.
        for (id, shape) in [
            ("kitsu:1", "poster"),
            ("kitsu:2", "landscape"),
            ("tt", "poster"),
        ] {
            let t = tile(id, shape, Some(own));
            assert_eq!(
                (
                    t.poster.as_deref(),
                    t.poster_fallback,
                    t.poster_shape.as_str()
                ),
                (Some(own), None, shape),
                "{id} {shape}"
            );
        }
        // A cover sent back (playback's `poster`) is no fallback.
        let back = tile("tt0111161", "poster", cover.poster.as_deref());
        assert_eq!(back.poster, cover.poster);
        assert_eq!(back.poster_fallback, None);
        // With no key, a catalog tile keeps an RPDB poster its addon serves
        // itself (review 2026-10-23); a tile from a stored row drops one, so
        // the band never outlives the key.
        let served = keyed("tt0111161", "poster", cover.poster.as_deref(), None);
        assert_eq!(served.poster, cover.poster);
        let stored =
            bare("tt0111161", "poster", cover.poster.as_deref()).rated_stored_cover(&covers(None));
        assert_eq!((stored.poster, stored.poster_fallback), (None, None));
        let stored = bare("tt0111161", "poster", cover.poster.as_deref())
            .rated_stored_cover(&covers(Some("t0-free-rpdb")));
        assert_eq!(
            (stored.poster, stored.poster_fallback),
            (cover.poster.clone(), None)
        );
        let own_stored = bare("kitsu:13874", "poster", Some(own)).rated_stored_cover(&covers(None));
        assert_eq!(own_stored.poster.as_deref(), Some(own));
        // The key is the addon's: a paid one goes into the link as given.
        let paid = keyed("tt0111161", "poster", Some(own), Some("t1-abc_9"));
        assert!(
            paid.poster
                .unwrap()
                .contains("/t1-abc_9/imdb/poster-default/")
        );
        // No key (the Rotten Tomatoes addon off, removed or keyless): the
        // addon's poster and shape.
        let plain = keyed("tt0111161", "landscape", Some(own), None);
        assert_eq!(
            (
                plain.poster.as_deref(),
                plain.poster_fallback,
                plain.poster_shape.as_str()
            ),
            (Some(own), None, "landscape")
        );
    }

    #[test]
    fn a_catalog_that_names_its_addon_does_not_say_it_twice() {
        // Trakt Tv's catalogs are "trakt - Popular movies" of the custom type "trakt" (the Fire TV walk's
        // "#1 IN TRAKT - POPULAR MOVIES TRAKT ON TRAKT TV").
        let title = catalog_title("trakt - Popular movies", "trakt", "Trakt Tv");
        assert_eq!(title, "Popular movies");
        assert_eq!(
            catalog_title("Trakt: Trending", "movie", "Trakt Tv"),
            "Trending Movies"
        );
        // Game Cinema's catalogs (community.json) part the addon from the name with an em dash.
        let title = catalog_title("Game Cinema \u{2014} New This Week", "movie", "Game Cinema");
        assert_eq!(title, "New This Week Movies");
        assert_eq!(
            catalog_title("Game Cinema \u{2014} Most Watched", "movie", "Game Cinema"),
            "Most Watched Movies"
        );
        assert_eq!(
            catalog_title("Game Cinema \u{2014} Series", "series", "Game Cinema"),
            "Series"
        );
        assert_eq!(
            catalog_title("Trakt \u{2013} Trending", "movie", "Trakt Tv"),
            "Trending Movies"
        );
        // The addon's full name, generic words and all, goes before its own words do.
        assert_eq!(
            catalog_title("Trakt Tv - Popular", "movie", "Trakt Tv"),
            "Popular Movies"
        );
    }

    #[test]
    fn a_kind_the_name_says_in_the_singular_is_not_added() {
        assert_eq!(
            catalog_title("Random Movie", "movie", "Random Movie"),
            "Random Movie"
        );
        assert_eq!(
            catalog_title("Top Series", "series", "Cinemeta"),
            "Top Series"
        );
        // A known kind is said even when the addon's name holds it.
        assert_eq!(
            catalog_title("Year", "movie", "The Movie Database Addon"),
            "Year Movies"
        );
    }

    /// No addon's mark on a row (QA round 1, Q1 rows 13, 14 and 24, Q4
    /// rows 4 to 6): one of its words at the start, its initials before a
    /// separator, and a kind the name already says in other words.
    #[test]
    fn a_row_title_carries_no_addon_mark() {
        assert_eq!(
            catalog_title("Kitsu Trending", "anime", "Anime Kitsu"),
            "Trending Anime"
        );
        assert_eq!(
            catalog_title("Kitsu Top Airing", "anime", "Anime Kitsu"),
            "Top Airing Anime"
        );
        assert_eq!(
            catalog_title("RT: Certified Fresh", "movie", "Rotten Tomatoes"),
            "Certified Fresh Movies"
        );
        assert_eq!(
            catalog_title("RT: Fresh TV Shows", "series", "Rotten Tomatoes"),
            "Fresh TV Shows"
        );
        // What is left must say more than a kind, and initials need their separator.
        assert_eq!(
            catalog_title("Kitsu Anime", "anime", "Anime Kitsu"),
            "Kitsu Anime"
        );
        assert_eq!(
            catalog_title("Un Certain Regard", "movie", "Up Next"),
            "Un Certain Regard Movies"
        );
        // A catalog named as its addon keeps the whole name, never a cut one.
        assert_eq!(
            catalog_title("Rotten Tomatoes", "movie", "Rotten Tomatoes"),
            "Rotten Tomatoes Movies"
        );
        assert_eq!(
            catalog_title("Journey Shelf", "movie", "Journey Shelf"),
            "Journey Shelf Movies"
        );
        // Every default addon's catalog Home can show: no addon name and no initials mark (a search-only
        // catalog named just "Kitsu" stays "Kitsu Anime", as "Trakt" does).
        for d in crate::defaults::list() {
            let own = super::source_words(&d.manifest.name);
            for c in d
                .manifest
                .catalogs
                .iter()
                .filter(|c| c.default_required_extra().is_some())
            {
                let title = catalog_title(
                    c.name.as_deref().unwrap_or(&c.id),
                    &c.r#type,
                    &d.manifest.name,
                );
                let first = super::words(&title).into_iter().next().unwrap_or_default();
                assert!(!own.contains(&first), "{}: {title}", d.manifest.name);
                assert!(!title.contains(": "), "{}: {title}", d.manifest.name);
            }
        }
    }

    #[test]
    fn every_fixture_catalog_keeps_its_first_word() {
        // The 160 catalogs of the addon catalog fixtures: a name that starts with a word keeps one at its start.
        for f in ["official", "community"] {
            let path = format!(
                "{}/tests/fixtures/addon_catalog/{f}.json",
                env!("CARGO_MANIFEST_DIR")
            );
            let doc: serde_json::Value =
                serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
            for addon in doc["addons"].as_array().unwrap() {
                let source = addon["manifest"]["name"].as_str().unwrap();
                for c in addon["manifest"]["catalogs"]
                    .as_array()
                    .into_iter()
                    .flatten()
                {
                    let kind = c["type"].as_str().unwrap();
                    let name = c["name"]
                        .as_str()
                        .unwrap_or_else(|| c["id"].as_str().unwrap());
                    for title in [
                        catalog_title(name, kind, source),
                        without_source(name, source),
                    ] {
                        assert!(
                            !name.starts_with(char::is_alphanumeric)
                                || title.starts_with(char::is_alphanumeric),
                            "{source}: {name:?} became {title:?}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn a_name_that_goes_on_past_the_addon_without_a_word_stays_whole() {
        assert_eq!(
            catalog_title("Trakt's Picks", "movie", "Trakt Tv"),
            "Trakt's Picks Movies"
        );
        assert_eq!(
            catalog_title("Trakt.tv Popular", "movie", "Trakt Tv"),
            "Trakt.tv Popular Movies"
        );
        assert_eq!(
            catalog_title("Trakt - ...", "movie", "Trakt Tv"),
            "Trakt - ... Movies"
        );
        // Not only ASCII: the addon's name in other capitals.
        assert_eq!(
            catalog_title(
                "\u{041a}\u{0418}\u{041d}\u{041e} - \u{041d}\u{043e}\u{0432}\u{0438}\u{043d}\u{043a}\u{0438}",
                "movie",
                "\u{041a}\u{0438}\u{043d}\u{043e}"
            ),
            "\u{041d}\u{043e}\u{0432}\u{0438}\u{043d}\u{043a}\u{0438} Movies"
        );
    }

    #[test]
    fn a_name_that_is_only_the_addon_or_shares_a_prefix_stays() {
        assert_eq!(catalog_title("Trakt", "movie", "Trakt Tv"), "Trakt Movies");
        assert_eq!(
            catalog_title("Traktor hits", "movie", "Trakt Tv"),
            "Traktor hits Movies"
        );
        assert_eq!(catalog_title("Top", "movie", "TV"), "Top Movies");
    }
}
