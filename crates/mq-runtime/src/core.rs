use crate::defaults::{self, DefaultAddonInfo, DefaultAddons, DefaultChoice, DefaultInstalled};
use mq_addons::{
    AddonClient, AddonError, CacheControl, CacheStore, InstalledAddon, ResponseCache,
    StoredResponse,
};
use mq_http::{ClientConfig, HttpClient};
use mq_library::{
    AddonRow, DEFAULTS_ERA, Hlc, HlcClock, Library, OWNER, OWNER_NAME, Policy, Table,
};
use mq_protocol::{Manifest, MetaItem, ResourcePath, ResourceResponse, decode_meta};
use mq_server::StreamServer;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering::SeqCst;
use std::sync::{Arc, Weak};
use std::time::Duration;
use tokio::sync::{Mutex, OnceCell, OwnedMutexGuard};

const META_TIMEOUT: Duration = Duration::from_secs(10);

/// Why a series has no TVDB ids (`Core::episode_tvdb_ids`), with the words.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TvdbMiss {
    /// Every meta addon answered that it has no such title (404, 410, or
    /// an answer without a meta).
    Unknown(String),
    /// None gave them now: an addon failed, or answered without TVDB ids.
    Unavailable(String),
    /// No addon answered at all: each one asked could not be reached or
    /// did not answer in time (the device may be offline).
    Unreached(String),
}

/// A title as addons are asked about it: its kind and id.
pub(crate) type TitleKey = (String, String);

/// A title's kept details and whether they are still fresh (`Core::kept_metas`).
pub(crate) type KeptMeta = (TitleKey, Option<(MetaItem, bool)>);

/// Why no addon gave a title's details (`Core::fetch_meta_or_miss`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct MetaMiss {
    /// In a sentence the title page shows as is.
    pub reason: String,
    /// No addon answered at all, as with `TvdbMiss::Unreached`.
    pub unreached: bool,
    /// Every addon that could know the title said it has no details, so
    /// details kept from earlier no longer stand.
    pub gone: bool,
}

#[derive(Debug, thiserror::Error)]
pub enum CoreError {
    #[error(transparent)]
    Library(#[from] mq_library::LibraryError),
    #[error(transparent)]
    Http(#[from] mq_http::HttpError),
    #[error(transparent)]
    Addon(#[from] mq_addons::AddonError),
    #[error(transparent)]
    Io(#[from] std::io::Error),
    #[error("addon is not installed: {0}")]
    NotInstalled(String),
    #[error("invalid setting: {0}")]
    BadPrefs(String),
    #[error("stored manifest is invalid: {0}")]
    BadManifest(String),
    #[error("torrent engine: {0}")]
    Torrent(String),
    #[error("debrid: {0}")]
    Debrid(String),
    #[error("Trakt is not set up in this build")]
    TraktNotConfigured,
    #[error("Trakt: {0}")]
    Trakt(String),
    /// `installDefaults` refused: an unknown key, or a kids profile (it
    /// reads the owner's addons).
    #[error("default addons: {0}")]
    Defaults(String),
    /// A title-level watched mark sent before the title's meta is in: the
    /// core cannot tell its episodes yet. Send it again once the header is
    /// `ready`.
    #[error("the title has not loaded yet")]
    NotLoaded,
    /// A Library add or removal on a kids profile: its Library is the list
    /// the owner keeps (plans/m11-kids.md), never written from a session.
    #[error("a kids profile's Library is its list")]
    KidsLibrary,
    /// An offline download op refused: a kids profile, a title whose
    /// episodes cannot be read, a scope that names none.
    #[error("{0}")]
    Plugins(String),
    #[error("downloads: {0}")]
    Downloads(String),
}

impl CoreError {
    /// The failure's kind as the apps word it (a bridge reply's `kind`):
    /// `said` when the text is already a sentence for the screen, else the
    /// words in apps/shared/error-words.json stand for it.
    pub fn failure_kind(&self) -> &'static str {
        match self {
            // A JSON answer at an addon link that is not a manifest (QA r1
            // Q6 row 13).
            CoreError::Addon(AddonError::Http(mq_http::HttpError::Decode(_))) => "notAddon",
            CoreError::Http(e) | CoreError::Addon(AddonError::Http(e)) => e.failure_kind(),
            CoreError::Addon(AddonError::TimedOut) => "timeout",
            CoreError::Addon(AddonError::InvalidTransportUrl(why))
                if *why == mq_addons::NOT_A_WEB_ADDRESS =>
            {
                "invalidUrl"
            }
            // A web address, most often the addon's home page, that is not
            // its manifest link (QA r1 Q6 row 12).
            CoreError::Addon(AddonError::InvalidTransportUrl(_)) => "notAddonLink",
            CoreError::Addon(AddonError::LegacyTransport) | CoreError::BadManifest(_) => {
                "unreadable"
            }
            CoreError::Plugins(_) | CoreError::Trakt(_) => "said",
            _ => "failed",
        }
    }
}

#[derive(Debug, Clone)]
pub struct CoreConfig {
    pub data_dir: PathBuf,
    /// The profile to open on first run, when this device has never switched
    /// and the profile exists; otherwise the owner. Never created.
    pub profile_id: String,
    /// Sync needs every device to have its own id. Apps pass one kept in the
    /// keystore with this-device-only access, so a restored backup on a new
    /// phone does not share it; 0 means a random id stored in the data dir
    /// (the CLI and tests).
    pub device_id: u64,
    /// webOS: the service's write probe failed, so the library lives in
    /// memory and the account restores from the relay, as on a new device
    /// (plans/webos.md 3.3).
    #[cfg(target_arch = "wasm32")]
    pub memory_only: bool,
}

/// A handle on the device's runtime for one profile. Cheap to clone; every
/// view holds one. Handles for other profiles (`for_profile`) share the
/// whole runtime.
#[derive(Clone)]
pub struct Core {
    inner: Arc<Inner>,
    /// The profile this handle reads and writes.
    profile: Arc<str>,
    /// Incognito: the scope `library` and `addons` answer with
    /// (plans/batch-10-incognito.md 2.3).
    scope: Option<Arc<crate::incognito::Scope>>,
}

/// A `Core` that does not keep the runtime alive: background work holds
/// one and ends once every handle is gone, or once its Incognito ended.
#[derive(Clone)]
pub(crate) struct WeakCore {
    inner: Weak<Inner>,
    scope: Option<Weak<crate::incognito::Scope>>,
    profile: Arc<str>,
}

impl WeakCore {
    pub(crate) fn upgrade(&self) -> Option<Core> {
        let scope = match &self.scope {
            Some(scope) => Some(scope.upgrade().filter(|s| !s.ended.load(SeqCst))?),
            None => None,
        };
        Some(Core {
            inner: self.inner.upgrade()?,
            profile: self.profile.clone(),
            scope,
        })
    }
}

/// Everything device-wide: the device's state, one stream server, torrent
/// engine, addon cache, skip cache and debrid resolver, whichever profile is
/// in use.
struct Inner {
    device: Arc<Device>,
    http: HttpClient,
    addons: AddonClient,
    server: OnceCell<Arc<StreamServer>>,
    /// Torrent data and DHT state (full builds start the engine on first use).
    torrent_dir: PathBuf,
    /// The torrents Incognito created in this run, by hash, for their
    /// removal (plans/batch-10-incognito.md 2.5).
    #[cfg(feature = "torrent")]
    incognito_handles: std::sync::Mutex<HashMap<String, mq_engine::TorrentHandle>>,
    #[cfg(feature = "torrent")]
    engine: OnceCell<mq_engine::Engine>,
    /// The one torrent idle moments prepare (plans/idle-prefetch.md 2.2).
    #[cfg(feature = "torrent")]
    prepare: crate::prepare::Lane,
    debrid: Arc<crate::debrid::Accounts>,
    /// Skip segment lookups and their session cache.
    segments: crate::segments::Finder,
    /// Tests: the free space read instead of the disk's.
    free_bytes: std::sync::Mutex<Option<u64>>,
    /// A sync round of this run has pulled (`give_new_defaults` waits for it
    /// in a sync account).
    pulled: std::sync::atomic::AtomicBool,
    /// Tests: live seeders answered instead of the trackers'.
    live_seeders: std::sync::Mutex<Option<FakeSeeders>>,
    /// Walk builds: the window override (plans/streaming-window.md 4).
    #[cfg_attr(not(feature = "torrent"), allow(dead_code))]
    walk: Option<Walk>,
    /// TurkceAltyazi.org, read on this device: its caches and its one
    /// request at a time.
    turkcealtyazi: std::sync::OnceLock<Arc<mq_turkcealtyazi::Site>>,
    /// The Internet Archive source: its fetch state and the items read.
    archive: std::sync::OnceLock<crate::archive::Archive>,
    /// Nuvio plugins: the call pool, answers kept, the defaults.
    plugins: std::sync::OnceLock<crate::plugins::Plugins>,
    /// Each genre's art for the genre grids, by catalog and genre (core
    /// backlog C43), with when it was looked up.
    genre_art: std::sync::Mutex<HashMap<String, crate::views::genres::Looked>>,
    /// The ids each profile zapped lately (plans/zap.md 1.1).
    zapped: crate::zap::Zapped,
    /// Each profile's enabled addons as `installed_addons` read them, with
    /// the library versions of the addons and access tables they were read at.
    addon_lists: std::sync::Mutex<HashMap<String, KeptAddons>>,
    /// Playbacks open now (`Core::playing`), whichever profile.
    plays: tokio::sync::watch::Sender<usize>,
    /// Offline downloads' files (plans/offline-downloads.md 4.2).
    downloads_dir: PathBuf,
    downloads: std::sync::OnceLock<Arc<crate::downloads::Downloads>>,
    /// The error reports' drain and uploader runs for this open
    /// (plans/error-reports.md 5.2), started by the app's `reportContext`.
    reports_started: std::sync::atomic::AtomicBool,
    /// The loading deck's facts and its test hook (plans/loading-deck-build.md 5).
    deck: crate::deck::Deck,
}

/// What is one per data directory however often it is opened: the library
/// (its rows and change notifications), the clock, the sync gate and the PIN
/// throttle. Two opens with their own would count PIN tries apart and miss
/// each other's deletions. Services bound to an async runtime (the stream
/// server, the torrent engine) stay with each open.
struct Device {
    library: Arc<Library>,
    clock: HlcClock,
    /// One sync or roster operation at a time, across every session.
    sync_gate: Arc<Mutex<()>>,
    /// PIN attempts, one throttle for every session and profile.
    pins: std::sync::Mutex<crate::profiles::Throttle>,
    /// Trakt connections, sessions and rounds, started on first use.
    trakt: std::sync::OnceLock<Arc<crate::trakt::Trakt>>,
    /// Incognito scopes alive on this device (`ping`'s `liveScopes`); each
    /// scope holds it, so a scope dropped without its end still counts down.
    live_scopes: Arc<std::sync::atomic::AtomicUsize>,
    /// An Incognito end no session has shown yet (plans/batch-10-incognito.md
    /// 5.4); sessions started behind a scope watch it.
    ended_unseen: tokio::sync::watch::Sender<bool>,
    /// Where scopes live: `<data_dir>/incognito`.
    incognito_dir: PathBuf,
    /// A pass loop over Incognito's torrent lines runs.
    sweeping: std::sync::atomic::AtomicBool,
    /// A throwaway core's TMDB is off until a test points it at its fake
    /// (`set_tmdb_host`): a build with the token baked in never asks the
    /// real service. Kept here, not in Trakt's state, so pinning it does not
    /// start Trakt.
    no_tmdb: std::sync::atomic::AtomicBool,
}

/// Devices open in this process, by canonical data directory.
static OPEN: std::sync::Mutex<Vec<(PathBuf, Weak<Device>)>> = std::sync::Mutex::new(Vec::new());

/// A profile's parsed addon list, with the addons and access table
/// versions it was read at (`Core::installed_addons`).
type KeptAddons = ((u64, u64), Vec<InstalledAddon>);

/// An open playback, counted in `Core::plays` while it lives.
pub(crate) struct Playing(tokio::sync::watch::Sender<usize>);

impl Drop for Playing {
    fn drop(&mut self) {
        self.0.send_modify(|n| *n -= 1);
    }
}

fn meta_path(kind: &str, id: &str) -> ResourcePath {
    ResourcePath {
        resource: "meta".into(),
        r#type: kind.to_owned(),
        id: id.to_owned(),
        extra: vec![],
    }
}

/// The details in a meta answer for title `id` of `kind`, or why there are
/// none. A kids profile takes only that very title, with its own videos.
fn usable_meta(body: &[u8], kind: &str, id: &str, kids: bool) -> Result<MetaItem, &'static str> {
    match decode_meta(body) {
        Ok(ResourceResponse::Meta { meta })
            if kids && (meta.preview.id != id || meta.preview.r#type != kind) =>
        {
            Err("Details came back for another title")
        }
        // A meta with no name is no details: the title page would show a
        // nameless page, and Versions and the player could not ask for it
        // (QA r1 Q5 rows 36, 37). The next addon may know it.
        Ok(ResourceResponse::Meta { meta }) if meta.preview.name.trim().is_empty() => {
            Err(NO_DETAILS)
        }
        Ok(ResourceResponse::Meta { mut meta }) => {
            if kids {
                meta.videos.retain(|v| Policy::belongs(id, &v.id));
            }
            Ok(meta)
        }
        Ok(_) => Err(NO_DETAILS),
        Err(e) => {
            tracing::debug!("unreadable details: {e}");
            Err(UNREADABLE)
        }
    }
}

/// `Core::kept_meta_reads`.
static KEPT_META_READS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// `Core::meta_reads`.
static META_READS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

impl Device {
    fn new(
        library: Library,
        device_id: u64,
        incognito_dir: PathBuf,
    ) -> Result<Arc<Self>, CoreError> {
        let device_id = match device_id {
            0 => stored_device_id(&library)?,
            id => id,
        };
        let clock = HlcClock::new(device_id);
        if let Some(newest) = library.newest_hlc()?.as_deref().and_then(Hlc::decode) {
            // Never below what this library holds; the clock's own ceiling
            // bounds a row stamped by a lying relay.
            clock.observe(newest, clock.wall_now());
        }
        // A library from before default addons (its owner is there): its
        // profiles get the card for new addons, never the first-run step.
        if library.device_value(DEFAULTS_ERA)?.is_none() {
            let era = if library.profile(OWNER)?.is_some() {
                "legacy"
            } else {
                "fresh"
            };
            library.set_device_value(DEFAULTS_ERA, era)?;
        }
        // The owner, with the lowest hlc: what another device synced wins.
        library.ensure_profile(OWNER, OWNER_NAME, &Hlc::zero(device_id).encode())?;
        Ok(Arc::new(Self {
            library: Arc::new(library),
            clock,
            sync_gate: Arc::default(),
            pins: std::sync::Mutex::new(crate::profiles::Throttle::new(mq_rt::StdInstant::now())),
            trakt: std::sync::OnceLock::new(),
            live_scopes: Arc::default(),
            ended_unseen: tokio::sync::watch::Sender::new(false),
            incognito_dir,
            sweeping: std::sync::atomic::AtomicBool::new(false),
            no_tmdb: std::sync::atomic::AtomicBool::new(false),
        }))
    }

    /// The device over `data_dir`, shared with every open handle on it.
    fn open(config: &CoreConfig) -> Result<Arc<Self>, CoreError> {
        #[cfg(not(target_arch = "wasm32"))]
        let path = std::fs::canonicalize(&config.data_dir)?;
        // webOS: the service hands an absolute dir it created.
        #[cfg(target_arch = "wasm32")]
        let path = config.data_dir.clone();
        let mut open = OPEN.lock().unwrap_or_else(|p| p.into_inner());
        open.retain(|(_, device)| device.strong_count() > 0);
        if let Some(device) = open
            .iter()
            .find(|(p, _)| *p == path)
            .and_then(|(_, device)| device.upgrade())
        {
            return Ok(device);
        }
        let incognito = path.join("incognito");
        #[cfg(target_arch = "wasm32")]
        let library = match config.memory_only {
            true => Library::in_memory()?,
            false => Library::open(path.join("library.sqlite"))?,
        };
        #[cfg(not(target_arch = "wasm32"))]
        let library = Library::open(path.join("library.sqlite"))?;
        let device = Self::new(library, config.device_id, incognito.clone())?;
        // Plans/2026-12-11-subtitle-timing-v2.md decision 21: counts only.
        if let Ok(tally) = device.library.device_counts(crate::views::playback::TALLY)
            && !tally.is_empty()
        {
            tracing::info!("subtitle timing tally: {tally:?}");
        }
        // What a killed run's Incognito left (plans/batch-10-incognito.md
        // 2.3): the first session shows the ended line. webOS scopes never
        // touch files, so nothing is left there.
        #[cfg(not(target_arch = "wasm32"))]
        {
            if crate::incognito::recover(&incognito) {
                device.ended_unseen.send_replace(true);
            }
            // Before any engine of this run starts.
            let torrents = path.join("torrents");
            crate::incognito::recover_torrents(&incognito, &torrents, &device.library);
        }
        open.push((path, Arc::downgrade(&device)));
        Ok(device)
    }
}

impl Core {
    /// Opens the core over `config.data_dir`. A directory already open in
    /// this process shares its device state with the new handle.
    pub fn open(config: CoreConfig) -> Result<Self, CoreError> {
        // webOS: the service made the dir (its write probe); no Walk there.
        #[cfg(not(target_arch = "wasm32"))]
        std::fs::create_dir_all(&config.data_dir)?;
        let device = Device::open(&config)?;
        let torrents = config.data_dir.join("torrents");
        #[cfg(not(target_arch = "wasm32"))]
        let walk = Walk::read(&config.data_dir);
        #[cfg(target_arch = "wasm32")]
        let walk = None;
        let downloads = config.data_dir.join("downloads");
        let core =
            Self::with_device(device, &config.profile_id, (torrents, downloads), walk)?.active();
        // A default a profile never had arrives once (plans/m13-default-addons.md
        // 5); in a sync account, after the run's first pull (`sync`).
        if !core.in_account() {
            core.give_new_defaults();
        }
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(walk) = walk {
            walk.watch(core.inner.torrent_dir.clone());
        }
        Ok(core)
    }

    /// A core over a throwaway database, for tests and the CLI. `profile` is
    /// created (with no PIN) and made the active one.
    // mq-rt: native-only
    #[cfg(not(target_arch = "wasm32"))]
    pub fn temporary(profile: &str) -> Result<Self, CoreError> {
        let torrents = std::env::temp_dir().join(format!("mq-torrents-{}", std::process::id()));
        static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let downloads =
            std::env::temp_dir().join(format!("mq-downloads-{}-{n}", std::process::id()));
        let incognito =
            std::env::temp_dir().join(format!("mq-incognito-{}-{n}", std::process::id()));
        let device = Device::new(Library::temporary()?, 1, incognito)?;
        let core = Self::with_device(device, profile, (torrents, downloads), None)?;
        // A throwaway core never asks real trackers: no swarm has a live
        // count unless a test gives one.
        core.set_live_seeders(HashMap::new());
        // Nor TMDB: a build with the token baked in would otherwise ask the
        // real service; a test that wants TMDB points it at its fake.
        core.set_no_tmdb(true);
        core.library()
            .ensure_profile(profile, profile, &core.zero_hlc())?;
        core.library().set_active_profile(profile)?;
        Ok(core)
    }

    fn with_device(
        device: Arc<Device>,
        profile: &str,
        (torrent_dir, downloads_dir): (PathBuf, PathBuf),
        walk: Option<Walk>,
    ) -> Result<Self, CoreError> {
        // Build the release-name rule table off the UI path, so the first
        // stream list does not pay for it.
        mq_rt::background(mq_relparse::warm_up);
        // Older version lists kept raw stream keys (code review 2026-10-20 P2-5).
        crate::speed::digest_version_lists(&device.library);
        let http = HttpClient::new(ClientConfig::default())?;
        let store = Arc::new(LibraryCache(device.library.clone()));
        let addons = AddonClient::with_cache(http.clone(), ResponseCache::with_store(512, store));
        Ok(Self {
            inner: Arc::new(Inner {
                device,
                http: http.clone(),
                addons,
                server: OnceCell::new(),
                torrent_dir,
                #[cfg(feature = "torrent")]
                engine: OnceCell::new(),
                #[cfg(feature = "torrent")]
                prepare: crate::prepare::Lane::default(),
                #[cfg(feature = "torrent")]
                incognito_handles: std::sync::Mutex::default(),
                debrid: crate::debrid::Accounts::new(http.clone()),
                segments: crate::segments::Finder::new(http.clone()),
                free_bytes: std::sync::Mutex::new(None),
                pulled: std::sync::atomic::AtomicBool::new(false),
                live_seeders: std::sync::Mutex::default(),
                turkcealtyazi: std::sync::OnceLock::new(),
                archive: std::sync::OnceLock::new(),
                plugins: std::sync::OnceLock::new(),
                genre_art: std::sync::Mutex::default(),
                zapped: std::sync::Mutex::default(),
                addon_lists: std::sync::Mutex::default(),
                plays: tokio::sync::watch::Sender::new(0),
                downloads_dir,
                downloads: std::sync::OnceLock::new(),
                walk,
                reports_started: std::sync::atomic::AtomicBool::new(false),
                deck: crate::deck::Deck::default(),
            }),
            profile: profile.into(),
            scope: None,
        })
    }

    pub(crate) fn downgrade(&self) -> WeakCore {
        WeakCore {
            inner: Arc::downgrade(&self.inner),
            scope: self.scope.as_ref().map(Arc::downgrade),
            profile: self.profile.clone(),
        }
    }

    /// A handle for another profile over the same runtime, out of any
    /// Incognito. Never Incognito itself: that is `open_incognito`.
    pub fn for_profile(&self, profile: &str) -> Core {
        debug_assert_ne!(profile, crate::incognito::INCOGNITO);
        Core {
            inner: self.inner.clone(),
            profile: profile.into(),
            scope: None,
        }
    }

    /// The same runtime out of Incognito (plans/batch-10-incognito.md 2.3):
    /// the host's handle in Incognito, this one otherwise. Device work (sync,
    /// Trakt, downloads, profiles, the Archive) starts here.
    pub fn device(&self) -> Core {
        match &self.scope {
            Some(scope) => self.for_profile(&scope.host),
            None => self.clone(),
        }
    }

    /// The device's library, whatever this handle's scope.
    pub(crate) fn device_library(&self) -> &Library {
        &self.inner.device.library
    }

    pub(crate) fn scope(&self) -> Option<&Arc<crate::incognito::Scope>> {
        self.scope.as_ref()
    }

    /// This runtime as Incognito over `scope`.
    pub(crate) fn with_scope(&self, scope: Arc<crate::incognito::Scope>) -> Core {
        Core {
            inner: self.inner.clone(),
            profile: crate::incognito::INCOGNITO.into(),
            scope: Some(scope),
        }
    }

    pub(crate) fn incognito_dir(&self) -> &Path {
        &self.inner.device.incognito_dir
    }

    /// Tests: whether Trakt's service never started on this device.
    #[cfg(test)]
    pub(crate) fn inner_trakt_unstarted(&self) -> bool {
        self.inner.device.trakt.get().is_none()
    }

    #[doc(hidden)]
    pub fn sweeping(&self) -> &std::sync::atomic::AtomicBool {
        &self.inner.device.sweeping
    }

    /// The torrents Incognito created in this run, by hash.
    #[cfg(feature = "torrent")]
    #[doc(hidden)]
    pub fn incognito_handles(
        &self,
    ) -> std::sync::MutexGuard<'_, HashMap<String, mq_engine::TorrentHandle>> {
        self.inner
            .incognito_handles
            .lock()
            .unwrap_or_else(|p| p.into_inner())
    }

    pub(crate) fn live_scopes(&self) -> &Arc<std::sync::atomic::AtomicUsize> {
        &self.inner.device.live_scopes
    }

    /// True the first time only: this open's report task may start.
    pub(crate) fn start_reports(&self) -> bool {
        !self
            .inner
            .reports_started
            .swap(true, std::sync::atomic::Ordering::SeqCst)
    }

    /// This open's report task runs (the app sent `reportContext`).
    pub(crate) fn reports_running(&self) -> bool {
        self.inner
            .reports_started
            .load(std::sync::atomic::Ordering::SeqCst)
    }

    /// A title id as a log line may name it: never in Incognito, whose logs
    /// (logcat, the Mac's) are files on disk too.
    pub(crate) fn logged<'a>(&self, id: &'a str) -> &'a str {
        if self.scope.is_some() { "a title" } else { id }
    }

    /// Incognito scopes alive on this device.
    pub fn live_scope_count(&self) -> usize {
        self.live_scopes().load(SeqCst)
    }

    /// An Incognito end no session has shown yet; sessions watch it.
    pub fn incognito_ended_unseen(&self) -> &tokio::sync::watch::Sender<bool> {
        &self.inner.device.ended_unseen
    }

    /// What the device learned about streams (dead swarms, wrong files, no
    /// picture, containers), merged with what this Incognito learned: picks
    /// inside are as good as the host's, and what failed inside is not
    /// offered again inside (plans/batch-10-incognito.md 2.3). Writes go to
    /// `library()`.
    pub(crate) fn knowledge<T: PartialEq>(&self, read: impl Fn(&Library) -> Vec<T>) -> Vec<T> {
        let mut all = read(self.device_library());
        if self.scope.is_some() {
            for found in read(self.library()) {
                if !all.contains(&found) {
                    all.push(found);
                }
            }
        }
        all
    }

    /// One fact of `knowledge`: this Incognito's, else the device's.
    pub(crate) fn known<T>(&self, read: impl Fn(&Library) -> Option<T>) -> Option<T> {
        let found = read(self.library());
        if found.is_some() || self.scope.is_none() {
            return found;
        }
        read(self.device_library())
    }

    pub fn http(&self) -> &HttpClient {
        &self.inner.http
    }

    pub(crate) fn deck(&self) -> &crate::deck::Deck {
        &self.inner.deck
    }

    /// The built-in TurkceAltyazi.org source.
    /// The ids each profile zapped lately (`zap`).
    pub(crate) fn zapped(&self) -> &crate::zap::Zapped {
        &self.inner.zapped
    }

    /// The genre grids' art, by catalog and genre (`views::genres`).
    pub(crate) fn genre_art(
        &self,
    ) -> &std::sync::Mutex<HashMap<String, crate::views::genres::Looked>> {
        &self.inner.genre_art
    }

    pub(crate) fn turkcealtyazi(&self) -> Arc<mq_turkcealtyazi::Site> {
        self.inner
            .turkcealtyazi
            .get_or_init(|| Arc::new(mq_turkcealtyazi::Site::new(self.http().clone())))
            .clone()
    }

    /// Tests: the built-in source at a fixture `origin`; only before its
    /// first use.
    #[doc(hidden)]
    pub fn use_turkcealtyazi_at(&self, origin: url::Url, limits: mq_turkcealtyazi::Limits) {
        let site = mq_turkcealtyazi::Site::with(self.http().clone(), origin, limits);
        let _ = self.inner.turkcealtyazi.set(Arc::new(site));
    }

    /// Nuvio plugins' device state (`plugins`).
    pub(crate) fn plugins(&self) -> &crate::plugins::Plugins {
        (self.inner.plugins).get_or_init(|| crate::plugins::Plugins::new(None))
    }

    /// Tests: the plugin repositories given as defaults; only before the
    /// first use. Development builds only.
    #[doc(hidden)]
    #[cfg(debug_assertions)]
    pub fn use_plugin_defaults(&self, defaults: Vec<crate::plugins::PluginDefault>) {
        let _ = (self.inner.plugins).set(crate::plugins::Plugins::new(Some(defaults)));
    }

    /// Tests: how long Play waits for the plugin pass. Development builds
    /// only.
    #[doc(hidden)]
    #[cfg(debug_assertions)]
    pub fn use_plugin_wait(&self, wait: Duration) {
        (self.plugins().play_wait_ms).store(
            wait.as_millis() as u64,
            std::sync::atomic::Ordering::Relaxed,
        );
    }

    /// The built-in Internet Archive source (plans/plugins-and-marketplace.md 5).
    pub(crate) fn archive(&self) -> &crate::archive::Archive {
        self.inner.archive.get_or_init(|| {
            let origin = url::Url::parse(crate::archive::ORIGIN).expect("a valid origin");
            crate::archive::Archive::new(origin)
        })
    }

    /// Tests: the Archive source at a fixture `origin`; only before its
    /// first use. Development builds only.
    #[doc(hidden)]
    #[cfg(debug_assertions)]
    pub fn use_archive_at(&self, origin: url::Url) {
        let _ = self.inner.archive.set(crate::archive::Archive::new(origin));
    }

    /// The device's offline downloads (plans/offline-downloads.md); the
    /// queue starts on the first call made on a runtime, and a launch's
    /// first call resumes what a kill or a reboot left.
    pub fn downloads(&self) -> Arc<crate::downloads::Downloads> {
        // The keeper holds the device's handle, whatever profile asks first.
        let downloads = self.inner.downloads.get_or_init(|| {
            let device = self.device().downgrade();
            crate::downloads::Downloads::new(device, self.inner.downloads_dir.clone())
        });
        downloads.start();
        downloads.clone()
    }

    pub fn segments(&self) -> &crate::segments::Finder {
        &self.inner.segments
    }

    /// The addon client: this Incognito's own, with its own cache, in
    /// Incognito.
    pub fn addons(&self) -> &AddonClient {
        match &self.scope {
            Some(scope) => &scope.addons,
            None => &self.inner.addons,
        }
    }

    /// Where this handle's profile reads and writes: the scope's file in
    /// Incognito, the device's otherwise.
    pub fn library(&self) -> &Library {
        match &self.scope {
            Some(scope) => &scope.library,
            None => &self.inner.device.library,
        }
    }

    pub fn profile(&self) -> &str {
        &self.profile
    }

    /// What this profile may see (plans/m11-kids.md 4.1); fails closed.
    // ponytail: one read per call, the whole list for kids; a device-level
    // cache keyed by the `Access` notification if traces show it.
    pub fn policy(&self) -> Policy {
        self.library().policy(self.profile())
    }

    pub(crate) fn pins(&self) -> &std::sync::Mutex<crate::profiles::Throttle> {
        &self.inner.device.pins
    }

    /// Whether TMDB is off for this throwaway core (`temporary`).
    pub(crate) fn no_tmdb(&self) -> bool {
        self.inner
            .device
            .no_tmdb
            .load(std::sync::atomic::Ordering::Relaxed)
    }

    pub(crate) fn set_no_tmdb(&self, off: bool) {
        self.inner
            .device
            .no_tmdb
            .store(off, std::sync::atomic::Ordering::Relaxed);
    }

    pub(crate) fn trakt_service(&self) -> &Arc<crate::trakt::Trakt> {
        self.inner
            .device
            .trakt
            .get_or_init(|| crate::trakt::Trakt::new(self.http().clone(), self.device_library()))
    }

    /// A fresh hlc. Local library writes take `clock()` instead, so they are
    /// stamped inside their write transaction (`mq_library::Stamp`).
    pub fn hlc(&self) -> String {
        self.clock().tick(self.clock().wall_now()).encode()
    }

    /// The lowest hlc of this device, for rows that only cache what it saw.
    pub fn zero_hlc(&self) -> String {
        Hlc::zero(self.clock().device()).encode()
    }

    /// One sync round with the relay: push local changes, pull and apply
    /// remote ones. Views refresh through the usual change notifications.
    pub async fn sync(
        &self,
        config: &mq_sync::SyncConfig,
    ) -> Result<mq_sync::SyncReport, mq_sync::SyncError> {
        self.sync_from(config, None).await
    }

    /// `sync` from a build whose own sync server is `home`: a record whose
    /// server is gone follows its relay there (`mq_sync::sync_from`).
    pub async fn sync_from(
        &self,
        config: &mq_sync::SyncConfig,
        home: Option<&str>,
    ) -> Result<mq_sync::SyncReport, mq_sync::SyncError> {
        // The device's round from any profile, Incognito too: the scope's
        // file never reaches the relay (wall 1, plans/batch-10-incognito.md
        // 2.6).
        let core = self.device();
        let _gate = core.sync_gate().await;
        core.note_sync_member(config);
        let report =
            mq_sync::sync_from(core.library(), core.http(), config, core.clock(), home).await;
        // The account's Trakt link, right after the pull (plans/trakt-account.md
        // 3.3); never for an Incognito session. A device that left the
        // account keeps no copy of its shared Trakt sign-in.
        match &report {
            // A record the round changed is the one to push with.
            Ok(r) if !self.incognito() => {
                core.trakt_link_round(r.record.as_ref().unwrap_or(config))
                    .await;
            }
            Err(mq_sync::SyncError::Dropped | mq_sync::SyncError::AccountGone) => {
                core.trakt_left_account();
            }
            _ => {}
        }
        // A synced switch, kids register or removal may leave no profile
        // that wants the Archive's list (plans/plugins-and-marketplace.md 5.1).
        if report.is_ok() {
            crate::archive::forget_unwanted(&core);
        }
        // The account's lists are here now: what a profile never had can be
        // given without overwriting newer edits made elsewhere.
        if report.is_ok()
            && !core
                .inner
                .pulled
                .swap(true, std::sync::atomic::Ordering::SeqCst)
        {
            core.give_new_defaults();
        }
        report
    }

    /// Held for the whole of a sync round or a roster change: two at once
    /// would race over the outbox, the cursors and the roster pin.
    pub async fn sync_gate(&self) -> OwnedMutexGuard<()> {
        self.inner.device.sync_gate.clone().lock_owned().await
    }

    /// The OS is short of memory: drop what can be read again (the addon
    /// responses in memory; their disk copies stay).
    pub fn on_memory_pressure(&self) {
        self.addons().forget_memory();
    }

    /// Back in the foreground: a stream server whose listener the system
    /// took while the app was suspended binds again (journey review
    /// 2026-10-20, Apple P1-1), so later sources and Try again play. True
    /// when its address moved: URLs handed out before are dead.
    pub async fn on_foreground(&self) -> bool {
        let Some(server) = self.inner.server.get() else {
            return false;
        };
        match server.revive().await {
            Ok(moved) => moved,
            Err(e) => {
                tracing::warn!("stream server not bound again: {e}");
                false
            }
        }
    }

    /// The device's network changed: connections pooled on the old one are
    /// dropped (each would hold a request until its timeout), and so are the
    /// trackers the engine kept addresses and ids for. `network` is its type,
    /// when the app knows it.
    pub fn on_network_changed(&self, network: Option<crate::speed::Network>) {
        self.http().network_changed();
        #[cfg(feature = "torrent")]
        if let Some(engine) = self.inner.engine.get() {
            engine.network_changed();
        }
        if let Some(network) = network {
            self.set_network(network);
            // A playing torrent's readahead follows: the device preset on
            // mobile data, its minutes on Wi-Fi (plans/streaming-window.md
            // 2.2, review r1 B P3-5).
            #[cfg(feature = "torrent")]
            if let (Some(engine), Ok(_)) = (
                self.inner.engine.get().cloned(),
                tokio::runtime::Handle::try_current(),
            ) {
                let metered = network == crate::speed::Network::Cellular;
                mq_rt::spawn(async move { engine.set_metered(metered).await });
            }
        }
    }

    /// The network type speed is measured and read for: the one the app
    /// last reported (`versions`, `networkChanged`), kept in the device's
    /// store so a restart does not read "other" until the app reports again.
    pub fn network(&self) -> crate::speed::Network {
        crate::speed::last_network(self.device_library())
    }

    pub fn set_network(&self, network: crate::speed::Network) {
        crate::speed::remember_network(self.device_library(), network);
    }

    /// This build has the torrent engine.
    pub fn has_engine(&self) -> bool {
        cfg!(feature = "torrent")
    }

    /// Free space where torrents and downloads are kept (the nearest folder
    /// that exists), read from the volume in every build, the store's
    /// without the engine too (code review r1 M4); `None` where it cannot
    /// be read.
    pub fn free_bytes(&self) -> Option<u64> {
        if let Some(bytes) = *self
            .inner
            .free_bytes
            .lock()
            .unwrap_or_else(|p| p.into_inner())
        {
            return Some(bytes);
        }
        // The running engine reads the same volume (its data folder is
        // `torrent_dir`); in tests its own free-space hooks answer, among
        // them a base its folders count against, as on a disk.
        #[cfg(feature = "torrent")]
        if let Some(free) = self.running_engine().and_then(|e| e.free()) {
            return Some(free);
        }
        let mut dir = self.inner.torrent_dir.as_path();
        while !dir.exists() {
            dir = dir.parent()?;
        }
        free_space(dir)
    }

    /// The measured speed of `kind` on the current network, or its prior.
    pub fn speed(&self, kind: crate::speed::Kind) -> mq_streams::Speed {
        let now = mq_library::hlc::now_ms();
        crate::speed::estimate(self.device_library(), self.network(), kind, now)
    }

    /// Tests: the ranking, Settings and the engine's cache read `bytes` as
    /// the free space, so no test depends on the host's disk. Set it before
    /// opening a view; a later call changes it for the next one.
    #[doc(hidden)]
    pub fn set_free_bytes(&self, bytes: u64) {
        *self
            .inner
            .free_bytes
            .lock()
            .unwrap_or_else(|p| p.into_inner()) = Some(bytes);
    }

    /// Tests: `live_seeders` answers from `counts` (lowercase info hash to
    /// seeders; a hash left out has no answer), in any build. Set it before
    /// opening a view.
    #[doc(hidden)]
    pub fn set_live_seeders(&self, counts: HashMap<String, u32>) {
        *self.fake_seeders() = Some(FakeSeeders {
            counts,
            misses: 0,
            delay: std::time::Duration::ZERO,
        });
    }

    /// Tests: the next `times` asks of the fake counts answer nothing, as
    /// a cold first scrape does.
    #[doc(hidden)]
    pub fn miss_live_seeders(&self, times: u32) {
        if let Some(fake) = self.fake_seeders().as_mut() {
            fake.misses = times;
        }
    }

    /// Tests: each ask of the fake counts takes `delay`, as a slow
    /// tracker does.
    #[doc(hidden)]
    pub fn delay_live_seeders(&self, delay: std::time::Duration) {
        if let Some(fake) = self.fake_seeders().as_mut() {
            fake.delay = delay;
        }
    }

    fn fake_seeders(&self) -> std::sync::MutexGuard<'_, Option<FakeSeeders>> {
        self.inner
            .live_seeders
            .lock()
            .unwrap_or_else(|p| p.into_inner())
    }

    /// Live seeders can be asked here: the engine counts swarms.
    pub fn counts_swarms(&self) -> bool {
        self.fake_seeders().is_some() || self.has_engine()
    }

    /// The seeders of `torrents` (lowercase info hash, the stream's
    /// trackers) as their trackers count them now, within about a second;
    /// `None` where no answer told anything (`Engine::scrape`: a default
    /// tracker's 0/0 does not), and for every one without the engine.
    pub async fn live_seeders(&self, torrents: &[(String, Vec<String>)]) -> Vec<Option<u32>> {
        let fake = self.fake_seeders().as_mut().map(|fake| {
            let answer = if fake.misses > 0 {
                fake.misses -= 1;
                vec![None; torrents.len()]
            } else {
                torrents
                    .iter()
                    .map(|(h, _)| fake.counts.get(h).copied())
                    .collect()
            };
            (fake.delay, answer)
        });
        if let Some((delay, answer)) = fake {
            mq_rt::sleep(delay).await;
            return answer;
        }
        #[cfg(feature = "torrent")]
        if let Ok(engine) = self.torrent_engine().await {
            let asked: Vec<(&str, &[String])> = torrents
                .iter()
                .map(|(h, t)| (h.as_str(), t.as_slice()))
                .collect();
            let counts = engine.scrape(&asked).await;
            return counts.into_iter().map(|c| c.map(|c| c.seeders)).collect();
        }
        vec![None; torrents.len()]
    }

    /// Readies the trackers for the scrape that usually follows: a title's
    /// page opened, its versions next (crates/mq-engine README, "The cold
    /// first scrape"). Starts the engine. Nothing without it, and nothing
    /// for a core whose counts are given (tests).
    pub async fn warm_swarms(&self) {
        let given = self.fake_seeders().is_some();
        #[cfg(feature = "torrent")]
        if !given && let Ok(engine) = self.torrent_engine().await {
            engine.warm_trackers().await;
        }
        #[cfg(not(feature = "torrent"))]
        let _ = given;
    }

    /// This device's connection and disk, for Settings.
    pub fn stream_conditions(&self) -> crate::speed::StreamConditions {
        crate::speed::StreamConditions {
            network: self.network(),
            http: self.speed(crate::speed::Kind::Http),
            p2p: self.speed(crate::speed::Kind::P2p),
            free_bytes: self.free_bytes(),
            engine: self.has_engine(),
        }
    }

    /// "Measure again": the current network's estimates go back to their
    /// priors. The device's, from any profile (a setting like Wi-Fi's).
    pub fn reset_speed(&self) -> crate::speed::StreamConditions {
        crate::speed::reset(self.device_library(), self.network());
        self.stream_conditions()
    }

    /// The clock that stamps this device's writes (sync and roster calls
    /// take it).
    pub fn clock(&self) -> &HlcClock {
        &self.inner.device.clock
    }

    /// The loopback stream server, started on first use.
    pub async fn stream_server(&self) -> Result<Arc<StreamServer>, CoreError> {
        let server = self
            .inner
            .server
            .get_or_try_init(|| async {
                let server = StreamServer::start(self.http().clone()).await?;
                server.set_logos(defaults::LOGOS);
                #[cfg(not(target_arch = "wasm32"))]
                self.open_block_store(&server);
                Ok::<_, std::io::Error>(Arc::new(server))
            })
            .await?;
        Ok(server.clone())
    }

    /// The folder of the block store (plans/player-reports-picker.md Part 4),
    /// beside the torrent folder so the apps keep it out of backups too.
    #[cfg(not(target_arch = "wasm32"))]
    fn stream_cache_dir(&self) -> Option<PathBuf> {
        Some(self.inner.torrent_dir.parent()?.join("streamcache"))
    }

    /// Gives the stream server its block store: what a link's playback read
    /// stays on disk for later seeks and plays. Its size is a share of the
    /// free space, small where the disk is (a Fire TV): at most 256 MiB under
    /// 32 GiB free, else 1 GiB, and never more than an eighth of the free
    /// space. None of it is written in Incognito or for a kids profile.
    #[cfg(not(target_arch = "wasm32"))]
    fn open_block_store(&self, server: &StreamServer) {
        let Some(dir) = self.stream_cache_dir() else {
            return;
        };
        let free = self.free_bytes();
        let cap: u64 = if free.is_some_and(|f| f >= 32 << 30) {
            1 << 30
        } else {
            256 << 20
        };
        let budget = free.map_or(cap, |f| cap.min(f / 8));
        match mq_server::DiskStore::open(dir, budget) {
            Ok(store) => server.set_store(store),
            Err(e) => tracing::warn!("stream block store is off: {e}"),
        }
    }

    /// Deletes every kept block (sign-out, clear data).
    pub(crate) fn clear_block_store(&self) {
        // The wasm core (webOS) keeps nothing on disk.
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(server) = self.inner.server.get() {
            server.clear_store();
        } else if let Some(dir) = self.stream_cache_dir() {
            let _ = std::fs::remove_dir_all(dir);
        }
    }

    /// The embedded torrent engine, started on first use (full builds only).
    #[cfg(feature = "torrent")]
    pub async fn torrent_engine(&self) -> Result<mq_engine::Engine, CoreError> {
        let engine = self
            .inner
            .engine
            .get_or_try_init(|| async {
                mq_engine::Engine::start(self.engine_config())
                    .await
                    .map_err(|e| CoreError::Torrent(e.to_string()))
            })
            .await?;
        Ok(engine.clone())
    }

    /// `R`, `C` and each torrent folder's bytes for the ranking
    /// (plans/streaming-window.md 3.1): the engine's last count, or before
    /// it starts every torrent folder (none is in use) and no window.
    #[cfg(feature = "torrent")]
    pub(crate) fn room_counts(
        &self,
    ) -> (
        Option<u64>,
        u64,
        std::collections::HashMap<String, mq_engine::HeldBytes>,
    ) {
        // Before the engine's first count, every torrent folder as before
        // it started (R was 0 there, and rows that fit by R hid).
        let counted = self
            .inner
            .engine
            .get()
            .and_then(|e| e.counted())
            .unwrap_or_else(|| {
                let kept: Vec<String> = self
                    .downloads()
                    .kept_torrents()
                    .into_iter()
                    .map(|(hash, _)| hash)
                    .collect();
                mq_engine::counted_on_disk_keeping(&self.inner.torrent_dir, &kept)
            });
        (Some(counted.reclaimable), counted.committed, counted.held)
    }

    /// Walk builds: the window every torrent playback gets
    /// (plans/streaming-window.md 4).
    #[cfg(feature = "torrent")]
    pub(crate) fn walk_window(&self) -> Option<u64> {
        self.inner.walk.and_then(|w| w.window)
    }

    /// How the app's engine runs. No exception for a LAN or an addon's host:
    /// one engine serves every addon (plans/c27-torrent-policy.md 3.2). It
    /// uploads nothing: seeding the torrents viewers stream is what draws
    /// legal notices, and every live run played as well without it. The
    /// cache holds one file at the 5 GB default plus read-ahead, at most half
    /// the free space (plans/m13-stream-choice.md 5). Public for the CLI's
    /// limited engine (`mq play --download-limit`).
    #[cfg(feature = "torrent")]
    #[doc(hidden)]
    pub fn engine_config(&self) -> mq_engine::EngineConfig {
        let budget: u64 = 6 << 30;
        mq_engine::EngineConfig {
            upload: false,
            cache_budget_bytes: self.free_bytes().map_or(budget, |f| budget.min(f / 2)),
            // Offline downloads' files: never swept (plans/offline-downloads.md
            // 4.6).
            kept: self.downloads().kept_torrents(),
            ..mq_engine::EngineConfig::new(&self.inner.torrent_dir, self.http().torrent_scope(&[]))
        }
    }

    /// Uses `engine` as the device's torrent engine, when none started yet
    /// (tests run one on loopback with discovery off).
    #[cfg(feature = "torrent")]
    #[doc(hidden)]
    pub fn set_torrent_engine(&self, engine: mq_engine::Engine) {
        let _ = self.inner.engine.set(engine);
    }

    /// The device's prepare lane (plans/idle-prefetch.md 2.2).
    #[cfg(feature = "torrent")]
    pub(crate) fn prepare_lane(&self) -> &crate::prepare::Lane {
        &self.inner.prepare
    }

    /// The torrent engine when this launch started it; none before.
    #[cfg(feature = "torrent")]
    pub(crate) fn running_engine(&self) -> Option<mq_engine::Engine> {
        self.inner.engine.get().cloned()
    }

    /// Tests: whether this launch started the torrent engine.
    #[cfg(feature = "torrent")]
    #[doc(hidden)]
    pub fn engine_started(&self) -> bool {
        self.inner.engine.get().is_some()
    }

    /// Where the engine keeps torrents, running or not (tests read it).
    #[doc(hidden)]
    pub fn torrent_dir(&self) -> &std::path::Path {
        &self.inner.torrent_dir
    }

    pub(crate) fn accounts(&self) -> &crate::debrid::Accounts {
        &self.inner.debrid
    }

    /// Installed addons in the user's order. Rows whose manifest no longer
    /// parses are skipped rather than failing the whole list. A kids profile
    /// reads the owner's list without adult-flagged addons; its own list is
    /// unused (plans/m11-kids.md 4.6). When the profile cannot be read it
    /// reads its own list: the owner's, whose addresses can hold keys, only
    /// for a profile known to be kids. The parsed list is kept until the
    /// addons or the profile's access change (batch 13 perf C1): every
    /// view, catalog row and meta read asks for it.
    pub fn installed_addons(&self) -> Result<Vec<InstalledAddon>, CoreError> {
        let library = self.library();
        // Read before the rows: a write in between leaves an older version
        // here, so the next call reads again.
        let at = (
            library.version(Table::Addons),
            library.version(Table::Access),
        );
        let lists = &self.inner.addon_lists;
        if let Some((kept_at, list)) = lists
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .get(self.profile())
            && *kept_at == at
        {
            return Ok(list.clone());
        }
        let policy = library.policy_checked(self.profile());
        let kids = matches!(&policy, Ok((policy, _)) if policy.kids());
        let rows = library.addons(if kids { OWNER } else { self.profile() })?;
        let list: Vec<InstalledAddon> = rows
            .into_iter()
            .filter(|r| r.enabled)
            .filter_map(|r| {
                let manifest: Manifest = serde_json::from_str(&r.manifest_json).ok()?;
                // The row's `allow_private` grants nothing: sync may set it.
                Some(InstalledAddon {
                    transport_url: url::Url::parse(&r.transport_url).ok()?,
                    manifest,
                })
            })
            .filter(|a| !(kids && a.manifest.behavior_hints.adult))
            .collect();
        if policy.is_ok() {
            lists
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .insert(self.profile().to_owned(), (at, list.clone()));
        }
        Ok(list)
    }

    /// Metas read in this process, from the network or a cache (the perf
    /// checks in tests/home.rs count them).
    #[doc(hidden)]
    pub fn meta_reads() -> u64 {
        META_READS.load(std::sync::atomic::Ordering::Relaxed)
    }

    /// Titles whose kept details were read, for the performance checks.
    #[doc(hidden)]
    pub fn kept_meta_reads() -> u64 {
        KEPT_META_READS.load(std::sync::atomic::Ordering::Relaxed)
    }

    /// Counts an open playback until the guard drops (`plays`).
    pub(crate) fn playing(&self) -> Playing {
        self.inner.plays.send_modify(|n| *n += 1);
        Playing(self.inner.plays.clone())
    }

    /// How many playbacks are open, and each change of it.
    pub(crate) fn plays(&self) -> tokio::sync::watch::Receiver<usize> {
        self.inner.plays.subscribe()
    }

    /// Details for one title: the first answer in addon order wins, as in
    /// Stremio; later addons are asked only when earlier ones fail. Returns the
    /// meta and the name of the addon that gave it.
    pub async fn fetch_meta(&self, kind: &str, id: &str) -> Result<(MetaItem, String), String> {
        self.fetch_meta_body(kind, id).await.map_err(|m| m.reason)
    }

    /// As `fetch_meta`; a failure also says whether no addon answered.
    pub(crate) async fn fetch_meta_or_miss(
        &self,
        kind: &str,
        id: &str,
    ) -> Result<MetaItem, MetaMiss> {
        let (meta, _) = self.fetch_meta_body(kind, id).await?;
        Ok(meta)
    }

    /// Each episode's TVDB id by video id, from every meta addon in order
    /// (served from the addon cache after the first look): an earlier addon's
    /// id wins, a later one fills the episodes it lacks (a season it does not
    /// list yet). stremio-core's `Video` has no such field, so it is read
    /// from the raw JSON; a number or a numeric string is read.
    pub async fn episode_tvdb_ids(&self, id: &str) -> Result<HashMap<String, u64>, TvdbMiss> {
        let path = ResourcePath {
            resource: "meta".into(),
            r#type: "series".into(),
            id: id.to_owned(),
            extra: vec![],
        };
        let addons = self
            .installed_addons()
            .map_err(|e| TvdbMiss::Unavailable(addons_unread(&e)))?;
        let mut reason = "None of your addons has details for this title".to_owned();
        // Every addon asked answered that it has no such title.
        let mut unknown = None;
        let mut ids = HashMap::new();
        // Addons asked, and those that gave no answer at all.
        let (mut asked, mut silent) = (0, 0);
        for addon in addons.iter().filter(|a| a.supports(&path)) {
            let name = &addon.manifest.name;
            asked += 1;
            let raw = match self.addons().fetch(addon, &path, META_TIMEOUT).await {
                Ok(fetched) => serde_json::from_slice::<serde_json::Value>(&fetched.body).ok(),
                Err(AddonError::Http(mq_http::HttpError::Status {
                    status: 404 | 410, ..
                })) => {
                    unknown.get_or_insert(true);
                    tracing::debug!("{name} has no details for {}", self.logged(id));
                    reason = NO_DETAILS.to_owned();
                    continue;
                }
                Err(e) => {
                    unknown = Some(false);
                    silent += usize::from(unanswered(&e));
                    reason = meta_failure(name, &e);
                    continue;
                }
            };
            let Some(raw) = raw else {
                unknown = Some(false);
                tracing::debug!("{name} sent unreadable details for {}", self.logged(id));
                reason = UNREADABLE.to_owned();
                continue;
            };
            if !raw["meta"].is_object() {
                unknown.get_or_insert(true);
                tracing::debug!("{name} has no details for {}", self.logged(id));
                reason = NO_DETAILS.to_owned();
                continue;
            }
            unknown = Some(false);
            let before = ids.len();
            for v in raw["meta"]["videos"].as_array().into_iter().flatten() {
                let tvdb = &v["tvdb_id"];
                let tvdb = tvdb.as_u64().or_else(|| tvdb.as_str()?.trim().parse().ok());
                if let (Some(video), Some(tvdb)) = (v["id"].as_str(), tvdb) {
                    ids.entry(video.to_owned()).or_insert(tvdb);
                }
            }
            if ids.len() == before {
                tracing::debug!("{name} gave no TVDB ids for {}", self.logged(id));
                reason = "No TVDB ids came back for this title".to_owned();
            }
        }
        match unknown {
            _ if !ids.is_empty() => Ok(ids),
            Some(true) => Err(TvdbMiss::Unknown(reason)),
            _ if asked > 0 && silent == asked => Err(TvdbMiss::Unreached(reason)),
            _ => Err(TvdbMiss::Unavailable(reason)),
        }
    }

    /// The details kept from earlier answers for each title, of any age,
    /// and whether `fetch_meta` would serve them without the network. Asks
    /// no one; guarded as `fetch_meta`'s answers are.
    pub(crate) fn kept_metas(&self, titles: Vec<TitleKey>) -> Vec<KeptMeta> {
        let addons = self.installed_addons().unwrap_or_default();
        let kids = self.policy().kids();
        titles
            .into_iter()
            .map(|(kind, id)| {
                KEPT_META_READS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                let path = meta_path(&kind, &id);
                let mut asked = addons.iter().filter(|a| a.supports(&path)).enumerate();
                let meta = asked.find_map(|(n, addon)| {
                    let (body, fresh) = self.addons().kept(addon, &path)?;
                    let meta = usable_meta(&body, &kind, &id, kids).ok()?;
                    // A later addon's answer stands in only until the first
                    // one is asked again.
                    Some((meta, fresh && n == 0))
                });
                ((kind, id), meta)
            })
            .collect()
    }

    /// The first meta answer in addon order that decodes, with the addon's
    /// name. Otherwise the last addon's failure as the title page shows it.
    /// For kids (plans/m11-kids.md 4.2) an answer for another kind or id is
    /// that addon failing, and videos not of the title are dropped, so no
    /// consumer ever sees them.
    pub(crate) async fn fetch_meta_body(
        &self,
        kind: &str,
        id: &str,
    ) -> Result<(MetaItem, String), MetaMiss> {
        META_READS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let path = meta_path(kind, id);
        let addons = self.installed_addons().map_err(|e| MetaMiss {
            reason: addons_unread(&e),
            unreached: false,
            gone: false,
        })?;
        let kids = self.policy().kids();
        let mut last_error = "None of your addons has details for this title".to_owned();
        // Addons asked, and those that gave no answer at all.
        let (mut asked, mut silent, mut without) = (0, 0, 0);
        for addon in addons.iter().filter(|a| a.supports(&path)) {
            let name = &addon.manifest.name;
            asked += 1;
            match self.addons().fetch(addon, &path, META_TIMEOUT).await {
                Ok(fetched) => match usable_meta(&fetched.body, kind, id, kids) {
                    Ok(meta) => {
                        // An anime's IMDb id, for its cover's band.
                        self.learn_imdb_ids(&fetched.body);
                        return Ok((meta, name.clone()));
                    }
                    Err(reason) => {
                        tracing::debug!("{name}, {}: {reason}", self.logged(id));
                        without += 1;
                        last_error = reason.to_owned();
                    }
                },
                Err(e) => {
                    silent += usize::from(unanswered(&e));
                    without += usize::from(matches!(
                        e,
                        AddonError::Http(mq_http::HttpError::Status {
                            status: 404 | 410,
                            ..
                        })
                    ));
                    last_error = meta_failure(name, &e);
                }
            }
        }
        Err(MetaMiss {
            reason: last_error,
            unreached: asked > 0 && silent == asked,
            gone: without == asked,
        })
    }

    /// Fetches the manifest and appends the addon to the profile's list, on.
    /// A link already installed gets the new manifest in place instead, its
    /// position kept and turned on (Stremio's `UpgradeAddon`).
    pub async fn install_addon(&self, transport_url: &str) -> Result<InstalledAddon, CoreError> {
        let addon = self.addons().fetch_manifest(transport_url).await?;
        let manifest_json = serde_json::to_string(&addon.manifest)
            .map_err(|e| CoreError::BadManifest(e.to_string()))?;
        let url = addon.transport_url.to_string();
        self.edit_addons(|rows| {
            put_addon(rows, &url, manifest_json);
            // Installed by the user: a copy already there that was off is on
            // again, so "Installed" is true (QA r1 Q6 row 44).
            if let Ok(at) = position(rows, &url) {
                rows[at].enabled = true;
            }
            Ok(())
        })?;
        Ok(addon)
    }

    /// Fetches the manifest and answers what the Addons page would show for
    /// it, writing nothing: the install sheet's content for a pasted link.
    /// The answer's `url` is empty: the app has the link it pasted, and a
    /// link may hold keys.
    pub async fn preview_addon(&self, transport_url: &str) -> Result<crate::AddonInfo, CoreError> {
        let addon = self.addons().fetch_manifest(transport_url).await?;
        let mut info =
            crate::views::addons::info(addon.transport_url.to_string(), addon.manifest, false)
                .ok_or_else(|| CoreError::BadManifest("the link is not a web address".into()))?;
        info.url.clear();
        info.configure_url = None;
        Ok(info)
    }

    /// Fetches the manifest of every installed addon of every profile again,
    /// at most once a day, and puts each one that changed in place, as
    /// `install_addon` does. A link that fails keeps its manifest; a round
    /// in which none answered counts as not done. `now_ms` is the time the
    /// day is counted from. Returns how many rows changed.
    pub async fn refresh_addons(&self, now_ms: u64) -> Result<usize, CoreError> {
        let library = self.library();
        let last = library.device_value(ADDONS_REFRESHED)?;
        if last
            .and_then(|v| v.parse::<u64>().ok())
            .is_some_and(|last| now_ms < last.saturating_add(REFRESH_EVERY_MS))
        {
            return Ok(0);
        }
        let profiles: Vec<String> = library.profiles()?.into_iter().map(|p| p.id).collect();
        let mut links: Vec<String> = Vec::new();
        for profile in &profiles {
            for row in library.addons(profile)? {
                // The built-in source runs here: its old host is never asked.
                let builtin = crate::turkcealtyazi::is_builtin(
                    &row.transport_url,
                    manifest_id(&row.manifest_json).as_deref(),
                );
                if !builtin && !links.contains(&row.transport_url) {
                    links.push(row.transport_url);
                }
            }
        }
        let fetched = futures_util::future::join_all(links.iter().map(|link| async move {
            let addon = self.addons().fetch_manifest(link).await.ok()?;
            let json = serde_json::to_string(&addon.manifest).ok()?;
            Some((link.as_str(), json))
        }))
        .await;
        let manifests: HashMap<&str, String> = fetched.into_iter().flatten().collect();
        if manifests.is_empty() && !links.is_empty() {
            return Ok(0);
        }
        library.set_device_value(ADDONS_REFRESHED, &now_ms.to_string())?;
        let mut changed = 0;
        for profile in &profiles {
            let newer = |row: &AddonRow| {
                let fetched = manifests.get(row.transport_url.as_str());
                fetched.filter(|json| **json != row.manifest_json)
            };
            // No write, and nothing to sync, when nothing changed.
            if !library
                .addons(profile)?
                .iter()
                .any(|row| newer(row).is_some())
            {
                continue;
            }
            // Not an edit: the manifests change in place, the list keeps its
            // stamp and nothing is pushed (`refresh_addon_manifests`), so a
            // refresh never changes which device's list wins.
            let fresh: Vec<(String, String)> = library
                .addons(profile)?
                .iter()
                .filter_map(|row| newer(row).map(|json| (row.transport_url.clone(), json.clone())))
                .collect();
            let written = library
                .refresh_addon_manifests(profile, &fresh)
                .map_err(CoreError::from);
            match written {
                Ok(n) => changed += n,
                // A profile removed meanwhile, or a failed write: the next day tries again.
                Err(e) => tracing::debug!(
                    "addon refresh for a profile not written: {}",
                    error_kind(&e)
                ),
            }
        }
        Ok(changed)
    }

    /// Removes the addon; the built-in source's rows all go together.
    pub fn remove_addon(&self, transport_url: &str) -> Result<(), CoreError> {
        self.edit_addons(|rows| {
            for at in together(rows, position(rows, transport_url)?)
                .into_iter()
                .rev()
            {
                rows.remove(at);
            }
            Ok(())
        })
    }

    /// Moves an addon to `to` in the list (clamped); order decides which
    /// addon answers first.
    pub fn move_addon(&self, transport_url: &str, to: usize) -> Result<(), CoreError> {
        self.edit_addons(|rows| {
            let row = rows.remove(position(rows, transport_url)?);
            rows.insert(to.min(rows.len()), row);
            Ok(())
        })
    }

    /// The default addons and whether each is in this profile's list, by
    /// manifest id or its own link (plans/m13-default-addons.md 5).
    pub async fn default_addons(&self) -> Result<DefaultAddons, CoreError> {
        let rows = self.library().addons(self.profile())?;
        // No server (it could not bind): the apps show initials.
        let server = self.stream_server().await.ok();
        let state = |d: &defaults::DefaultAddon| {
            default_rows(&rows, d)
                .into_iter()
                .map(|i| rows[i].enabled)
                .reduce(|a, b| a || b)
                .map_or(DefaultInstalled::Absent, |on| {
                    if on {
                        DefaultInstalled::On
                    } else {
                        DefaultInstalled::Off
                    }
                })
        };
        let addons = defaults::list().iter().map(|d| DefaultAddonInfo {
            key: d.key.clone(),
            name: d.name.clone(),
            line: d.line.clone(),
            group: d.group.clone(),
            installed: state(d),
            logo: server.as_ref().and_then(|s| s.logo_url(&d.key)),
        });
        // The plugin repositories given as defaults (R7), in a group of
        // their own; none in a build without plugins.
        let plugins = (self.plugin_defaults().iter())
            .filter(|_| self.has_plugins())
            .map(|d| DefaultAddonInfo {
                key: d.key.clone(),
                name: d.name.clone(),
                line: d.line.clone(),
                group: "plugins".into(),
                installed: self.plugin_default_state(d),
                logo: None,
            });
        Ok(DefaultAddons {
            version: defaults::LIST_VERSION,
            addons: addons.chain(plugins).collect(),
        })
    }

    /// Adds `row`'s title to this profile's Library or takes it out: the one
    /// write every view's Add to Library goes through (the title page,
    /// Discover's preview). A kids profile is refused, as its Library is
    /// the owner's list.
    pub(crate) fn set_in_library(
        &self,
        row: &mq_library::LibraryItemRow,
        in_library: bool,
    ) -> Result<(), CoreError> {
        if self.policy().kids() {
            return Err(CoreError::KidsLibrary);
        }
        self.library()
            .upsert_item(self.profile(), row, in_library, self.clock())?;
        Ok(())
    }

    /// Installs the defaults `choices` names, on or off as chosen, in one
    /// write with their bundled manifests: no network. Only named keys are
    /// touched: a default already in the list (by manifest id, or still on
    /// its own link) takes its switch, an absent one is appended, and a
    /// key left out is never added or switched (the Review card names only
    /// the missing ones; a resent call never brings back what a pull
    /// removed). A profile that never had a list gets wall time zero, so
    /// any list a person built on another device wins over it: all of them on
    /// is this device's zero hlc (it ties with other untouched defaults),
    /// any other answer counter 1 (it beats untouched defaults only). A
    /// list that was there makes it an edit. A call that changes nothing (a
    /// retried Continue) writes nothing. The profile has then seen this
    /// list version (`defaultsSeen`), and the live manifests are fetched in
    /// the background.
    pub fn install_defaults(&self, choices: &[DefaultChoice]) -> Result<(), CoreError> {
        if self.policy().kids() {
            return Err(CoreError::Defaults(
                "a kids profile uses the owner's addons".into(),
            ));
        }
        // The plugin repositories are no addons (R7): set apart, and
        // written once every key is known.
        let plugin =
            |key: &str| self.has_plugins() && self.plugin_defaults().iter().any(|d| d.key == key);
        let (plugins, choices): (Vec<DefaultChoice>, Vec<DefaultChoice>) =
            choices.iter().cloned().partition(|c| plugin(&c.key));
        if let Some(c) = choices
            .iter()
            .find(|c| !defaults::list().iter().any(|d| d.key == c.key))
        {
            return Err(CoreError::Defaults(format!("no default named {}", c.key)));
        }
        for c in &plugins {
            self.choose_plugin_default(&c.key, c.on)?;
        }
        if choices.is_empty() {
            return if plugins.is_empty() {
                Ok(())
            } else {
                self.seen_defaults()
            };
        }
        let choices = choices.as_slice();
        let chosen = |key: &str| choices.iter().find(|c| c.key == key).map(|c| c.on);
        let edit = |rows: &mut Vec<AddonRow>| {
            for d in defaults::list() {
                let Some(on) = chosen(&d.key) else { continue };
                let present = default_rows(rows, d);
                if present.is_empty() {
                    let json = serde_json::to_string(&d.manifest)
                        .map_err(|e| CoreError::BadManifest(e.to_string()))?;
                    put_addon(rows, &d.url, json);
                    let at = position(rows, &d.url)?;
                    rows[at].enabled = on;
                } else {
                    for i in present {
                        rows[i].enabled = on;
                    }
                }
            }
            Ok(())
        };
        if self.library().addon_list_hlc(self.profile())?.is_none() {
            let all_on = defaults::list()
                .iter()
                .all(|d| chosen(&d.key) == Some(true));
            let first = Hlc {
                wall_ms: 0,
                counter: if all_on { 0 } else { 1 },
                device: self.clock().device(),
            };
            self.library()
                .edit_addons(self.profile(), &first.encode(), edit)?;
        } else {
            self.edit_addons(edit)?;
        }
        // Every named one counts as had: removed later, it stays removed.
        self.mark_given(choices.iter().map(|c| c.key.as_str()))?;
        self.seen_defaults()?;
        self.refresh_addons_soon()
    }

    /// The profile has answered this list version (`defaultsSeen`).
    pub(crate) fn seen_defaults(&self) -> Result<(), CoreError> {
        if self.prefs().defaults_seen < defaults::LIST_VERSION {
            self.set_prefs(&serde_json::json!({ "defaultsSeen": defaults::LIST_VERSION }))?;
        }
        Ok(())
    }

    /// Fetches the live manifests now, not in a day: bundled ones may be
    /// older.
    pub(crate) fn refresh_addons_soon(&self) -> Result<(), CoreError> {
        self.library().set_device_value(ADDONS_REFRESHED, "0")?;
        if mq_rt::in_runtime() {
            let core = self.clone();
            mq_rt::spawn(async move {
                let now = mq_library::hlc::now_ms();
                if let Err(e) = core.refresh_addons(now).await {
                    tracing::debug!("addon refresh after the defaults: {}", error_kind(&e));
                }
            });
        }
        Ok(())
    }

    /// Removes this device's profiles and library (a sign-out that takes
    /// them, D13): every table goes, then the device is as new, its owner
    /// profile again and the defaults step first. Returns the profiles that
    /// were here, for the apps to drop their keystore entries (each one's
    /// Trakt record). After the leave: nothing of it is sent.
    pub fn wipe(&self) -> Result<Vec<String>, CoreError> {
        let library = self.device_library();
        let ids: Vec<String> = library.profiles()?.into_iter().map(|p| p.id).collect();
        // The downloaded files go with their rows, not at the next launch
        // (code review r3 N9).
        let downloads: Vec<String> = library.downloads()?.into_iter().map(|r| r.id).collect();
        // A failure here leaves the folders to the next launch's sweep.
        if let Err(e) = self
            .downloads()
            .act(&downloads, crate::downloads::Action::Remove)
        {
            tracing::warn!("wipe downloads: {e}");
        }
        library.wipe()?;
        // What the old owner watched leaves the disk with the rest.
        self.clear_block_store();
        // Their Trakt rounds stop and their tokens leave memory: the new
        // owner is `default` again and must not go on with the old one's.
        for id in &ids {
            self.trakt().forget(id);
        }
        library.set_device_value(DEFAULTS_ERA, "fresh")?;
        let first = Hlc::zero(self.clock().device()).encode();
        library.ensure_profile(OWNER, OWNER_NAME, &first)?;
        Ok(ids)
    }

    /// A sign-out that removes the library (D13), recorded on this device
    /// before the leave goes out: a restart, a crash or a closed app then
    /// finds it in the profiles view (`wipePending`) and finishes steps two
    /// and three. `debrid`: the debrid connections go too.
    pub fn mark_removal(&self, debrid: bool) -> Result<(), CoreError> {
        let value = if debrid { "debrid" } else { "keep" };
        Ok(self
            .device_library()
            .set_device_value_announced(REMOVAL, value, Table::Profiles)?)
    }

    /// The removal is off: its leave failed (the device still holds the
    /// account), or this device joined an account since.
    pub fn clear_removal(&self) {
        let library = self.device_library();
        if library.device_value(REMOVAL).is_ok_and(|v| v.is_some())
            && let Err(e) = library.delete_device_value_announced(REMOVAL, Table::Profiles)
        {
            tracing::warn!("could not clear the pending removal: {e}");
        }
    }

    /// The removal this device recorded and has not finished: with the
    /// debrid connections or without.
    pub fn pending_removal(&self) -> Option<bool> {
        let value = self.device_library().device_value(REMOVAL).ok().flatten()?;
        Some(value == "debrid")
    }

    /// This device joined a sync account (paired or recovered): it gets the
    /// account's addons by sync and never starts at the defaults step, also
    /// before its first sync stores the roster. A removal recorded before is
    /// off: its leave is long done, and the new account's library must not
    /// go at the next start.
    pub fn joined_sync_account(&self) {
        self.clear_removal();
        // It takes the account's addon list: its first pull decides about
        // what it had only as untouched recommended defaults, before it
        // sends anything (plans/accounts-social-sync.md 13).
        if let Err(e) = self
            .device_library()
            .mark_join_defaults(self.clock().device())
        {
            tracing::warn!("could not mark the join's defaults: {e}");
        }
        // Announced as an addons change: an open addons view drops `fresh`.
        if let Err(e) =
            self.device_library()
                .set_device_value_announced(DEFAULTS_ERA, "joined", Table::Addons)
        {
            tracing::warn!("could not mark the sync join: {e}");
        }
    }

    /// This device belongs to a sync account: it holds the roster, or it
    /// joined or made one (the roster comes with its first sync).
    fn in_account(&self) -> bool {
        let library = self.device_library();
        let marked = library
            .device_value(DEFAULTS_ERA)
            .ok()
            .flatten()
            .is_some_and(|era| era == "joined" || era == "created");
        marked || library.in_sync_account().unwrap_or(true)
    }

    /// This device created a sync account: a genesis receives no addon list,
    /// so a device that started fresh still gets the recommended addons once
    /// its roster is stored (plans/accounts.md 3.3).
    pub fn created_sync_account(&self) {
        self.clear_removal();
        let library = self.device_library();
        let fresh = library
            .device_value(DEFAULTS_ERA)
            .is_ok_and(|era| era.as_deref() == Some("fresh"));
        if fresh && let Err(e) = library.set_device_value(DEFAULTS_ERA, "created") {
            tracing::warn!("could not mark the sync account made here: {e}");
        }
    }

    /// Whether this profile starts at the defaults step: it never had an
    /// addon list, this device belongs to no sync account it did not create
    /// (a joined device gets the account's list), and it is not a kids
    /// profile (it reads the owner's list).
    pub fn addons_fresh(&self) -> bool {
        let library = self.library();
        let era = library.device_value(DEFAULTS_ERA).ok().flatten();
        let starts = match era.as_deref() {
            Some("fresh") => library.in_sync_account().is_ok_and(|joined| !joined),
            Some("created") => true,
            _ => false,
        };
        starts
            && library
                .addon_list_hlc(self.profile())
                .is_ok_and(|h| h.is_none())
            && !self.policy().kids()
    }

    /// Turns the addon on or off; the built-in source's rows switch
    /// together, so they never disagree.
    pub fn set_addon_enabled(&self, transport_url: &str, enabled: bool) -> Result<(), CoreError> {
        self.edit_addons(|rows| {
            for at in together(rows, position(rows, transport_url)?) {
                rows[at].enabled = enabled;
            }
            Ok(())
        })
    }

    /// Edits the profile's addon list as stored, in one library transaction
    /// (`Library::edit_addons`): no pull or other edit lands between the
    /// read and the write.
    pub(crate) fn edit_addons(
        &self,
        f: impl FnOnce(&mut Vec<AddonRow>) -> Result<(), CoreError>,
    ) -> Result<(), CoreError> {
        self.library().edit_addons(self.profile(), self.clock(), f)
    }
}

/// Device state key of the time installed manifests were last refreshed.
const ADDONS_REFRESHED: &str = "addons_refreshed_ms";
/// D13's removal, recorded before the leave and gone with the wipe (which
/// empties `device_state`) or a join: `debrid` or `keep`.
const REMOVAL: &str = "removal_pending";
/// First run's profile step was answered on this device
/// (`finishProfileStep`): never synced, gone with the wipe.
pub(crate) const PROFILE_STEP: &str = "profile_step";
/// Installed manifests are fetched again at most this often.
const REFRESH_EVERY_MS: u64 = 24 * 60 * 60 * 1000;

/// A library error's kind for logs: never a link, which can carry keys.
fn error_kind(e: &CoreError) -> &'static str {
    match e {
        CoreError::Library(_) => "library",
        _ => "other",
    }
}

/// Row `at`, or every row of the built-in source when it is one of them.
fn together(rows: &[AddonRow], at: usize) -> Vec<usize> {
    let builtin = |row: &AddonRow| {
        crate::turkcealtyazi::is_builtin(
            &row.transport_url,
            manifest_id(&row.manifest_json).as_deref(),
        )
    };
    if !builtin(&rows[at]) {
        return vec![at];
    }
    (0..rows.len()).filter(|&i| builtin(&rows[i])).collect()
}

/// The rows of a default: by manifest id, or still on the default's own
/// link after a refresh changed its id.
pub(crate) fn default_rows(rows: &[AddonRow], d: &defaults::DefaultAddon) -> Vec<usize> {
    (0..rows.len())
        .filter(|&i| {
            rows[i].transport_url == d.url
                || manifest_id(&rows[i].manifest_json).as_deref() == Some(d.manifest.id.as_str())
        })
        .collect()
}

/// Puts a fetched manifest in the list: in place over the row the link
/// names (position, whether it is on and the stored link kept), else at the
/// end, on.
pub(crate) fn put_addon(rows: &mut Vec<AddonRow>, url: &str, manifest_json: String) {
    if let Ok(at) = position(rows, url) {
        rows[at].manifest_json = manifest_json;
        return;
    }
    // A configured copy of a default (its manifest id, another link) takes
    // the row of that default while it still has the default's own link,
    // its place and switch kept: configuring Torrentio or Trakt on the
    // addon's site never leaves two of them. A row the user moved to
    // another link is never touched.
    let default = manifest_id(&manifest_json).and_then(|id| defaults::by_id(&id));
    if let Some(at) = default.and_then(|d| rows.iter().position(|r| r.transport_url == d.url)) {
        rows[at].transport_url = url.to_owned();
        rows[at].manifest_json = manifest_json;
        return;
    }
    rows.push(AddonRow {
        transport_url: url.to_owned(),
        manifest_json,
        position: 0,
        enabled: true,
        // Grants nothing here (`AddonClient::client_for` reads the
        // link); written for older app versions, which still read it.
        allow_private: url::Url::parse(url)
            .ok()
            .and_then(|u| u.host_str().map(mq_http::is_private_host))
            .unwrap_or(false),
    });
}

/// The id in a stored manifest.
fn manifest_id(manifest_json: &str) -> Option<String> {
    #[derive(serde::Deserialize)]
    struct Id {
        id: String,
    }
    serde_json::from_str::<Id>(manifest_json).ok().map(|m| m.id)
}

/// The installed addon a command names (`find_row`).
pub(crate) fn position(rows: &[AddonRow], transport_url: &str) -> Result<usize, CoreError> {
    let canonicals: Vec<String> = rows.iter().map(|r| canonical(&r.transport_url)).collect();
    let rows = rows.iter().zip(&canonicals);
    find_row(
        rows.map(|(r, c)| (r.transport_url.as_str(), c.as_str(), r.enabled)),
        transport_url,
    )
    .ok_or_else(|| CoreError::NotInstalled(redact(transport_url)))
}

/// The row a link names, one rule for the addon commands and Find addons'
/// `installed`: the exact stored link, else a row with the same canonical
/// link (the Stremio importer keeps fragments the lists drop), an enabled
/// one first. Rows are `(stored link, canonical link, enabled)`.
pub(crate) fn find_row<'a>(
    rows: impl IntoIterator<Item = (&'a str, &'a str, bool)>,
    link: &str,
) -> Option<usize> {
    let wanted = canonical(link);
    let (mut same, mut same_on) = (None, None);
    for (at, (stored, canonical, enabled)) in rows.into_iter().enumerate() {
        if stored == link {
            return Some(at);
        }
        if canonical == wanted {
            same.get_or_insert(at);
            if enabled {
                same_on.get_or_insert(at);
            }
        }
    }
    same_on.or(same)
}

/// The canonical form of a link, or the link as given.
pub(crate) fn canonical(transport_url: &str) -> String {
    mq_addons::normalize_transport_url(transport_url)
        .map(|u| u.to_string())
        .unwrap_or_else(|_| transport_url.to_owned())
}

/// A random device id kept in the library on first open.
fn stored_device_id(library: &Library) -> Result<u64, CoreError> {
    if let Some(id) = library
        .sync_state("device_id")?
        .and_then(|s| s.parse().ok())
    {
        return Ok(id);
    }
    let mut bytes = [0u8; 8];
    getrandom::fill(&mut bytes).expect("os randomness");
    // Small ids are left for tests and the Stremio import.
    let id = u64::from_le_bytes(bytes) | (1 << 63);
    library.set_sync_state("device_id", &id.to_string())?;
    Ok(id)
}

/// Transport URLs often carry API keys (debrid tokens in Torrentio configs), so
/// errors that reach a UI or a log show only the redacted form.
fn redact(transport_url: &str) -> String {
    url::Url::parse(transport_url)
        .map(|u| mq_http::redact_url(&u))
        .unwrap_or_else(|_| "<invalid url>".into())
}

/// Persists addon responses in the library database so Home can render from
/// cache on the next launch while it revalidates.
pub(crate) struct LibraryCache(pub(crate) Arc<Library>);

impl CacheStore for LibraryCache {
    fn load(&self, key: &str) -> Option<StoredResponse> {
        let row = self.0.cache_get(key).ok()??;
        let secs = |s: i64| std::time::Duration::from_secs(s.max(0) as u64);
        Some(StoredResponse {
            body: row.body.into(),
            stored_ms: row.stored_ms.max(0) as u64,
            control: CacheControl {
                max_age: secs(row.max_age_s),
                stale_revalidate: secs(row.stale_revalidate_s),
                stale_error: secs(row.stale_error_s),
            },
        })
    }

    fn save(&self, key: &str, value: &StoredResponse, generation: u64) {
        let row = mq_library::CachedResponse {
            body: value.body.to_vec(),
            stored_ms: value.stored_ms as i64,
            max_age_s: value.control.max_age.as_secs() as i64,
            stale_revalidate_s: value.control.stale_revalidate.as_secs() as i64,
            stale_error_s: value.control.stale_error.as_secs() as i64,
        };
        if let Err(e) = self.0.cache_put(key, &row, generation) {
            tracing::warn!("http cache write failed: {e}");
        }
    }

    /// Every open of the data directory shares the library, so a removal
    /// anywhere retires every memory cache's older answers.
    fn generation(&self) -> u64 {
        self.0.removals()
    }
}

/// Tests: live seeders answered instead of the trackers'.
struct FakeSeeders {
    counts: HashMap<String, u32>,
    /// Asks still to answer with nothing.
    misses: u32,
    /// How long each ask takes.
    delay: std::time::Duration,
}

/// No answer came at all: no connection (no network, no route, a name that
/// does not resolve) or none in time.
pub(crate) fn unanswered(error: &AddonError) -> bool {
    use mq_http::HttpError;
    matches!(
        error,
        AddonError::TimedOut | AddonError::Http(HttpError::Timeout(_) | HttpError::Network(_))
    )
}

/// A title's details are not there: the addon has none, or its answer has
/// no meta.
const NO_DETAILS: &str = "Details for this title are not available right now";
/// The addon's answer did not decode.
const UNREADABLE: &str = "Details for this title came in a form Momotus cannot read";

/// The installed addons could not be read from storage: a sentence the
/// title page and Trakt's status show as is, the error to the log only.
fn addons_unread(e: &CoreError) -> String {
    tracing::debug!("installed addons not read: {e}");
    "Your addons could not be read right now".to_owned()
}

/// Why an addon gave no details, in a sentence the title page shows as is:
/// never the addon's name or a status code (the owner's rule); both go to
/// the log only.
fn meta_failure(name: &str, error: &AddonError) -> String {
    use mq_http::HttpError;
    // An HTTP error's text can carry the addon's URL, so only its kind.
    match error {
        AddonError::Http(HttpError::Status { status, .. }) => {
            tracing::debug!("{name} gave no details: status {status}");
        }
        AddonError::Http(h) => tracing::debug!("{name} gave no details: {}", h.kind()),
        other => tracing::debug!("{name} gave no details: {other}"),
    }
    match error {
        AddonError::TimedOut | AddonError::Http(HttpError::Timeout(_)) => {
            "Details for this title took too long to load"
        }
        AddonError::Http(HttpError::Status { status, .. }) => match status {
            404 | 410 => NO_DETAILS,
            401 | 403 => "Access to the details for this title was refused",
            429 => "Too many requests for details right now, try again soon",
            _ => "Details for this title could not load right now",
        },
        AddonError::Http(HttpError::BlockedPrivate(_)) => {
            "The details source points to a private network address"
        }
        AddonError::Http(HttpError::TooLarge { .. } | HttpError::Decode(_)) => UNREADABLE,
        _ => "Details for this title could not be reached",
    }
    .to_owned()
}

/// A list's answer did not decode, or was not a list.
pub(crate) const UNREADABLE_LIST: &str = "This list came in a form Momotus cannot read";

/// Why a catalog gave no list (a Home row, Discover, a search row), in a
/// sentence the apps show as is: never the addon's name, a status code or
/// the HTTP stack's text (the owner's rule); the log keeps the kind.
pub(crate) fn list_failure(error: &AddonError) -> String {
    use mq_http::HttpError;
    match error {
        AddonError::Http(HttpError::Status { status, .. }) => {
            tracing::debug!("a catalog gave no list: status {status}");
        }
        AddonError::Http(h) => tracing::debug!("a catalog gave no list: {}", h.kind()),
        other => tracing::debug!("a catalog gave no list: {other}"),
    }
    match error {
        AddonError::TimedOut | AddonError::Http(HttpError::Timeout(_)) => {
            "This list took too long to load"
        }
        AddonError::Http(HttpError::Status { status, .. }) => match status {
            404 | 410 => "This list is not available right now",
            401 | 403 => "Access to this list was refused",
            429 => "Too many requests for this list right now, try again soon",
            _ => "This list could not load right now",
        },
        AddonError::Http(HttpError::BlockedPrivate(_)) => {
            "This list points to a private network address"
        }
        AddonError::Http(HttpError::TooLarge { .. } | HttpError::Decode(_)) => UNREADABLE_LIST,
        _ => "This list could not be reached",
    }
    .to_owned()
}

/// A list that did not decode, in `UNREADABLE_LIST`'s words; the log keeps
/// the decoder's.
pub(crate) fn unreadable_list(e: impl std::fmt::Display) -> String {
    tracing::debug!("a catalog sent an unreadable list: {e}");
    UNREADABLE_LIST.to_owned()
}

/// The walk-only setting (plans/streaming-window.md 4): debug builds read
/// `walk-window` in the data folder, one or two numbers: the window `W` in
/// bytes for every torrent playback (0 for none, a file that fits then
/// plays whole), and the watchdog's free-space line (700 MB with a window,
/// 480 MB without). Release builds never read it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Walk {
    window: Option<u64>,
    line: u64,
}

impl Walk {
    // mq-rt: native-only
    #[cfg(not(target_arch = "wasm32"))]
    fn read(data_dir: &Path) -> Option<Self> {
        if !cfg!(debug_assertions) {
            return None;
        }
        let text = std::fs::read_to_string(data_dir.join("walk-window")).ok()?;
        Self::parse(&text)
    }

    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    fn parse(text: &str) -> Option<Self> {
        let mut n = text.split_whitespace().map(str::parse::<u64>);
        let window = Some(n.next()?.ok()?).filter(|&w| w > 0);
        let line = match n.next() {
            Some(line) => line.ok()?,
            None if window.is_some() => 700_000_000,
            None => 480_000_000,
        };
        Some(Self { window, line })
    }

    /// The watchdog: every second the free space where torrents are kept,
    /// logged; under the line the process stops, playback and engine with
    /// it (our writes never take free space under the 512 MiB reserve).
    // mq-rt: native-only
    #[cfg(not(target_arch = "wasm32"))]
    fn watch(self, torrent_dir: PathBuf) {
        tracing::info!(window = ?self.window, line = self.line, "walk setting");
        std::thread::spawn(move || {
            loop {
                let mut dir = torrent_dir.as_path();
                while !dir.exists() {
                    match dir.parent() {
                        Some(up) => dir = up,
                        None => break,
                    }
                }
                #[cfg(feature = "torrent")]
                if let Some(free) = mq_engine::free_space(dir) {
                    tracing::info!(free, "walk free space");
                    if free < self.line {
                        tracing::error!(free, line = self.line, "walk watchdog: stopping");
                        std::process::exit(86);
                    }
                }
                std::thread::sleep(Duration::from_secs(1));
            }
        });
    }
}

/// The volume's free space under `dir`, as `statvfs` gives it.
#[cfg(unix)]
fn free_space(dir: &std::path::Path) -> Option<u64> {
    use std::os::unix::ffi::OsStrExt;
    let path = std::ffi::CString::new(dir.as_os_str().as_bytes()).ok()?;
    let mut stat = std::mem::MaybeUninit::<libc::statvfs>::uninit();
    // SAFETY: `path` is NUL terminated and `stat` is a buffer statvfs
    // fills when it returns 0.
    if unsafe { libc::statvfs(path.as_ptr(), stat.as_mut_ptr()) } != 0 {
        return None;
    }
    // SAFETY: statvfs returned 0, so it wrote `stat`.
    let stat = unsafe { stat.assume_init() };
    #[allow(clippy::unnecessary_cast)]
    Some(stat.f_bavail as u64 * stat.f_frsize as u64)
}

#[cfg(not(unix))]
fn free_space(_dir: &std::path::Path) -> Option<u64> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use mq_http::HttpError;

    /// The owner's rule: a list that did not load names no status code and
    /// none of the HTTP stack's text; the log keeps them.
    #[test]
    fn a_failed_list_says_no_status() {
        let status = |status| {
            AddonError::Http(HttpError::Status {
                status,
                body: Default::default(),
                retry_after: None,
            })
        };
        for e in [404, 403, 429, 500, 503, 418].map(status) {
            let line = list_failure(&e);
            assert!(!line.contains(char::is_numeric), "{line}");
        }
        assert_eq!(
            list_failure(&status(404)),
            "This list is not available right now"
        );
        assert_eq!(
            list_failure(&AddonError::TimedOut),
            "This list took too long to load"
        );
        let decode = unreadable_list("expected value at line 1 column 1");
        assert_eq!(decode, UNREADABLE_LIST);
    }

    /// The volume's free space is read in every build, the store's without
    /// the engine too, so a download's space rule always has a figure (code
    /// review r1 M4).
    #[tokio::test]
    #[cfg(unix)]
    async fn free_space_is_read_in_every_build() {
        assert!(free_space(&std::env::temp_dir()).is_some_and(|b| b > 0));
        let core = Core::temporary("default").unwrap();
        assert!(core.free_bytes().is_some());
    }

    /// The walk-only setting: a window and an optional line; no window is
    /// 0; anything else is no setting.
    #[test]
    fn the_walk_setting_reads_a_window_and_a_line() {
        let walk = |w, line| Some(Walk { window: w, line });
        assert_eq!(
            Walk::parse("157286400\n"),
            walk(Some(157_286_400), 700_000_000)
        );
        assert_eq!(Walk::parse("0"), walk(None, 480_000_000));
        assert_eq!(
            Walk::parse("200000000 650000000"),
            walk(Some(200_000_000), 650_000_000)
        );
        assert_eq!(Walk::parse(""), None);
        assert_eq!(Walk::parse("x"), None);
    }

    #[cfg(feature = "torrent")]
    #[test]
    fn the_app_engine_uploads_nothing() {
        let core = Core::temporary("default").unwrap();
        let config = core.engine_config();
        assert!(!config.upload, "the app's engine seeds");
        assert!(config.discovery, "the DHT stays on");
    }

    /// Addons that could not be read give the title page and Trakt's status
    /// a sentence, never the storage error's text.
    #[test]
    fn unread_addons_say_no_raw_error() {
        let e = CoreError::Io(std::io::Error::other("disk I/O error at /data/library.db"));
        let line = addons_unread(&e);
        assert_eq!(line, "Your addons could not be read right now");
    }

    /// A failure's kind names what the apps word, never a status: the
    /// HTTP ones by class, the core's own sentences as `said`.
    #[test]
    fn failures_have_a_kind() {
        let status = |status| {
            CoreError::Addon(AddonError::Http(HttpError::Status {
                status,
                body: Default::default(),
                retry_after: None,
            }))
        };
        let cases = [
            (status(401), "unauthorized"),
            (status(403), "forbidden"),
            (status(404), "notFound"),
            (status(410), "notFound"),
            (status(429), "rateLimited"),
            (status(503), "serverError"),
            (status(418), "httpError"),
            (
                CoreError::Http(HttpError::Timeout(Duration::from_secs(5))),
                "timeout",
            ),
            (CoreError::Addon(AddonError::TimedOut), "timeout"),
            (
                CoreError::Http(HttpError::Network("refused".into())),
                "network",
            ),
            (
                CoreError::Http(HttpError::Decode("eof".into())),
                "unreadable",
            ),
            (
                CoreError::Http(HttpError::BlockedPrivate("10.0.0.1".into())),
                "blockedAddress",
            ),
            (
                CoreError::Addon(AddonError::InvalidTransportUrl(
                    mq_addons::NOT_A_WEB_ADDRESS,
                )),
                "invalidUrl",
            ),
            (
                CoreError::Addon(AddonError::InvalidTransportUrl("no host")),
                "notAddonLink",
            ),
            (
                CoreError::Addon(AddonError::Http(HttpError::Decode("eof".into()))),
                "notAddon",
            ),
            (
                CoreError::Plugins("Kids profiles never run plugins.".into()),
                "said",
            ),
            (CoreError::Trakt("Trakt did not answer".into()), "said"),
            (CoreError::NotLoaded, "failed"),
            (CoreError::Io(std::io::Error::other("disk")), "failed"),
        ];
        for (e, kind) in cases {
            assert_eq!(e.failure_kind(), kind, "{e}");
        }
    }

    #[test]
    fn meta_failures_read_as_sentences() {
        let status = |status| {
            AddonError::Http(HttpError::Status {
                status,
                body: Default::default(),
                retry_after: None,
            })
        };
        let cases = [
            (
                AddonError::TimedOut,
                "Details for this title took too long to load",
            ),
            (
                AddonError::Http(HttpError::Timeout(Duration::from_secs(10))),
                "Details for this title took too long to load",
            ),
            (status(404), NO_DETAILS),
            (status(410), NO_DETAILS),
            (
                status(401),
                "Access to the details for this title was refused",
            ),
            (
                status(403),
                "Access to the details for this title was refused",
            ),
            (
                status(429),
                "Too many requests for details right now, try again soon",
            ),
            (
                status(500),
                "Details for this title could not load right now",
            ),
            (
                status(599),
                "Details for this title could not load right now",
            ),
            (
                status(400),
                "Details for this title could not load right now",
            ),
            (
                AddonError::Http(HttpError::BlockedPrivate("10.0.0.1".into())),
                "The details source points to a private network address",
            ),
            (
                AddonError::Http(HttpError::TooLarge { limit: 1 }),
                UNREADABLE,
            ),
            (AddonError::Http(HttpError::Decode("x".into())), UNREADABLE),
            (
                AddonError::Http(HttpError::Network("dns".into())),
                "Details for this title could not be reached",
            ),
            (
                AddonError::Http(HttpError::InvalidUrl("x".into())),
                "Details for this title could not be reached",
            ),
            (
                AddonError::LegacyTransport,
                "Details for this title could not be reached",
            ),
            (
                AddonError::InvalidTransportUrl("no scheme"),
                "Details for this title could not be reached",
            ),
        ];
        for (error, words) in cases {
            let said = meta_failure("Cinemeta", &error);
            assert_eq!(said, words);
            // Never the addon's name or a status code (the owner's rule).
            assert!(!said.contains("Cinemeta"), "{said}");
            assert!(!said.chars().any(|c| c.is_ascii_digit()), "{said}");
        }
    }
}
