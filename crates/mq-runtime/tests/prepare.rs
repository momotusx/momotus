//! The prepare lane (plans/idle-prefetch.md 2.2, 2.3.1, 4): a title played
//! here before gets its resume's start fetched while the device is idle,
//! one torrent at a time; a start pauses it within 100 ms, and a metered
//! link, Incognito, a kids profile or the setting off stop it. A real
//! engine over the device's own torrent folder, on loopback.

#[path = "../../mq-engine/tests/support/mod.rs"]
#[allow(dead_code)]
mod support;

use std::net::{Ipv4Addr, SocketAddr};
use std::path::Path;
use std::time::{Duration, Instant};

use mq_engine::{Engine, EngineConfig, TorrentHandle};
use mq_library::OWNER;
use mq_runtime::downloads::Link;
use mq_runtime::prepare::{prepare, preparing, starting};
use mq_runtime::{Core, CoreConfig};

fn open(dir: &Path) -> Core {
    let core = Core::open(CoreConfig {
        data_dir: dir.to_path_buf(),
        profile_id: OWNER.into(),
        device_id: 0,
    })
    .unwrap();
    // Incognito copies an addon list.
    let row = mq_library::AddonRow {
        transport_url: "http://127.0.0.1:9/manifest.json".into(),
        manifest_json: r#"{"id":"x","version":"1.0.0","name":"X","resources":[],"types":[]}"#
            .into(),
        position: 0,
        enabled: true,
        allow_private: true,
    };
    core.library()
        .set_addons(OWNER, &[row], core.clock())
        .unwrap();
    // The app told the network: unmetered.
    core.downloads().set_link(Link::default());
    core
}

/// The device's engine over `<data_dir>/torrents`, on loopback.
async fn engine(core: &Core) -> Engine {
    let http = mq_http::HttpClient::new(mq_http::ClientConfig::default()).unwrap();
    let config = EngineConfig {
        discovery: false,
        dwh: true,
        upload: false,
        ..EngineConfig::new(
            core.torrent_dir(),
            http.torrent_scope(&[Ipv4Addr::LOCALHOST.into()]),
        )
    };
    let engine = Engine::start(config).await.unwrap();
    core.set_torrent_engine(engine.clone());
    engine
}

/// `s`'s torrent known to the engine, dialing `peers` (none: its fetch
/// waits forever), and the stream memory of `item` naming its movie, as a
/// play of it here left it. The torrent and its movie's index.
async fn played(
    core: &Core,
    engine: &Engine,
    s: &support::Swarm,
    item: &str,
    peers: &[SocketAddr],
) -> (TorrentHandle, usize) {
    let t = engine
        .add_torrent_bytes(s.torrent.clone(), peers)
        .await
        .unwrap();
    let files = engine.files(t).unwrap();
    let file = files
        .iter()
        .position(|f| f.path.ends_with("movie.mkv"))
        .unwrap();
    let memory = serde_json::json!({
        "key": format!("k-{item}"),
        "torrent": {
            "hash": s.info_hash.to_ascii_lowercase(),
            "file": file,
            "len": s.movie.len(),
            "videoId": item,
        },
    });
    core.library()
        .set_stream_memory(OWNER, item, None, &memory.to_string(), core.clock())
        .unwrap();
    (t, file)
}

async fn paused(engine: &Engine, t: TorrentHandle) -> bool {
    engine.stats(t).await.unwrap().paused
}

/// Live (its file chosen) and running.
async fn running(engine: &Engine, t: TorrentHandle) -> bool {
    let s = engine.stats(t).await.unwrap();
    s.pieces_total > 0 && !s.paused
}

/// Waits up to 10 s for `done`.
async fn until<F: std::future::Future<Output = bool>>(what: &str, done: impl Fn() -> F) {
    for _ in 0..500 {
        if done().await {
            return;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("waited 10 s for {what}");
}

/// The resume's start and the file's tail come in, then the torrent
/// pauses; held, a second call fetches nothing.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_resume_is_fetched_then_the_torrent_pauses() {
    let s = support::swarm(true).await;
    let dir = tempfile::tempdir().unwrap();
    let core = open(dir.path());
    let engine = engine(&core).await;
    let (t, file) = played(&core, &engine, &s, "tt1", &[s.seeder_addr]).await;
    let hash = s.info_hash.to_ascii_lowercase();
    assert!(!engine.cached(&hash, file, 0).await.unwrap().ready);

    prepare(&core, "movie", "tt1", "tt1").await;
    until("the start held", || async {
        engine.cached(&hash, file, 0).await.unwrap().ready
    })
    .await;
    until("the pause", || paused(&engine, t)).await;
    until("the fetch ended", || async { preparing(&core).is_none() }).await;
    let len = s.movie.len() as u64;
    assert!(engine.held_ahead(t, file, len - (4 << 20)).await >= 4 << 20);

    prepare(&core, "movie", "tt1", "tt1").await;
    assert_eq!(preparing(&core), None, "held already");
    assert!(paused(&engine, t).await);
}

/// A second title replaces the first: its torrent pauses, never two run.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn never_two_prepared_torrents() {
    let (a, b) = (
        support::swarm(true).await,
        support::swarm_big(3 << 20, 256 * 1024).await,
    );
    let dir = tempfile::tempdir().unwrap();
    let core = open(dir.path());
    let engine = engine(&core).await;
    let (ta, _) = played(&core, &engine, &a, "tt1", &[]).await;
    let (tb, _) = played(&core, &engine, &b, "tt2", &[]).await;

    prepare(&core, "movie", "tt1", "tt1").await;
    until("the first runs", || running(&engine, ta)).await;
    prepare(&core, "movie", "tt2", "tt2").await;
    assert_eq!(preparing(&core), Some(b.info_hash.to_ascii_lowercase()));
    until("the second runs", || running(&engine, tb)).await;
    until("the first paused", || paused(&engine, ta)).await;
    assert!(running(&engine, tb).await);
}

/// A start pauses the prepared torrent within 100 ms; once it ends the
/// fetch goes on.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_start_pauses_it_within_100_ms() {
    let s = support::swarm(true).await;
    let dir = tempfile::tempdir().unwrap();
    let core = open(dir.path());
    let engine = engine(&core).await;
    let (t, _) = played(&core, &engine, &s, "tt1", &[]).await;

    prepare(&core, "movie", "tt1", "tt1").await;
    until("it runs", || running(&engine, t)).await;
    let begun = Instant::now();
    let start = starting(&core);
    while !paused(&engine, t).await {
        assert!(begun.elapsed() < Duration::from_secs(5), "never paused");
        tokio::time::sleep(Duration::from_millis(2)).await;
    }
    let took = begun.elapsed();
    assert!(took <= Duration::from_millis(100), "paused after {took:?}");
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(
        paused(&engine, t).await,
        "stays paused while the start runs"
    );
    assert!(preparing(&core).is_some(), "waits, not given up");

    drop(start);
    until("it runs again", || running(&engine, t)).await;
}

/// A metered link stops a fetch and starts none; the setting off stops it
/// for good.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_metered_link_and_the_setting_stop_it() {
    let s = support::swarm(true).await;
    let dir = tempfile::tempdir().unwrap();
    let core = open(dir.path());
    let engine = engine(&core).await;
    let (t, _) = played(&core, &engine, &s, "tt1", &[]).await;
    let metered = Link {
        metered: true,
        ..Link::default()
    };

    core.downloads().set_link(metered);
    prepare(&core, "movie", "tt1", "tt1").await;
    assert_eq!(preparing(&core), None, "none on mobile data");

    core.downloads().set_link(Link::default());
    prepare(&core, "movie", "tt1", "tt1").await;
    until("it runs", || running(&engine, t)).await;
    core.downloads().set_link(metered);
    until("paused on mobile data", || paused(&engine, t)).await;
    core.downloads().set_link(Link::default());
    until("it runs again", || running(&engine, t)).await;

    core.downloads()
        .set_settings(None, None, Some(false))
        .unwrap();
    until("paused with the setting off", || paused(&engine, t)).await;
    assert_eq!(preparing(&core), None);
    prepare(&core, "movie", "tt1", "tt1").await;
    assert_eq!(preparing(&core), None, "none with the setting off");
}

/// Incognito and a kids profile never prepare, and stop what runs.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn incognito_and_kids_profiles_stop_it() {
    let s = support::swarm(true).await;
    let dir = tempfile::tempdir().unwrap();
    let core = open(dir.path());
    let engine = engine(&core).await;
    let (t, _) = played(&core, &engine, &s, "tt1", &[]).await;

    prepare(&core, "movie", "tt1", "tt1").await;
    until("it runs", || running(&engine, t)).await;
    let incognito = core.open_incognito().unwrap();
    prepare(&incognito, "movie", "tt1", "tt1").await;
    assert_eq!(preparing(&core), None);
    until("paused for Incognito", || paused(&engine, t)).await;
    incognito.end_incognito();

    core.set_pin(OWNER, Some("4826"), None).await.unwrap();
    let kid = core.for_profile(&core.create_kids_profile("Kid", "fox").unwrap());
    prepare(&core, "movie", "tt1", "tt1").await;
    until("it runs", || running(&engine, t)).await;
    prepare(&kid, "movie", "tt1", "tt1").await;
    assert_eq!(preparing(&core), None);
    until("paused for the kids profile", || paused(&engine, t)).await;
}
