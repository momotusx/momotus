//! Nuvio plugin repositories in the core (plans/plugins-and-marketplace.md 7,
//! the plugin pass of 4.4, R7's defaults), against our own fixture
//! repository (`mq-plugins/tests/fixtures/plugin-repo`) served over https on
//! loopback. No third-party repository is asked.

use futures_util::StreamExt;
use mq_library::{AddonRow, OWNER};
use mq_protocol::Source;
use mq_runtime::defaults::{DefaultChoice, DefaultInstalled};
use mq_runtime::plugins::PluginDefault;
use mq_runtime::{Core, EmptyKind, RowOrigin, TitleFacts, VersionsParams, VersionsView};
use mq_streams::{DeviceCaps, SourceKind, StreamPrefs, Target};
use std::net::IpAddr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

const MANIFEST: &str = include_str!("../../mq-plugins/tests/fixtures/plugin-repo/manifest.json");
const SCRIPT: &str = include_str!("../../mq-plugins/tests/fixtures/plugin-repo/test-film.js");
const HOST: &str = "plugins.c-plugins.test";
/// A provider that answers only when its `getStreams` reads its own source
/// (`toString`), and says on its host whether the text it read has the mark
/// (`/read/yes`, `/read/no`).
const SELF_READING: &str = r#"const BASE = "{{BASE}}";
async function getStreams() {
  // self-check-source
  const read = getStreams.toString().includes("self-check-" + "source");
  await fetch(`${BASE}/read/${read ? "yes" : "no"}`);
  if (!read) return [];
  return [{ name: "Self", title: "Self film", url: `${BASE}/media/test-film.webm`, quality: "240p" }];
}
module.exports = { getStreams };
"#;

/// The repository on loopback, with every path it was asked; while `held`
/// its provider's lookups wait (a slow provider).
struct Fixture {
    base: String,
    asked: Arc<Mutex<Vec<String>>>,
    held: Arc<AtomicBool>,
    /// Lookups answer after 0.3 to 1.2 s (perf).
    spread: Arc<AtomicBool>,
}

fn reply(status: u16, kind: &str, body: &str) -> Vec<u8> {
    format!(
        "HTTP/1.1 {status} X\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )
    .into_bytes()
}

impl Fixture {
    fn start() -> Fixture {
        let loopback: IpAddr = "127.0.0.1".parse().unwrap();
        // The directory and the manifest host it may list, on this fixture too.
        for name in [HOST, "nuvioplugins.com", "raw.githubusercontent.com"] {
            mq_http::test_dns::set_public(name, &[loopback]);
        }
        let asked: Arc<Mutex<Vec<String>>> = Arc::default();
        let log = asked.clone();
        let held: Arc<AtomicBool> = Arc::default();
        let hold = held.clone();
        let spread: Arc<AtomicBool> = Arc::default();
        let slow = spread.clone();
        let base: Arc<Mutex<String>> = Arc::default();
        let at = base.clone();
        let port = mq_http::test_dns::https_requests(move |r| {
            log.lock().unwrap().push(r.path.clone());
            let base = at.lock().unwrap().clone();
            match r.path.as_str() {
                "/repo/manifest.json" | "/momotus/fixture/main/manifest.json" => {
                    reply(200, "application/json", MANIFEST)
                }
                // The directory page: our repository on the one host it may list, twice, and a
                // link elsewhere it refuses.
                "/dir" => {
                    let port = base.rsplit(':').next().unwrap_or_default();
                    let ours = format!(
                        "https://raw.githubusercontent.com:{port}/momotus/fixture/main/manifest.json"
                    );
                    let page = format!(
                        "<a href=\"{ours}\">ours</a> <code>{ours}</code> <a href=\"https://{HOST}:{port}/repo/manifest.json\">elsewhere</a>"
                    );
                    reply(200, "text/html", &page)
                }
                // The same repository with a second provider, for a default's provider list.
                "/repo/two.json" => {
                    let mut m: serde_json::Value = serde_json::from_str(MANIFEST).unwrap();
                    let mut second = m["scrapers"][0].clone();
                    second["id"] = "other-film".into();
                    m["scrapers"].as_array_mut().unwrap().push(second);
                    reply(200, "application/json", &m.to_string())
                }
                // 36 providers, as the default repository pair has (perf).
                "/repo/many.json" => {
                    let mut m: serde_json::Value = serde_json::from_str(MANIFEST).unwrap();
                    let one = m["scrapers"][0].clone();
                    m["scrapers"] = (0..36)
                        .map(|i| {
                            let mut s = one.clone();
                            s["id"] = format!("film-{i}").into();
                            s
                        })
                        .collect();
                    reply(200, "application/json", &m.to_string())
                }
                // A provider that never ends: it asks its host once, then spins.
                "/repo/spin.json" => {
                    let mut m: serde_json::Value = serde_json::from_str(MANIFEST).unwrap();
                    m["scrapers"][0]["id"] = "spin-film".into();
                    m["scrapers"][0]["filename"] = "spin.js".into();
                    reply(200, "application/json", &m.to_string())
                }
                "/repo/spin.js" => reply(
                    200,
                    "text/javascript",
                    &format!(
                        "async function getStreams(id) {{ await fetch(\"{base}/spin/\" + id); for (;;) {{}} }}\nmodule.exports = {{ getStreams }};"
                    ),
                ),
                // A provider that reads its own function's source (`toString`),
                // which bytecode with the source left out does not give.
                "/repo/self.json" => {
                    let mut m: serde_json::Value = serde_json::from_str(MANIFEST).unwrap();
                    m["scrapers"][0]["id"] = "self-film".into();
                    m["scrapers"][0]["filename"] = "self.js".into();
                    reply(200, "application/json", &m.to_string())
                }
                "/repo/self.js" => reply(
                    200,
                    "text/javascript",
                    &SELF_READING.replace("{{BASE}}", &base),
                ),
                "/repo/test-film.js" => {
                    reply(200, "text/javascript", &SCRIPT.replace("{{BASE}}", &base))
                }
                // The provider finds nothing by the TMDB id `tmdb_77` gives.
                "/lookup/movie/77" => reply(404, "text/plain", ""),
                p if p.starts_with("/lookup/") => {
                    while hold.load(Ordering::SeqCst) {
                        std::thread::sleep(Duration::from_millis(10));
                    }
                    // A real provider answers in a second or so, each at its own pace.
                    if spread.load(Ordering::SeqCst) {
                        let n = log.lock().unwrap().len() as u64;
                        std::thread::sleep(Duration::from_millis(300 + n * 397 % 900));
                    }
                    reply(200, "application/json", r#"{"title": "Fixture Film"}"#)
                }
                _ => reply(404, "text/plain", ""),
            }
        });
        let url = format!("https://{HOST}:{port}");
        *base.lock().unwrap() = url.clone();
        Fixture {
            base: url,
            asked,
            held,
            spread: slow,
        }
    }

    fn repo(&self) -> String {
        format!("{}/repo/manifest.json", self.base)
    }

    fn asked(&self) -> Vec<String> {
        self.asked.lock().unwrap().clone()
    }
}

fn film(id: &str) -> VersionsParams {
    VersionsParams {
        kind: "movie".into(),
        video_id: id.into(),
        target: Target {
            title: "Fixture Film".into(),
            year: Some(2001),
            season: None,
            episode: None,
        },
        caps: DeviceCaps::basic_1080p(),
        prefs: StreamPrefs::default(),
        last_binge_group: None,
        facts: TitleFacts::read(Some("90 min"), Some("2001"), None, None),
        device_language: None,
    }
}

async fn until(what: &str, check: impl Fn() -> bool) {
    for _ in 0..600 {
        if check() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    panic!("waited 15 s for {what}");
}

async fn settled(core: &Core, params: VersionsParams) -> VersionsView {
    let view = VersionsView::open(core, params);
    until("the plugin pass", || {
        let s = view.snapshot();
        s.done && !s.plugins.pending
    })
    .await;
    view
}

/// The plugins' rows the view lists: its section and, with no addon row,
/// the pick.
fn plugin_rows(view: &VersionsView) -> usize {
    // The pick's own row is listed, marked, so it counts with the rest.
    view.snapshot().plugins.rows.len()
}

/// The plugin defaults in `defaultAddons`, with their state.
async fn state(core: &Core) -> Vec<(String, DefaultInstalled)> {
    let all = core.default_addons().await.unwrap().addons;
    (all.into_iter().filter(|a| a.group == "plugins"))
        .map(|a| (a.key, a.installed))
        .collect()
}

fn core() -> Core {
    let core = Core::temporary(OWNER).unwrap();
    core.use_plugin_defaults(Vec::new());
    core
}

/// A repository added after its sheet lists its providers on; Versions runs
/// them, and with no addon row their best link is the pick, shown once as
/// the pick, which Play starts (the owner, 2026-11-02).
#[tokio::test]
async fn a_repository_s_provider_lists_rows_from_plugins() {
    let fixture = Fixture::start();
    let core = core();
    let preview = core.preview_plugin_repo(&fixture.repo()).await.unwrap();
    assert_eq!(
        (preview.name.as_str(), preview.host.as_str()),
        ("Momotus test plugins", HOST)
    );
    assert_eq!(preview.providers, ["Test film"]);
    // The sheet wrote nothing.
    assert!(core.plugin_repos().await.unwrap().repos.is_empty());
    let answer = core.add_plugin_repo(&fixture.repo()).await.unwrap();
    assert!(answer.available);
    let repo = &answer.repos[0];
    assert_eq!(repo.name.as_deref(), Some("Momotus test plugins"));
    assert_eq!(repo.providers.len(), 1);
    assert!(repo.enabled && repo.providers[0].enabled);
    assert_eq!(repo.providers[0].types, ["movie", "series"]);

    let view = settled(&core, film("tt0000001")).await;
    let s = view.snapshot();
    let row = s.recommended.as_ref().expect("the pick");
    assert_eq!(row.origin, RowOrigin::Plugin, "{:?}", fixture.asked());
    assert_eq!(row.source_name.as_deref(), Some("Test film"));
    assert_eq!(row.host.as_deref(), Some(HOST));
    assert!(row.key.starts_with(mq_runtime::plugins::KEY_PREFIX));
    // No addon: the plugin's row is the pick, listed once under plugins and
    // marked as the pick, and the page is not empty.
    assert!(s.rows.is_empty());
    assert!(s.plugins.rows.len() == 1 && s.plugins.rows[0].pick);
    assert!(s.empty.is_none());
    let pick = view.pick(&row.key);
    assert!(pick.handle.recommended());
    let played = pick.candidates;
    assert_eq!(played.len(), 1);
    let Source::Http { url } = &played[0].source else {
        panic!("{:?}", played[0].source)
    };
    assert_eq!(
        url.as_str(),
        format!("{}/media/test-film.webm", fixture.base)
    );
    assert_eq!(played[0].addon_url.as_ref().unwrap().scheme(), "mq-plugin");
    // The provider asked its own host for the film, by the IMDb id (no
    // TMDB in a test core).
    assert!(
        fixture
            .asked()
            .contains(&"/lookup/movie/tt0000001".to_owned())
    );
}

/// An addon on loopback that answers every stream request with `body`.
async fn stream_addon(body: String) -> AddonRow {
    let manifest = serde_json::json!({
        "id": "films", "version": "1.0.0", "name": "Films",
        "types": ["movie"], "resources": ["stream"], "catalogs": [], "idPrefixes": ["tt"]
    });
    loopback_addon(body, manifest).await
}

/// An addon on loopback with `manifest` that answers every request with `body`.
async fn loopback_addon(body: String, manifest: serde_json::Value) -> AddonRow {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        while let Ok((mut socket, _)) = listener.accept().await {
            let mut head = [0u8; 4096];
            let _ = socket.read(&mut head).await;
            let _ = socket
                .write_all(&reply(200, "application/json", &body))
                .await;
        }
    });
    AddonRow {
        transport_url: format!("http://{addr}/manifest.json"),
        manifest_json: manifest.to_string(),
        position: 0,
        enabled: true,
        allow_private: true,
    }
}

/// The kind chips count the plugins' rows as the direct links they are
/// (plans/plugins-and-marketplace.md 4.1, 4.2), so the label and the list
/// agree: under Debrid "From plugins" lists nothing, under Direct links it
/// lists its row, which plays, and that chip stays on though no addon row
/// is a direct link.
#[tokio::test]
async fn the_kind_chips_count_and_filter_the_plugin_rows() {
    let fixture = Fixture::start();
    let core = core();
    core.set_debrid_keys(&[(mq_runtime::StoreId::RealDebrid, "rd".into())]);
    core.add_plugin_repo(&fixture.repo()).await.unwrap();
    let body = serde_json::json!({"streams": [
        {"name": "Films\n1080p", "title": "Fixture.Film.2001.1080p.BluRay.x264-GRP",
         "infoHash": "a".repeat(40), "fileIdx": 0,
         "behaviorHints": {"cached": true, "service": "realdebrid", "videoSize": 4_000_000_000u64}}
    ]});
    let addon = stream_addon(body.to_string()).await;
    core.library()
        .set_addons(OWNER, &[addon], &core.hlc())
        .unwrap();
    let view = settled(&core, film("tt0000005")).await;
    let counts = |view: &VersionsView| -> Vec<(SourceKind, u32)> {
        (view.snapshot().kinds.iter())
            .map(|k| (k.kind, k.count))
            .collect()
    };
    assert_eq!(
        counts(&view),
        [(SourceKind::Direct, 1), (SourceKind::Debrid, 1)]
    );
    let row = view.snapshot().plugins.rows[0].clone();
    assert_eq!(row.kind, SourceKind::Direct);
    view.set_kind(Some(SourceKind::Debrid));
    let s = view.snapshot();
    assert_eq!(s.selected_kind, Some(SourceKind::Debrid));
    assert!(s.plugins.rows.is_empty() && s.recommended.is_some());
    view.set_kind(Some(SourceKind::Direct));
    let s = view.snapshot();
    assert_eq!(
        s.selected_kind,
        Some(SourceKind::Direct),
        "the chip stays on"
    );
    assert!(s.recommended.is_none() && s.rows.is_empty());
    assert_eq!(s.plugins.rows.len(), 1);
    assert_eq!(view.candidates(&row.key).len(), 1, "it plays");
    view.set_kind(None);
    let s = view.snapshot();
    assert_eq!(s.plugins.rows.len(), 1);
    assert!(s.recommended.is_some());
}

/// An addon answering `streams` and the fixture repository, on one core.
async fn addon_and_plugins(fixture: &Fixture, streams: serde_json::Value) -> Core {
    let core = core();
    core.add_plugin_repo(&fixture.repo()).await.unwrap();
    let addon = stream_addon(serde_json::json!({ "streams": streams }).to_string()).await;
    core.library()
        .set_addons(OWNER, &[addon], &core.hlc())
        .unwrap();
    core
}

/// A direct link an addon lists for the fixture film.
fn addon_link() -> serde_json::Value {
    serde_json::json!([{"name": "Films\n1080p", "title": "Fixture.Film.2001.1080p.WEB-DL.AAC.x264-GRP",
        "url": "http://127.0.0.1:9/fixture-film.mp4"}])
}

/// With an addon row and a plugin row, the addon's is the pick and the
/// plugin's stays listed under "From plugins" (the owner, 2026-11-02:
/// plugin rows come after every addon row).
#[tokio::test]
async fn an_addon_row_is_picked_over_a_plugin_row() {
    let fixture = Fixture::start();
    let core = addon_and_plugins(&fixture, addon_link()).await;
    let view = settled(&core, film("tt0000011")).await;
    let s = view.snapshot();
    let pick = s.recommended.as_ref().expect("the pick");
    assert_eq!(pick.origin, RowOrigin::Addon);
    assert_eq!(s.plugins.rows.len(), 1, "{:?}", fixture.asked());
    assert_eq!(s.plugins.rows[0].origin, RowOrigin::Plugin);
}

/// The addon's row failed on this device: the version Play moves to is
/// the plugin's row.
#[tokio::test]
async fn a_failed_addon_row_moves_on_to_a_plugin_row() {
    let fixture = Fixture::start();
    let core = addon_and_plugins(&fixture, addon_link()).await;
    let view = settled(&core, film("tt0000012")).await;
    let s = view.snapshot();
    let addon = s.recommended.as_ref().expect("the pick").key.clone();
    let plugin = s.plugins.rows[0].key.clone();
    let pick = view.pick(&addon);
    assert!(pick.handle.recommended());
    let next =
        (pick.handle.next_version(std::slice::from_ref(&addon), None)).expect("a next version");
    assert_eq!(next.key, plugin);
    assert_eq!(next.candidates.len(), 1);
    // Nothing after the plugin's row.
    assert!(pick.handle.next_version(&[addon, plugin], None).is_none());
}

/// Every addon answered with nothing while a provider still runs: the view
/// is not done and says no "no source", so Play keeps looking; the
/// provider's row, once in, is the pick.
#[tokio::test]
async fn play_waits_for_the_plugins_when_no_addon_lists_a_row() {
    let fixture = Fixture::start();
    fixture.held.store(true, Ordering::SeqCst);
    let core = addon_and_plugins(&fixture, serde_json::json!([])).await;
    let view = VersionsView::open(&core, film("tt0000013"));
    until("the provider's lookup", || {
        fixture.asked().iter().any(|p| p.starts_with("/lookup/"))
    })
    .await;
    // The addon has answered by now; the provider has not.
    tokio::time::sleep(Duration::from_millis(300)).await;
    let s = view.snapshot();
    assert!(s.pending_addons.is_empty(), "{:?}", s.pending_addons);
    assert!(s.plugins.pending);
    assert!(!s.done, "done before the plugins");
    assert!(s.empty.is_none() && s.recommended.is_none());
    fixture.held.store(false, Ordering::SeqCst);
    until("the plugin's pick", || {
        view.snapshot().recommended.is_some()
    })
    .await;
    until("done", || view.snapshot().done).await;
    let s = view.snapshot();
    assert_eq!(s.recommended.unwrap().origin, RowOrigin::Plugin);
    assert!(s.empty.is_none());
}

/// A provider slower than Play's wait for the plugins: once it passes the
/// view is done and says no source has the title, long before the provider
/// gives up; its row, landing later, is listed and becomes the pick.
#[tokio::test]
async fn play_stops_waiting_for_the_plugins_at_its_bound() {
    let fixture = Fixture::start();
    fixture.held.store(true, Ordering::SeqCst);
    let core = addon_and_plugins(&fixture, serde_json::json!([])).await;
    core.use_plugin_wait(Duration::from_secs(2));
    let opened = std::time::Instant::now();
    let view = VersionsView::open(&core, film("tt0000014"));
    until("Play's wait for the plugins", || view.snapshot().done).await;
    let waited = opened.elapsed();
    assert!(
        waited >= Duration::from_secs(2) && waited < Duration::from_secs(5),
        "{waited:?}"
    );
    let s = view.snapshot();
    assert!(s.plugins.pending, "the provider still runs");
    assert!(s.recommended.is_none());
    assert_eq!(s.empty.map(|e| e.kind), Some(EmptyKind::NoResults));
    fixture.held.store(false, Ordering::SeqCst);
    until("the late row", || view.snapshot().recommended.is_some()).await;
    let s = view.snapshot();
    assert_eq!(s.recommended.unwrap().origin, RowOrigin::Plugin);
    assert!(s.empty.is_none());
}

/// A provider that runs out of its CPU time twice in a row is not asked
/// again, after a new launch too: a script that never ends would burn its
/// 3 s on every title opened and answer nothing. A week later it gets one
/// fresh try, and stops again when it runs out again.
#[tokio::test]
async fn a_provider_out_of_cpu_twice_is_not_asked_again() {
    let fixture = Fixture::start();
    let dir = std::env::temp_dir().join(format!("mq-plugin-spent-{}", std::process::id()));
    let open = || {
        let core = Core::open(mq_runtime::CoreConfig {
            data_dir: dir.clone(),
            profile_id: OWNER.into(),
            device_id: 0,
        })
        .unwrap();
        core.use_plugin_defaults(Vec::new());
        core
    };
    let spins = || {
        (fixture.asked().iter())
            .filter(|p| p.starts_with("/spin/"))
            .count()
    };
    let core = open();
    core.add_plugin_repo(&format!("{}/repo/spin.json", fixture.base))
        .await
        .unwrap();
    for (n, film_id) in [(1, "tt0000011"), (2, "tt0000012"), (2, "tt0000013")] {
        let view = settled(&core, film(film_id)).await;
        assert_eq!(plugin_rows(&view), 0);
        assert_eq!(spins(), n, "after {film_id}");
    }
    drop(core);
    // A new launch keeps it stopped.
    let core = open();
    settled(&core, film("tt0000014")).await;
    assert_eq!(spins(), 2, "after a new launch");
    // Eight days on: one fresh try, then stopped again.
    let db = rusqlite::Connection::open(dir.join("library.sqlite")).unwrap();
    db.execute(
        "UPDATE plugin_code SET spent_at = spent_at - 8 * 86400000",
        [],
    )
    .unwrap();
    for (n, film_id) in [(3, "tt0000015"), (3, "tt0000016")] {
        settled(&core, film(film_id)).await;
        assert_eq!(spins(), n, "after {film_id}");
    }
    drop(core);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A provider is kept as bytecode after its first run and runs from it from
/// then on, its source kept in it: one that reads its own source answers.
#[tokio::test]
async fn a_provider_that_reads_its_source_answers_from_bytecode() {
    let fixture = Fixture::start();
    let dir = std::env::temp_dir().join(format!("mq-plugin-bytecode-{}", std::process::id()));
    let core = Core::open(mq_runtime::CoreConfig {
        data_dir: dir.clone(),
        profile_id: OWNER.into(),
        device_id: 0,
    })
    .unwrap();
    core.use_plugin_defaults(Vec::new());
    core.add_plugin_repo(&format!("{}/repo/self.json", fixture.base))
        .await
        .unwrap();
    let read = |what: &str| {
        let path = format!("/read/{what}");
        fixture.asked().iter().filter(|p| **p == path).count()
    };
    let view = settled(&core, film("tt0000021")).await;
    assert_eq!(plugin_rows(&view), 1, "from source");
    // Every bytecode written from here on is counted: one per compile.
    let db = rusqlite::Connection::open(dir.join("library.sqlite")).unwrap();
    db.execute_batch(
        "CREATE TABLE compiled (url TEXT);
         CREATE TRIGGER compiled AFTER UPDATE OF bytecode ON plugin_code
         WHEN NEW.bytecode IS NOT NULL BEGIN INSERT INTO compiled VALUES (NEW.url); END;",
    )
    .unwrap();
    let kept: i64 = db
        .query_row("SELECT COUNT(bytecode) FROM plugin_code", [], |r| r.get(0))
        .unwrap();
    assert_eq!(kept, 1, "its bytecode kept");
    for film_id in ["tt0000022", "tt0000023"] {
        let view = settled(&core, film(film_id)).await;
        assert_eq!(plugin_rows(&view), 1, "{film_id} from bytecode");
    }
    let compiled: i64 = db
        .query_row("SELECT COUNT(*) FROM compiled", [], |r| r.get(0))
        .unwrap();
    assert_eq!(compiled, 0, "run from the bytecode, not compiled again");
    assert_eq!(
        (read("yes"), read("no")),
        (3, 0),
        "read its own source each time"
    );
    drop(core);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A provider turned off runs nothing; turned on again it runs.
#[tokio::test]
async fn a_provider_turned_off_runs_nothing() {
    let fixture = Fixture::start();
    let core = core();
    core.add_plugin_repo(&fixture.repo()).await.unwrap();
    core.set_plugin_enabled(&fixture.repo(), "test-film", false)
        .unwrap();
    let repos = core.plugin_repos().await.unwrap().repos;
    assert!(!repos[0].providers[0].enabled);
    let view = settled(&core, film("tt0000002")).await;
    assert_eq!(plugin_rows(&view), 0);
    assert!(!fixture.asked().iter().any(|p| p.starts_with("/lookup/")));
    core.set_plugin_enabled(&fixture.repo(), "test-film", true)
        .unwrap();
    let view = settled(&core, film("tt0000002")).await;
    assert_eq!(plugin_rows(&view), 1);
    // The whole repository off.
    core.set_plugin_repo_enabled(&fixture.repo(), false)
        .unwrap();
    let view = VersionsView::open(&core, film("tt0000003"));
    assert!(!view.snapshot().plugins.pending);
    // Removed, it is gone from the list.
    core.remove_plugin_repo(&fixture.repo()).unwrap();
    assert!(core.plugin_repos().await.unwrap().repos.is_empty());
}

/// A series video that is not one of its episodes (S99:E99, a bad link)
/// asks no plugin, whose scripts answer any episode with links that never
/// play: the view says no source has it (QA R3-16). A listed episode, and
/// one of the next season the meta does not list yet, ask them.
#[tokio::test]
async fn plugins_are_asked_only_for_an_episode_the_series_has() {
    let fixture = Fixture::start();
    let core = core();
    core.add_plugin_repo(&fixture.repo()).await.unwrap();
    let meta = serde_json::json!({"meta": {
        "id": "tt0000020", "type": "series", "name": "Fixture Show",
        "videos": [
            {"id": "tt0000020:1:1", "title": "One", "season": 1, "episode": 1},
            {"id": "tt0000020:1:2", "title": "Two", "season": 1, "episode": 2}
        ]
    }});
    let manifest = serde_json::json!({
        "id": "shows", "version": "1.0.0", "name": "Shows",
        "types": ["series"], "resources": ["meta"], "catalogs": [], "idPrefixes": ["tt"]
    });
    let meta = loopback_addon(meta.to_string(), manifest).await;
    // A stream addon that has nothing for it, as an episode that does not exist gets.
    let mut streams = stream_addon(r#"{"streams": []}"#.into()).await;
    streams.manifest_json = streams
        .manifest_json
        .replace(r#"["movie"]"#, r#"["series"]"#);
    streams.position = 1;
    core.library()
        .set_addons(OWNER, &[meta, streams], &core.hlc())
        .unwrap();
    let episode = |video: &str, season: Option<u32>, episode: Option<u32>| {
        let mut params = film(video);
        params.kind = "series".into();
        params.target.season = season;
        params.target.episode = episode;
        params
    };
    let lookups = || {
        (fixture.asked().iter())
            .filter(|p| p.starts_with("/lookup/"))
            .count()
    };
    for (video, s, e) in [
        ("tt0000020:99:99", Some(99), Some(99)),
        ("tt0000020:garbage", None, None),
    ] {
        let view = VersionsView::open_checked(&core, episode(video, s, e), Some("tt0000020"));
        until("done", || {
            let s = view.snapshot();
            s.done && !s.plugins.pending
        })
        .await;
        let s = view.snapshot();
        assert_eq!(
            s.empty.map(|e| e.kind),
            Some(EmptyKind::NoResults),
            "{video}"
        );
        assert_eq!(lookups(), 0, "{video}: {:?}", fixture.asked());
    }
    for (video, s, e) in [("tt0000020:1:2", 1, 2), ("tt0000020:2:1", 2, 1)] {
        let view = settled(&core, episode(video, Some(s), Some(e))).await;
        assert_eq!(plugin_rows(&view), 1, "{video}: {:?}", fixture.asked());
    }
    assert_eq!(lookups(), 2);
}

/// A TMDB on loopback that answers every lookup with the film 77.
async fn tmdb_77() -> String {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        while let Ok((mut socket, _)) = listener.accept().await {
            let mut head = [0u8; 4096];
            let _ = socket.read(&mut head).await;
            let body = r#"{"movie_results": [{"id": 77, "vote_average": 7.0, "vote_count": 9}], "tv_results": []}"#;
            let _ = socket
                .write_all(&reply(200, "application/json", body))
                .await;
        }
    });
    format!("http://{addr}")
}

/// A provider that finds nothing by the TMDB id is asked again by the IMDb
/// id: Manitux's providers read only that one and answer a TMDB id with an
/// empty list.
#[tokio::test]
async fn a_provider_empty_by_tmdb_is_asked_by_imdb() {
    let fixture = Fixture::start();
    let core = core();
    core.set_tmdb_host(mq_runtime::TmdbHost {
        url: tmdb_77().await,
        token: Some("test".into()),
        local: true,
    });
    core.add_plugin_repo(&fixture.repo()).await.unwrap();
    let view = settled(&core, film("tt0000004")).await;
    let asked = fixture.asked();
    assert_eq!(plugin_rows(&view), 1, "{asked:?}");
    let lookups: Vec<&String> = asked.iter().filter(|p| p.starts_with("/lookup/")).collect();
    assert_eq!(
        lookups,
        ["/lookup/movie/77", "/lookup/movie/tt0000004"],
        "{asked:?}"
    );
}

/// A default with a provider list starts with the repository's other providers
/// off, once: the user's switches rule after the first read, also when the
/// manifest is read again.
#[tokio::test]
async fn a_default_s_provider_list_switches_the_others_off_once() {
    let fixture = Fixture::start();
    let core = Core::temporary(OWNER).unwrap();
    let default = |key: &str, providers: Option<Vec<String>>| PluginDefault {
        key: key.into(),
        url: format!("{}/repo/two.json", fixture.base),
        name: "Two".into(),
        line: String::new(),
        providers,
        replaces: None,
    };
    core.use_plugin_defaults(vec![default("two", Some(vec!["test-film".into()]))]);
    let on = |core: &Core| {
        let core = core.clone();
        async move {
            let repo = core.plugin_repos().await.unwrap().repos.remove(0);
            (repo.providers.iter())
                .map(|p| (p.id.clone(), p.enabled))
                .collect::<Vec<_>>()
        }
    };
    core.install_defaults(&[DefaultChoice {
        key: "two".into(),
        on: true,
    }])
    .unwrap();
    assert_eq!(
        on(&core).await,
        [("test-film".into(), true), ("other-film".into(), false)]
    );
    // The user turns the other on; a read of a stale manifest keeps it.
    let url = format!("{}/repo/two.json", fixture.base);
    core.set_plugin_enabled(&url, "other-film", true).unwrap();
    core.library()
        .set_plugin_manifest(OWNER, &url, "{}", 0)
        .unwrap();
    assert_eq!(
        on(&core).await,
        [("test-film".into(), true), ("other-film".into(), true)]
    );
    // No list: every provider the repository lists on.
    let all = Core::temporary(OWNER).unwrap();
    all.use_plugin_defaults(vec![default("two", None)]);
    all.install_defaults(&[DefaultChoice {
        key: "two".into(),
        on: true,
    }])
    .unwrap();
    assert_eq!(
        on(&all).await,
        [("test-film".into(), true), ("other-film".into(), true)]
    );
}

/// A link that is no repository writes nothing.
#[tokio::test]
async fn a_bad_repository_writes_nothing() {
    let fixture = Fixture::start();
    let core = core();
    let missing = format!("{}/none/manifest.json", fixture.base);
    assert!(core.add_plugin_repo(&missing).await.is_err());
    assert!(
        core.add_plugin_repo(&fixture.repo().replace("https", "http"))
            .await
            .is_err()
    );
    assert!(core.plugin_repos().await.unwrap().repos.is_empty());
}

/// R7: the three repositories come on for a profile with addons, once; one the
/// user removes stays removed; the onboarding list carries them with a
/// switch; a kids profile gets none and runs none. Nothing is fetched to
/// give them.
#[tokio::test]
async fn the_default_repositories_come_on_once() {
    let dir = std::env::temp_dir().join(format!("mq-plugins-defaults-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let start = || {
        Core::open(mq_runtime::CoreConfig {
            data_dir: dir.clone(),
            profile_id: OWNER.into(),
            device_id: 9,
        })
        .unwrap()
    };
    let core = start();
    // First run: listed, absent, until onboarding answers.
    assert_eq!(
        state(&core).await,
        [
            ("nuvio-tr".to_owned(), DefaultInstalled::Absent),
            ("nuvio-tr-pro".to_owned(), DefaultInstalled::Absent),
            ("nuvio-niakvio".to_owned(), DefaultInstalled::Absent)
        ]
    );
    let choice = |key: &str, on| DefaultChoice {
        key: key.into(),
        on,
    };
    core.install_defaults(&[choice("cinemeta", true), choice("nuvio-tr", false)])
        .unwrap();
    assert_eq!(
        state(&core).await,
        [
            ("nuvio-tr".to_owned(), DefaultInstalled::Off),
            ("nuvio-tr-pro".to_owned(), DefaultInstalled::Absent),
            ("nuvio-niakvio".to_owned(), DefaultInstalled::Absent)
        ]
    );
    // The next start gives the one never answered, on; the one turned off
    // stays off.
    drop(core);
    let core = start();
    assert_eq!(
        state(&core).await,
        [
            ("nuvio-tr".to_owned(), DefaultInstalled::Off),
            ("nuvio-tr-pro".to_owned(), DefaultInstalled::On),
            ("nuvio-niakvio".to_owned(), DefaultInstalled::On)
        ]
    );
    let pro = core.plugin_defaults()[1].url.clone();
    core.remove_plugin_repo(&pro).unwrap();
    drop(core);
    let core = start();
    assert_eq!(state(&core).await[1].1, DefaultInstalled::Absent);
    assert_eq!(state(&core).await[2].1, DefaultInstalled::On);
    // A kids profile: none listed, none given, every change refused.
    core.set_pin(OWNER, Some("1357"), None).await.unwrap();
    let kid = core.for_profile(&core.create_kids_profile("Kid", "owl").unwrap());
    assert!(kid.plugin_repos().await.unwrap().repos.is_empty());
    assert!(!kid.plugin_repos().await.unwrap().available);
    assert!(kid.add_plugin_repo("https://example.com/").await.is_err());
    assert!(kid.install_defaults(&[choice("nuvio-tr", true)]).is_err());
    drop((core, kid));
    let _ = std::fs::remove_dir_all(&dir);
}

/// R8: Find addons lists the repositories a directory page names, on raw.githubusercontent.com
/// only, each read with its providers, languages and kinds; one added shows as installed; a kids
/// profile sees none; a page that cannot be read gives the shipped snapshot.
#[tokio::test]
async fn the_directory_lists_its_repositories() {
    let fixture = Fixture::start();
    let port = fixture.base.rsplit(':').next().unwrap().to_owned();
    let page =
        |path: &str| url::Url::parse(&format!("https://nuvioplugins.com:{port}{path}")).unwrap();
    let core = core();
    core.use_plugin_directory_at(page("/dir"));
    let listed = core.plugin_directory().await;
    assert_eq!(listed.source, "nuvioplugins.com");
    assert!(!listed.from_snapshot);
    assert_eq!(listed.repos.len(), 1, "{:?}", fixture.asked());
    let repo = &listed.repos[0];
    assert_eq!(repo.name, "Momotus test plugins");
    assert_eq!(repo.host, "raw.githubusercontent.com");
    assert_eq!(repo.providers, ["Test film"]);
    assert_eq!(repo.languages, ["en"]);
    assert_eq!(repo.types, ["movie", "series"]);
    assert!(!repo.installed);
    core.add_plugin_repo(&repo.url).await.unwrap();
    assert!(core.plugin_directory().await.repos[0].installed);
    // Kept a day: the page was read once.
    assert_eq!(fixture.asked().iter().filter(|p| *p == "/dir").count(), 1);

    let owner = self::core();
    owner.set_pin(OWNER, Some("1357"), None).await.unwrap();
    let kid = owner.for_profile(&owner.create_kids_profile("Kid", "owl").unwrap());
    assert!(kid.plugin_directory().await.repos.is_empty());

    let lost = self::core();
    lost.use_plugin_directory_at(page("/gone"));
    assert!(lost.plugin_directory().await.from_snapshot);
}

/// Incognito (plans/batch-10-incognito.md 7.1, C P2-8): a repository added
/// inside runs its provider there, and leaves neither the repository nor
/// its script on the device; one the host had is read from the device.
#[tokio::test]
async fn a_repository_added_in_incognito_leaves_no_code_behind() {
    let fixture = Fixture::start();
    let host = core();
    let films = stream_addon(r#"{"streams":[]}"#.into()).await;
    host.library()
        .set_addons(OWNER, &[films], host.clock())
        .unwrap();
    let script = format!("{}/repo/test-film.js", fixture.base);
    let scope = host.open_incognito().unwrap();
    scope.add_plugin_repo(&fixture.repo()).await.unwrap();
    let view = settled(&scope, film("tt0000001")).await;
    // The positive control: the provider ran inside, its script kept there.
    assert_eq!(plugin_rows(&view), 1, "{:?}", fixture.asked());
    let inside = scope.library().plugin_code(&script).unwrap();
    assert!(inside.is_some());
    drop(view);
    scope.end_incognito();
    assert!(host.library().plugin_repos(OWNER).unwrap().is_empty());
    assert!(host.library().plugin_code(&script).unwrap().is_none());

    // A script the device keeps is found from inside, with no fetch.
    host.library()
        .put_plugin_code(&script, &inside.unwrap())
        .unwrap();
    host.add_plugin_repo(&fixture.repo()).await.unwrap();
    let scope = host.open_incognito().unwrap();
    let fetched = || {
        fixture
            .asked()
            .iter()
            .filter(|p| p.ends_with(".js"))
            .count()
    };
    let before = fetched();
    let view = settled(&scope, film("tt0000002")).await;
    assert_eq!(plugin_rows(&view), 1);
    assert_eq!(fetched(), before, "read from the device");
    drop(view);
    scope.end_incognito();
}

/// Perf (plans/batch-13-perf.md, core-perf C3): what Versions sends while
/// 36 providers answer one by one over an addon's 60 rows. Every push is
/// written as the bridge writes it (`{"sub", "updates"}`); prints one JSON
/// line with the pushes, the snapshots in them and their bytes, and the cost
/// of writing the last push through a `Value` tree or straight. Run alone:
/// `cargo test -p mq-runtime --features plugins --test plugins perf_ -- --ignored --nocapture`.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "perf measurement"]
async fn perf_versions_plugin_pass() {
    let fixture = Fixture::start();
    fixture.spread.store(true, Ordering::SeqCst);
    let core = core();
    let many = format!("{}/repo/many.json", fixture.base);
    core.add_plugin_repo(&many).await.unwrap();
    let qualities = ["2160p", "1080p", "720p", "480p"];
    let streams: Vec<serde_json::Value> = (0..60)
        .map(|i| {
            let q = qualities[i % 4];
            serde_json::json!({
                "name": format!("Films\n{q}"),
                "title": format!("Fixture.Film.2001.{q}.WEB-DL.DDP5.1.x264-GRP{i} {}.{} GB", 1 + i % 9, i % 10),
                "url": format!("http://127.0.0.1:9/fixture-film-{i}.mkv"),
                "behaviorHints": {"bingeGroup": format!("films-{q}-{i}"), "videoSize": 1_000_000_000u64 + i as u64 * 7_000_000},
            })
        })
        .collect();
    let addon = stream_addon(serde_json::json!({ "streams": streams }).to_string()).await;
    core.library()
        .set_addons(OWNER, &[addon], &core.hlc())
        .unwrap();
    let started = std::time::Instant::now();
    let view = VersionsView::open(&core, film("tt0000099"));
    let (first, mut updates) = view.subscribe();
    let snapshot_bytes = serde_json::to_vec(&first).unwrap().len();
    let (mut pushes, mut snapshots, mut bytes) = (0usize, 0usize, 0usize);
    let mut last = Vec::new();
    while let Ok(Some(batch)) = tokio::time::timeout(Duration::from_secs(60), updates.next()).await
    {
        pushes += 1;
        snapshots += batch.len();
        bytes += serde_json::to_vec(&serde_json::json!({ "sub": 1, "updates": &batch }))
            .unwrap()
            .len();
        let over = batch.last().is_some_and(|s| s.done && !s.plugins.pending);
        last = batch;
        if over {
            break;
        }
    }
    let pass_ms = started.elapsed().as_millis();
    let rounds = 200;
    let t = std::time::Instant::now();
    for _ in 0..rounds {
        let updates = serde_json::to_value(&last).unwrap();
        let push = serde_json::json!({ "sub": 1, "updates": updates });
        std::hint::black_box(serde_json::to_vec(&push).unwrap());
    }
    let via_value_us = t.elapsed().as_secs_f64() * 1e6 / f64::from(rounds);
    #[derive(serde::Serialize)]
    struct Push<'a, U> {
        sub: u64,
        updates: &'a [U],
    }
    let t = std::time::Instant::now();
    for _ in 0..rounds {
        std::hint::black_box(
            serde_json::to_vec(&Push {
                sub: 1,
                updates: &last,
            })
            .unwrap(),
        );
    }
    let direct_us = t.elapsed().as_secs_f64() * 1e6 / f64::from(rounds);
    let s = view.snapshot();
    println!(
        "{}",
        serde_json::json!({
            "providers": 36, "plugin_rows": s.plugins.rows.len(), "addon_rows": s.rows.len(),
            "pass_ms": pass_ms, "open_snapshot_bytes": snapshot_bytes,
            "pushes": pushes, "snapshots_pushed": snapshots, "pushed_bytes": bytes,
            "last_push_bytes": serde_json::to_vec(&Push { sub: 1, updates: &last }).unwrap().len(),
            "write_via_value_us": via_value_us.round(), "write_direct_us": direct_us.round(),
        })
    );
}
