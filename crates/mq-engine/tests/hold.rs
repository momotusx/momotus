//! Holds (plans/m11-kids.md 4.4): a torrent paused because its title left a
//! kids list wakes for none of that profile's ranges or file choices until
//! an authorization newer than the hold lifts it, whichever of the two calls
//! comes first. Other profiles' reads and choices ignore the hold, and a
//! torrent another profile has a claim on keeps running.

mod support;

use std::time::Duration;

use mq_engine::{Engine, EngineConfig, EngineError, FileHint, TorrentHandle};
use tokio::io::AsyncReadExt;

const KID: &str = "kid";
const OWNER: &str = "default";

async fn read(
    engine: &Engine,
    t: TorrentHandle,
    profile: &str,
    file: usize,
) -> Result<Vec<u8>, EngineError> {
    let reader = engine.open_reader(t, profile, file).await?;
    let mut range = reader.range(0, Some(64 * 1024)).await?;
    range.ready().await?;
    let mut out = Vec::new();
    range.read_to_end(&mut out).await?;
    Ok(out)
}

async fn held(engine: &Engine, t: TorrentHandle) -> bool {
    engine.stats(t).await.unwrap().held
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_held_torrent_wakes_only_for_a_newer_authorization() {
    let s = support::swarm(true).await;
    let run = async {
        let engine = &s.leecher;
        let t = engine
            .add_magnet(&s.info_hash, &[], &[s.seeder_addr])
            .await
            .unwrap();
        let file = engine
            .select_file(t, KID, &FileHint::Name("movie.mkv".into()))
            .await
            .unwrap();
        assert_eq!(
            read(engine, t, KID, file).await.unwrap(),
            s.movie[..64 * 1024]
        );

        // Taken off the list at generation 5: paused at once and held.
        assert!(engine.pause_now(t, KID, 5).await.unwrap());
        let stats = engine.stats(t).await.unwrap();
        assert!(stats.paused && stats.held, "{stats:?}");
        assert!(matches!(
            read(engine, t, KID, file).await,
            Err(EngineError::Held)
        ));
        assert!(matches!(
            engine.select_file(t, KID, &FileHint::Largest).await,
            Err(EngineError::Held)
        ));
        // An authorization read before the removal lifts nothing.
        assert!(!engine.release_hold(t, KID, 5).await.unwrap());
        assert!(held(engine, t).await);
        // Allowed again (generation 6): the next range wakes it.
        assert!(engine.release_hold(t, KID, 6).await.unwrap());
        assert_eq!(
            read(engine, t, KID, file).await.unwrap(),
            s.movie[..64 * 1024]
        );

        // The other order: a pause read at 6, before the re-allow that the
        // authorization at 7 saw, lands late and is ignored.
        assert!(engine.release_hold(t, KID, 7).await.unwrap());
        assert!(!engine.pause_now(t, KID, 6).await.unwrap());
        assert!(!held(engine, t).await);
        assert_eq!(
            read(engine, t, KID, file).await.unwrap(),
            s.movie[..64 * 1024]
        );
        // A removal after it holds again.
        assert!(engine.pause_now(t, KID, 8).await.unwrap());
        assert!(held(engine, t).await);
    };
    tokio::time::timeout(Duration::from_secs(90), run)
        .await
        .expect("finished in time");
}

/// A handle held before its file was ever chosen (a removal during a
/// playback's setup) never starts.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_torrent_held_during_setup_never_starts() {
    let s = support::swarm(true).await;
    let run = async {
        let engine = &s.leecher;
        let t = engine
            .add_magnet(&s.info_hash, &[], &[s.seeder_addr])
            .await
            .unwrap();
        assert!(engine.pause_now(t, KID, 3).await.unwrap());
        assert!(matches!(
            engine.select_file(t, KID, &FileHint::Largest).await,
            Err(EngineError::Held)
        ));
        assert!(matches!(
            engine.open_reader(t, KID, 1).await,
            Err(EngineError::Held)
        ));
        assert_eq!(engine.stats(t).await.unwrap().downloaded_bytes, 0);
    };
    tokio::time::timeout(Duration::from_secs(60), run)
        .await
        .expect("finished in time");
}

/// The kid's hold binds the kid only: the owner, playing the same release
/// at the same generation, chooses its file and reads; while the owner has
/// a claim the torrent is not paused at all.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_hold_binds_only_its_own_profile() {
    let s = support::swarm(true).await;
    let run = async {
        let engine = &s.leecher;
        let t = engine
            .add_magnet(&s.info_hash, &[], &[s.seeder_addr])
            .await
            .unwrap();
        let movie = FileHint::Name("movie.mkv".into());
        let file = engine.select_file(t, KID, &movie).await.unwrap();
        let claim = engine.claim(t, OWNER).unwrap();
        assert_eq!(
            read(engine, t, OWNER, file).await.unwrap(),
            s.movie[..64 * 1024]
        );

        // The owner is playing: the kid's hold leaves the torrent running.
        assert!(engine.pause_now(t, KID, 5).await.unwrap());
        let stats = engine.stats(t).await.unwrap();
        assert!(stats.held && !stats.paused, "{stats:?}");
        assert!(matches!(
            read(engine, t, KID, file).await,
            Err(EngineError::Held)
        ));
        let via_claim = claim.open_reader(file).await.unwrap();
        let mut range = via_claim.range(0, Some(1024)).await.unwrap();
        range.ready().await.unwrap();
        // The owner's own check at the same generation is not refused.
        assert!(engine.release_hold(t, OWNER, 5).await.unwrap());
        assert!(held(engine, t).await, "the kid's hold stays");
        drop((range, via_claim, claim));

        // No other claim: a hold pauses it at once; the owner's next read
        // wakes it all the same, the kid's does not.
        assert!(engine.pause_now(t, KID, 6).await.unwrap());
        assert!(engine.stats(t).await.unwrap().paused);
        assert_eq!(engine.select_file(t, OWNER, &movie).await.unwrap(), file);
        assert_eq!(
            read(engine, t, OWNER, file).await.unwrap(),
            s.movie[..64 * 1024]
        );
        assert!(!engine.stats(t).await.unwrap().paused);
        assert!(matches!(
            engine.select_file(t, KID, &movie).await,
            Err(EngineError::Held)
        ));
    };
    tokio::time::timeout(Duration::from_secs(90), run)
        .await
        .expect("finished in time");
}

/// Up Next opens the next episode from the pack the current one plays, and
/// gives up on it (its head was late): the torrent and its files stay, and
/// the playing episode reads on. Once it ends, the removal goes through.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_open_that_gives_up_leaves_a_torrent_another_playback_claims() {
    let s = support::swarm(true).await;
    let run = async {
        let engine = &s.leecher;
        let t = engine
            .add_magnet(&s.info_hash, &[], &[s.seeder_addr])
            .await
            .unwrap();
        let playing = engine.claim(t, OWNER).unwrap();
        let movie = engine
            .select_file(t, OWNER, &FileHint::Name("movie.mkv".into()))
            .await
            .unwrap();
        let reader = playing.open_reader(movie).await.unwrap();
        assert_eq!(
            read(engine, t, OWNER, movie).await.unwrap(),
            s.movie[..64 * 1024]
        );

        let next = engine.claim(t, OWNER).unwrap();
        let other = engine
            .select_file(t, OWNER, &FileHint::Name("a.nfo".into()))
            .await
            .unwrap();
        assert_ne!(other, movie);
        drop(next);
        assert!(matches!(
            engine.remove(t, false).await,
            Err(EngineError::Claimed)
        ));

        let (a, b) = (3 << 20, (3 << 20) + 64 * 1024);
        let mut range = reader.range(a as u64, Some(b as u64)).await.unwrap();
        range.ready().await.unwrap();
        let mut out = Vec::new();
        range.read_to_end(&mut out).await.unwrap();
        assert!(out == s.movie[a..b], "the playing episode reads on");

        drop((range, reader, playing));
        engine.remove(t, false).await.unwrap();
        assert!(matches!(
            engine.stats(t).await,
            Err(EngineError::UnknownTorrent)
        ));
    };
    tokio::time::timeout(Duration::from_secs(90), run)
        .await
        .expect("finished in time");
}

/// The disk budget evicts idle torrents, never a claimed one: a playback
/// paused with no range open keeps its torrent. Unclaimed, the next
/// maintenance round (every 5 s) evicts it.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_disk_budget_never_evicts_a_claimed_torrent() {
    let s = support::swarm(true).await;
    let run = async {
        let dir = tempfile::tempdir().unwrap();
        let http = mq_http::HttpClient::new(mq_http::ClientConfig::default()).unwrap();
        let ip = std::net::Ipv4Addr::LOCALHOST.into();
        let engine = Engine::start(EngineConfig {
            discovery: false,
            cache_budget_bytes: 1,
            ..EngineConfig::new(dir.path(), http.torrent_scope(&[ip]))
        })
        .await
        .unwrap();
        let t = engine
            .add_magnet(&s.info_hash, &[], &[s.seeder_addr])
            .await
            .unwrap();
        let claim = engine.claim(t, OWNER).unwrap();
        let movie = engine
            .select_file(t, OWNER, &FileHint::Name("movie.mkv".into()))
            .await
            .unwrap();
        assert_eq!(
            read(&engine, t, OWNER, movie).await.unwrap(),
            s.movie[..64 * 1024]
        );

        tokio::time::sleep(Duration::from_secs(11)).await;
        assert!(
            engine.stats(t).await.is_ok(),
            "a claimed torrent was evicted"
        );
        // Its folder is no leftover either (engine review r3, P3-4).
        assert!(
            dir.path().join(&s.info_hash).exists(),
            "a claimed torrent's folder went as a leftover"
        );

        drop(claim);
        for _ in 0..30 {
            if engine.stats(t).await.is_err() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
        assert!(matches!(
            engine.stats(t).await,
            Err(EngineError::UnknownTorrent)
        ));
    };
    tokio::time::timeout(Duration::from_secs(90), run)
        .await
        .expect("finished in time");
}

/// A claim that lands while the disk budget is about to evict the torrent
/// keeps it (engine review r1, P3): the eviction stops after its first
/// check (the test hook), the torrent is claimed, then it goes on, and the
/// check under the torrents lock sees the claim.
#[cfg(feature = "test-hooks")]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_claim_during_an_eviction_keeps_the_torrent() {
    let s = support::swarm(true).await;
    let run = async {
        let dir = tempfile::tempdir().unwrap();
        let http = mq_http::HttpClient::new(mq_http::ClientConfig::default()).unwrap();
        let ip = std::net::Ipv4Addr::LOCALHOST.into();
        let engine = Engine::start(EngineConfig {
            discovery: false,
            cache_budget_bytes: 1,
            ..EngineConfig::new(dir.path(), http.torrent_scope(&[ip]))
        })
        .await
        .unwrap();
        // No round stops before the range closes: the file is read, or has
        // no bytes yet.
        let evicting = mq_engine::test_hooks::hold_evictions(&engine);
        let t = engine
            .add_magnet(&s.info_hash, &[], &[s.seeder_addr])
            .await
            .unwrap();
        let movie = engine
            .select_file(t, OWNER, &FileHint::Name("movie.mkv".into()))
            .await
            .unwrap();
        assert_eq!(
            read(&engine, t, OWNER, movie).await.unwrap(),
            s.movie[..64 * 1024]
        );
        tokio::time::timeout(Duration::from_secs(15), evicting.reached())
            .await
            .expect("no eviction round came");
        let claim = engine.claim(t, OWNER).unwrap();
        evicting.open();
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert!(
            engine.stats(t).await.is_ok(),
            "a torrent claimed during its eviction was removed"
        );
        drop(claim);
    };
    tokio::time::timeout(Duration::from_secs(60), run)
        .await
        .expect("finished in time");
}

/// A selection and an eviction round never wait on each other: the round
/// holds the round lock while it takes the evicted torrent's `live`, so
/// `select_file` no longer holds `live` while it waits for the round (engine
/// review r4, P3-1; the CLI selects before it claims). The round stops at
/// the hook with the unclaimed torrent picked; the selection starts, then
/// the round goes on.
#[cfg(feature = "test-hooks")]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_selection_never_waits_on_the_round_evicting_it() {
    let s = support::swarm(true).await;
    let run = async {
        let dir = tempfile::tempdir().unwrap();
        let http = mq_http::HttpClient::new(mq_http::ClientConfig::default()).unwrap();
        let ip = std::net::Ipv4Addr::LOCALHOST.into();
        let engine = Engine::start(EngineConfig {
            discovery: false,
            cache_budget_bytes: 1,
            ..EngineConfig::new(dir.path(), http.torrent_scope(&[ip]))
        })
        .await
        .unwrap();
        let evicting = mq_engine::test_hooks::hold_evictions(&engine);
        let t = engine
            .add_magnet(&s.info_hash, &[], &[s.seeder_addr])
            .await
            .unwrap();
        // Bytes from an earlier run make it a candidate.
        let folder = dir.path().join(&s.info_hash);
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("earlier.bin"), vec![1u8; 64 << 10]).unwrap();
        tokio::time::timeout(Duration::from_secs(15), evicting.reached())
            .await
            .expect("no eviction round came");
        let select = tokio::spawn({
            let engine = engine.clone();
            async move { engine.select_file(t, OWNER, &FileHint::Largest).await }
        });
        tokio::time::sleep(Duration::from_millis(300)).await;
        evicting.open();
        let done = tokio::time::timeout(Duration::from_secs(10), select).await;
        assert!(
            done.is_ok(),
            "the selection and the round waited on each other"
        );
    };
    tokio::time::timeout(Duration::from_secs(60), run)
        .await
        .expect("finished in time");
}

/// Torrent folders an earlier launch left count against the disk budget
/// from the start, the least recently changed first; a folder that is no
/// torrent's stays (engine review r2, P2-4: they were never evicted). An
/// evicted folder's have-bitfield goes with it; a torrent folder an
/// interrupted round set aside goes, a set-aside name that is no
/// torrent's stays (engine review r3, P2-2 and P3-2).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_disk_budget_evicts_what_earlier_launches_left() {
    let dir = tempfile::tempdir().unwrap();
    let older = dir.path().join("1".repeat(40));
    let newer = dir.path().join("2".repeat(40));
    let other = dir.path().join("notes");
    let now = std::time::SystemTime::now();
    let older_have = dir.path().join(format!("{}.have", "1".repeat(40)));
    std::fs::write(&older_have, [0u8; 4]).unwrap();
    let trash = dir.path().join(format!("{}.evicted", "3".repeat(40)));
    let not_trash = dir.path().join("notes.evicted");
    for folder in [&trash, &not_trash] {
        std::fs::create_dir_all(folder).unwrap();
    }
    for (folder, age) in [(&older, 7200), (&newer, 3600), (&other, 9000)] {
        std::fs::create_dir_all(folder).unwrap();
        let file = folder.join("movie.mkv");
        std::fs::write(&file, vec![7u8; 1 << 20]).unwrap();
        std::fs::File::options()
            .write(true)
            .open(&file)
            .unwrap()
            .set_modified(now - Duration::from_secs(age))
            .unwrap();
    }
    let http = mq_http::HttpClient::new(mq_http::ClientConfig::default()).unwrap();
    let engine = Engine::start(EngineConfig {
        discovery: false,
        // One leftover fits, two do not.
        cache_budget_bytes: 3 << 19,
        ..EngineConfig::new(dir.path(), http.torrent_scope(&[]))
    })
    .await
    .unwrap();
    for _ in 0..40 {
        if !older.exists() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(!older.exists(), "the older leftover stayed");
    assert!(newer.exists(), "the newer leftover went too");
    assert!(other.exists(), "a folder that is no torrent's went");
    for _ in 0..40 {
        if !trash.exists() && !older_have.exists() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(!older_have.exists(), "the evicted folder's bitfield stayed");
    assert!(!trash.exists(), "a set-aside torrent folder stayed");
    assert!(
        not_trash.exists(),
        "a set-aside name that is no torrent's went"
    );
    drop(engine);
}

/// An idle pause (plans/idle-prefetch.md 2.2) stops the torrent and holds
/// no profile: the next range of any profile wakes it. A claimed torrent
/// keeps going. `held_ahead` counts verified bytes from a position.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_idle_pause_holds_no_profile() {
    let s = support::swarm(true).await;
    let run = async {
        let engine = &s.leecher;
        let t = engine
            .add_magnet(&s.info_hash, &[], &[s.seeder_addr])
            .await
            .unwrap();
        let file = engine
            .select_file(t, KID, &FileHint::Name("movie.mkv".into()))
            .await
            .unwrap();
        assert_eq!(engine.held_ahead(t, file, 0).await, 0, "nothing read yet");
        read(engine, t, KID, file).await.unwrap();
        let held = engine.held_ahead(t, file, 0).await;
        assert!(held >= 64 * 1024, "{held}");
        assert!(held <= s.movie.len() as u64);

        engine.pause_idle(t).await.unwrap();
        let stats = engine.stats(t).await.unwrap();
        assert!(stats.paused && !stats.held, "{stats:?}");
        assert_eq!(
            read(engine, t, KID, file).await.unwrap(),
            s.movie[..64 * 1024],
            "the kid's next range wakes it"
        );
        assert!(!engine.stats(t).await.unwrap().paused);

        // A playback's claim keeps it running.
        let claim = engine.claim(t, OWNER).unwrap();
        engine.pause_idle(t).await.unwrap();
        assert!(!engine.stats(t).await.unwrap().paused);
        drop(claim);
        engine.pause_idle(t).await.unwrap();
        assert!(engine.stats(t).await.unwrap().paused);
    };
    tokio::time::timeout(Duration::from_secs(60), run)
        .await
        .expect("finished in time");
}

/// Idle-time adds ask no peer: a torrent neither known nor kept is no add;
/// a known one is that handle; a file chosen for idle work reads.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_idle_add_asks_no_peer() {
    let s = support::swarm(true).await;
    let run = async {
        let engine = &s.leecher;
        assert_eq!(engine.add_known(&s.info_hash).await, None, "nothing kept");
        assert_eq!(engine.add_known("not a hash").await, None);
        let t = engine
            .add_magnet(&s.info_hash, &[], &[s.seeder_addr])
            .await
            .unwrap();
        assert_eq!(engine.add_known(&s.info_hash).await, Some(t));
        let file = engine
            .files(t)
            .unwrap()
            .iter()
            .position(|f| f.path.ends_with("movie.mkv"))
            .unwrap();
        assert_eq!(engine.select_idle(t, OWNER, file).await.unwrap(), file);
        assert_eq!(
            read(engine, t, OWNER, file).await.unwrap(),
            s.movie[..64 * 1024]
        );
    };
    tokio::time::timeout(Duration::from_secs(60), run)
        .await
        .expect("finished in time");
}

/// A torrent that pauses and wakes dials the peers it had before, not only
/// the ones its first add named: with no tracker, no DHT and no peer in its
/// add, the swarm is found again from the memory alone. The memory is also
/// filled by the pause itself, from the peers connected then.
#[cfg(feature = "test-hooks")]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_wake_dials_the_peers_the_pause_remembered() {
    use mq_engine::test_hooks::{set_warm_peers, warm_peers};
    let s = support::swarm(true).await;
    let run = async {
        let engine = &s.leecher;
        let t = engine
            .add_torrent_bytes(s.torrent.clone(), &[])
            .await
            .unwrap();
        let file = engine
            .select_file(t, KID, &FileHint::Name("movie.mkv".into()))
            .await
            .unwrap();
        // Control: nothing names the seeder, so nothing arrives.
        assert!(
            tokio::time::timeout(Duration::from_secs(3), read(engine, t, KID, file))
                .await
                .is_err(),
            "a torrent with no peer read bytes"
        );

        // The remembered seeder is dialed by the wake that follows a pause.
        set_warm_peers(engine, t, vec![s.seeder_addr]);
        assert!(engine.pause_now(t, KID, 1).await.unwrap());
        assert!(engine.release_hold(t, KID, 2).await.unwrap());
        assert_eq!(
            read(engine, t, KID, file).await.unwrap(),
            s.movie[..64 * 1024]
        );

        // A pause notes the peers connected at that moment.
        set_warm_peers(engine, t, Vec::new());
        assert!(engine.pause_now(t, KID, 3).await.unwrap());
        assert_eq!(warm_peers(engine, t), vec![s.seeder_addr]);
    };
    tokio::time::timeout(Duration::from_secs(90), run)
        .await
        .expect("finished in time");
}
