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
use mq_runtime::prepare::{
    fetches_started, playing_at, prepare, preparing, set_times_for_tests, starting,
};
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
    let engine = start_on(core.torrent_dir()).await;
    core.set_torrent_engine(engine.clone());
    engine
}

/// An engine over `dir` on loopback, once the one before let go of it.
async fn start_on(dir: &Path) -> Engine {
    let http = mq_http::HttpClient::new(mq_http::ClientConfig::default()).unwrap();
    let config = || EngineConfig {
        discovery: false,
        dwh: true,
        upload: false,
        ..EngineConfig::new(dir, http.torrent_scope(&[Ipv4Addr::LOCALHOST.into()]))
    };
    for _ in 0..100 {
        if let Ok(engine) = Engine::start(config()).await {
            return engine;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    Engine::start(config()).await.unwrap()
}

/// The stream memory of `item` naming `file` of `s`, as a play of it here
/// left it.
fn remember(core: &Core, s: &support::Swarm, item: &str, file: usize) {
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
    remember(core, s, item, file);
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

/// The torrent and file of `s` once a progress row of `item` stands at
/// `permille` of its duration.
fn resume_at(core: &Core, item: &str, permille: i64) {
    let p = mq_library::ProgressRow {
        video_id: item,
        item_id: item,
        position_ms: permille * 1_000,
        duration_ms: 1_000_000,
        updated_ms: 5,
    };
    core.library().set_progress(OWNER, p, &core.hlc()).unwrap();
}

/// Play's start at 0 comes in (its blocking window and the index), then
/// the torrent pauses; held, a second ask fetches nothing.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_start_is_fetched_then_the_torrent_pauses() {
    let s = support::swarm(true).await;
    let dir = tempfile::tempdir().unwrap();
    let core = open(dir.path());
    let engine = engine(&core).await;
    let (t, file) = played(&core, &engine, &s, "tt1", &[s.seeder_addr]).await;
    let hash = s.info_hash.to_ascii_lowercase();
    assert!(!engine.cached(&hash, file, 0).await.unwrap().ready);

    prepare(&core, "movie", "tt1", "tt1").await;
    until("the fetch ended", || async { preparing(&core).is_none() }).await;
    assert!(engine.cached(&hash, file, 0).await.unwrap().ready);
    assert!(engine.held_ahead(t, file, 0).await >= engine.blocking_bytes());
    until("the pause", || paused(&engine, t)).await;

    prepare(&core, "movie", "tt1", "tt1").await;
    assert_eq!(preparing(&core), None, "held already");
    assert!(paused(&engine, t).await);
}

/// A saved resume: Play's point there and its head are what is fetched,
/// and nothing between them.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_saved_resume_fetches_its_point_and_the_head() {
    let s = support::swarm_big(24 << 20, 256 * 1024).await;
    let dir = tempfile::tempdir().unwrap();
    let core = open(dir.path());
    let engine = engine(&core).await;
    let (t, file) = played(&core, &engine, &s, "tt1", &[s.seeder_addr]).await;
    resume_at(&core, "tt1", 600);
    let len = s.movie.len() as u64;
    let at = len * 6 / 10;
    let hash = s.info_hash.to_ascii_lowercase();

    prepare(&core, "movie", "tt1", "tt1").await;
    until("the fetch ended", || async { preparing(&core).is_none() }).await;
    let blocking = engine.blocking_bytes();
    assert!(
        engine.cached(&hash, file, at).await.unwrap().ready,
        "the resume"
    );
    assert!(
        engine.held_ahead(t, file, at).await >= blocking,
        "the point"
    );
    assert!(engine.held_ahead(t, file, 0).await >= blocking, "the head");
    assert_eq!(engine.held_ahead(t, file, len * 3 / 10).await, 0, "between");
    until("the pause", || paused(&engine, t)).await;
}

/// No details kept and none loaded: nothing is asked, no engine starts.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_torrent_with_no_details_here_is_never_added() {
    let dir = tempfile::tempdir().unwrap();
    let core = open(dir.path());
    let memory = serde_json::json!({
        "key": "k",
        "torrent": {"hash": "a".repeat(40), "file": 0, "len": 1_000_000, "videoId": "tt1"},
    });
    core.library()
        .set_stream_memory(OWNER, "tt1", None, &memory.to_string(), core.clock())
        .unwrap();
    prepare(&core, "movie", "tt1", "tt1").await;
    assert_eq!(preparing(&core), None);
    assert!(!core.engine_started());
}

/// A fetch with no peer gives up, pauses, and is not asked again until its
/// backoff ends.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_fetch_that_gives_up_backs_off() {
    let s = support::swarm(true).await;
    let dir = tempfile::tempdir().unwrap();
    let core = open(dir.path());
    let engine = engine(&core).await;
    let (t, _) = played(&core, &engine, &s, "tt1", &[]).await;
    set_times_for_tests(&core, Duration::from_secs(1), Duration::from_secs(3600));

    prepare(&core, "movie", "tt1", "tt1").await;
    until("it runs", || running(&engine, t)).await;
    until("it gave up", || async { preparing(&core).is_none() }).await;
    until("the pause", || paused(&engine, t)).await;
    prepare(&core, "movie", "tt1", "tt1").await;
    assert_eq!(preparing(&core), None, "backed off");

    set_times_for_tests(&core, Duration::from_secs(1), Duration::ZERO);
    prepare(&core, "movie", "tt1", "tt1").await;
    assert!(preparing(&core).is_some(), "the backoff ended");
}

/// A play whose readahead is short of its target holds the fetch; once it
/// is held the fetch goes on.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_play_short_of_its_readahead_holds_the_fetch() {
    let (a, b) = (
        support::swarm(true).await,
        support::swarm_big(3 << 20, 256 * 1024).await,
    );
    let dir = tempfile::tempdir().unwrap();
    let core = open(dir.path());
    let engine = engine(&core).await;
    // The play: `a`'s movie at its start, its rate set as a playback's.
    let ta = engine
        .add_magnet(&a.info_hash, &[], &[a.seeder_addr])
        .await
        .unwrap();
    let fa = engine
        .select_file(ta, OWNER, &mq_engine::FileHint::Name("movie.mkv".into()))
        .await
        .unwrap();
    engine.set_rate(ta, fa, 20_000, false).await.unwrap();
    until("the readahead target", || async {
        engine.stats(ta).await.unwrap().readahead_bytes.is_some()
    })
    .await;
    let play = playing_at(&core, ta, (fa, 0, a.movie.len() as u64), Vec::new());
    let (tb, fb) = played(&core, &engine, &b, "tt2", &[b.seeder_addr]).await;
    let hash = b.info_hash.to_ascii_lowercase();

    prepare(&core, "movie", "tt2", "tt2").await;
    // Past the 5 s a play near its target may hold a waiting fetch.
    tokio::time::sleep(Duration::from_millis(6500)).await;
    assert_eq!(
        engine.held_ahead(tb, fb, 0).await,
        0,
        "held while the play is short"
    );
    assert!(preparing(&core).is_some());

    // The play's readahead comes in: the fetch goes on.
    let reader = engine.open_reader(ta, OWNER, fa).await.unwrap();
    let mut whole = reader.range(0, None).await.unwrap();
    tokio::io::copy(&mut whole, &mut tokio::io::sink())
        .await
        .unwrap();
    drop(whole);
    until("the fetch ended", || async { preparing(&core).is_none() }).await;
    assert!(engine.cached(&hash, fb, 0).await.unwrap().ready);
    drop(play);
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

/// Incognito beginning, a switch to a kids profile and a kids profile's
/// ask stop what runs; neither prepares.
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
    assert_eq!(preparing(&core), None);
    until("paused as Incognito began", || paused(&engine, t)).await;
    prepare(&incognito, "movie", "tt1", "tt1").await;
    assert_eq!(preparing(&core), None, "none in Incognito");
    incognito.end_incognito();

    core.set_pin(OWNER, Some("4826"), None).await.unwrap();
    let kid = core.for_profile(&core.create_kids_profile("Kid", "fox").unwrap());
    core.make_active().unwrap();
    prepare(&core, "movie", "tt1", "tt1").await;
    until("it runs", || running(&engine, t)).await;
    kid.make_active().unwrap();
    assert_eq!(preparing(&core), None);
    until("paused at the switch", || paused(&engine, t)).await;
    prepare(&kid, "movie", "tt1", "tt1").await;
    assert_eq!(preparing(&core), None, "none on a kids profile");
}

/// After a relaunch, with nothing loaded: the torrent comes from its kept
/// details, no peer is asked, and what Play waits on at the resume and the
/// head is held (verified here from what the folder already holds, its
/// bitfield lost).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn after_a_relaunch_the_kept_details_are_enough() {
    let s = support::swarm_big(24 << 20, 256 * 1024).await;
    let dir = tempfile::tempdir().unwrap();
    let core = open(dir.path());
    let hash = s.info_hash.to_ascii_lowercase();
    // The play before the relaunch: the whole file in the folder.
    let file = {
        let first = start_on(core.torrent_dir()).await;
        let t = first
            .add_magnet(&s.info_hash, &[], &[s.seeder_addr])
            .await
            .unwrap();
        let file = first
            .select_file(t, OWNER, &mq_engine::FileHint::Name("movie.mkv".into()))
            .await
            .unwrap();
        let reader = first.open_reader(t, OWNER, file).await.unwrap();
        let mut whole = reader.range(0, None).await.unwrap();
        tokio::io::copy(&mut whole, &mut tokio::io::sink())
            .await
            .unwrap();
        file
    };
    let engine = engine(&core).await;
    let _ = std::fs::remove_file(core.torrent_dir().join(&hash).with_extension("have"));
    remember(&core, &s, "tt1", file);
    resume_at(&core, "tt1", 600);
    let at = s.movie.len() as u64 * 6 / 10;
    assert!(!engine.cached(&hash, file, at).await.unwrap().ready);

    prepare(&core, "movie", "tt1", "tt1").await;
    until("the fetch ended", || async { preparing(&core).is_none() }).await;
    let t = engine.add_known(&hash).await.expect("loaded");
    let blocking = engine.blocking_bytes();
    assert!(
        engine.cached(&hash, file, at).await.unwrap().ready,
        "the resume"
    );
    assert!(
        engine.held_ahead(t, file, at).await >= blocking,
        "the point"
    );
    assert!(engine.held_ahead(t, file, 0).await >= blocking, "the head");
    assert_eq!(engine.connections(), (0, 0), "no peer asked");
    assert_eq!(engine.stats(t).await.unwrap().peers, 0);
}

/// A torrent a playback may move to is the playback's: the lane leaves it.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_plays_own_torrent_is_left_to_it() {
    let s = support::swarm(true).await;
    let dir = tempfile::tempdir().unwrap();
    let core = open(dir.path());
    let engine = engine(&core).await;
    let (t, file) = played(&core, &engine, &s, "tt1", &[s.seeder_addr]).await;
    let hash = s.info_hash.to_ascii_lowercase();
    let play = playing_at(
        &core,
        t,
        (file, 0, s.movie.len() as u64),
        vec![hash.clone()],
    );

    prepare(&core, "movie", "tt1", "tt1").await;
    until("it left", || async { preparing(&core).is_none() }).await;
    assert_eq!(
        engine.stats(t).await.unwrap().pieces_total,
        0,
        "never chosen"
    );
    assert!(!engine.cached(&hash, file, 0).await.unwrap().ready);
    drop(play);
}

/// Two asks at once for one torrent start one fetch.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn two_asks_at_once_start_one_fetch() {
    let s = support::swarm(true).await;
    let dir = tempfile::tempdir().unwrap();
    let core = open(dir.path());
    let engine = engine(&core).await;
    played(&core, &engine, &s, "tt1", &[]).await;

    tokio::join!(
        prepare(&core, "movie", "tt1", "tt1"),
        prepare(&core, "movie", "tt1", "tt1"),
    );
    assert_eq!(fetches_started(&core), 1);
    assert!(preparing(&core).is_some());
}
