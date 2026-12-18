use mq_bridge::{Outgoing, Output, Session};
use mq_runtime::Core;
use mq_sync::SyncConfig;
use mq_sync::roster::{Bundle, Hex};
use mq_sync::wire::RosterHead;
use serde_json::{Value, json};
use std::time::Duration;
use tokio::sync::mpsc;

async fn next(rx: &mut mpsc::UnboundedReceiver<Outgoing>) -> Value {
    tokio::time::timeout(Duration::from_secs(5), rx.recv())
        .await
        .expect("reply")
        .expect("open")
        .json()
}

/// The reply to request `id`, past the view pushes that arrive meanwhile.
async fn reply_to(rx: &mut mpsc::UnboundedReceiver<Outgoing>, id: u64) -> Value {
    loop {
        let message = next(rx).await;
        if message["id"].as_u64() == Some(id) {
            return message;
        }
    }
}

/// Sends `request` and waits for its reply.
async fn ask(s: &mut Session, rx: &mut mpsc::UnboundedReceiver<Outgoing>, request: Value) -> Value {
    let id = request["id"].as_u64().unwrap();
    s.handle_text(&request.to_string()).await;
    reply_to(rx, id).await
}

#[tokio::test]
async fn subscribe_command_unsubscribe_and_errors() {
    let core = Core::temporary("p").unwrap();
    let (tx, mut rx) = Output::channel();
    let mut session = Session::new(core, tx);

    session
        .handle_text(&json!({"id": 1, "op": "subscribe", "view": "home"}).to_string())
        .await;
    let reply = next(&mut rx).await;
    assert_eq!(reply["id"], 1);
    assert_eq!(reply["ok"], true);
    let sub = reply["result"]["sub"].as_u64().unwrap();
    assert!(reply["result"]["snapshot"]["rows"].is_array());

    session.handle_text(&json!({"id": 2, "op": "command", "sub": sub, "command": {"type": "selectSeason", "season": 1}}).to_string()).await;
    let reply = next(&mut rx).await;
    assert_eq!(reply["ok"], false, "home has no seasons");

    session
        .handle_text(&json!({"id": 3, "op": "subscribe", "view": "nope"}).to_string())
        .await;
    assert_eq!(next(&mut rx).await["error"], "unknown view: nope");

    session
        .handle_text(&json!({"id": 4, "op": "unsubscribe", "sub": sub}).to_string())
        .await;
    assert_eq!(next(&mut rx).await["ok"], true);

    session
        .handle_text("{\"id\": 5, \"op\": \"whatever\"}")
        .await;
    let reply = next(&mut rx).await;
    assert_eq!(reply["id"], 5);
    assert_eq!(reply["ok"], false);

    // Ordered pairs: the first store is the default.
    session
        .handle_text(
            &json!({"id": 6, "op": "setDebridKeys", "keys": [["realdebrid", "k1"], ["tb", "k2"]]})
                .to_string(),
        )
        .await;
    assert_eq!(next(&mut rx).await["result"]["stores"], 2);
    session
        .handle_text(&json!({"id": 7, "op": "setDebridKeys", "keys": [["nope", "k"]]}).to_string())
        .await;
    assert_eq!(next(&mut rx).await["error"], "unknown debrid service: nope");
}

/// The language list marks the one the device's code reads as, so a
/// Norwegian device ("nb") gets Norwegian ("no") chosen.
#[tokio::test]
async fn languages_mark_the_devices_own() {
    let core = Core::temporary("p").unwrap();
    let (tx, mut rx) = Output::channel();
    let mut session = Session::new(core, tx);
    let marked = |reply: &Value| -> Vec<String> {
        let all = reply["result"].as_array().unwrap();
        all.iter()
            .filter(|l| l["device"] == true)
            .map(|l| l["code"].as_str().unwrap().to_owned())
            .collect()
    };
    session
        .handle_text(&json!({"id": 1, "op": "languages", "device": "nb"}).to_string())
        .await;
    assert_eq!(marked(&reply_to(&mut rx, 1).await), ["no"]);
    session
        .handle_text(&json!({"id": 2, "op": "languages"}).to_string())
        .await;
    assert!(marked(&reply_to(&mut rx, 2).await).is_empty());
}

/// The language picker's call answers what was typed, in its order, and
/// leaves the old list call as it was (plans/onboarding-language-picker.md).
#[tokio::test]
async fn the_language_picker_answers_over_the_protocol() {
    let core = Core::temporary("p").unwrap();
    let (tx, mut rx) = Output::channel();
    let mut session = Session::new(core, tx);
    let codes = |list: &Value| -> Vec<String> {
        list.as_array()
            .unwrap()
            .iter()
            .map(|l| l["code"].as_str().unwrap().to_owned())
            .collect()
    };
    session
        .handle_text(&json!({"id": 1, "op": "languagePicker", "device": "en"}).to_string())
        .await;
    let first = reply_to(&mut rx, 1).await["result"].clone();
    assert_eq!(first["noneFirst"], true);
    assert_eq!(codes(&first["suggested"])[0], "en");
    assert_eq!(codes(&first["results"]).len(), 113);
    assert_eq!(first["results"][0]["native"], "Аԥсшәа");
    session
        .handle_text(
            &json!({"id": 2, "op": "languagePicker", "query": "pt br", "chosen": ["tr"]})
                .to_string(),
        )
        .await;
    let found = reply_to(&mut rx, 2).await["result"].clone();
    assert!(found["suggested"].as_array().unwrap().is_empty());
    assert_eq!(codes(&found["results"])[0], "pt-BR");
    session
        .handle_text(
            &json!({"id": 3, "op": "languagePicker", "query": "latino", "audio": true}).to_string(),
        )
        .await;
    assert_eq!(
        codes(&reply_to(&mut rx, 3).await["result"]["results"]),
        ["es"]
    );
    session
        .handle_text(&json!({"id": 4, "op": "languages", "device": "tr"}).to_string())
        .await;
    let old = reply_to(&mut rx, 4).await;
    assert!(old["result"].is_array(), "the old call keeps its array");
}

#[tokio::test]
#[ignore = "network"]
async fn live_home_and_title_over_the_protocol() {
    let core = Core::temporary("p").unwrap();
    let (tx, mut rx) = Output::channel();
    let mut session = Session::new(core, tx);
    session.handle_text(&json!({"id": 1, "op": "installAddon", "url": "https://v3-cinemeta.strem.io/manifest.json"}).to_string()).await;
    assert_eq!(next(&mut rx).await["result"]["name"], "Cinemeta");
    session.handle_text(&json!({"id": 2, "op": "subscribe", "view": "title", "params": {"kind": "series", "id": "tt0944947"}}).to_string()).await;
    let reply = next(&mut rx).await;
    let sub = reply["result"]["sub"].as_u64().unwrap();
    let push = next(&mut rx).await;
    assert_eq!(push["sub"].as_u64(), Some(sub));
    assert!(push["updates"].is_array());
}

/// One local server that is both a stream addon and the media origin.
async fn local_addon() -> String {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let origin = base.clone();
    tokio::spawn(async move {
        while let Ok((mut socket, _)) = listener.accept().await {
            let origin = origin.clone();
            tokio::spawn(async move {
                let mut buf = vec![0u8; 4096];
                let n = socket.read(&mut buf).await.unwrap_or(0);
                let head = String::from_utf8_lossy(&buf[..n]).into_owned();
                let body = if head.starts_with("GET /manifest.json") {
                    json!({"id": "local", "version": "1.0.0", "name": "Local", "types": ["movie"],
                           "resources": ["stream"], "catalogs": []})
                    .to_string()
                } else if head.starts_with("GET /stream/") {
                    json!({"streams": [{"name": "1080p", "url": format!("{origin}/video.mkv"),
                           "behaviorHints": {"filename": "Sintel.2010.1080p.mkv"}}]})
                    .to_string()
                } else {
                    "M".into()
                };
                let reply = format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = socket.write_all(reply.as_bytes()).await;
            });
        }
    });
    base
}

/// A server answering every request with the status its path starts with
/// (`/404/manifest.json` is a 404).
async fn status_server() -> String {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move {
        while let Ok((mut socket, _)) = listener.accept().await {
            tokio::spawn(async move {
                let mut buf = vec![0u8; 4096];
                let n = socket.read(&mut buf).await.unwrap_or(0);
                let head = String::from_utf8_lossy(&buf[..n]).into_owned();
                let status = head.get(5..8).unwrap_or("500").to_owned();
                let reply = format!(
                    "HTTP/1.1 {status} X\r\nContent-Length: 1\r\nConnection: close\r\n\r\nM"
                );
                let _ = socket.write_all(reply.as_bytes()).await;
            });
        }
    });
    base
}

/// Every failed reply carries a `kind` the apps word (apps/shared/
/// error-words.json); the raw text stays in `error` for the log, and no
/// app reads a status out of it.
#[tokio::test]
async fn failures_carry_a_kind() {
    let base = status_server().await;
    let core = Core::temporary("p").unwrap();
    let (tx, mut rx) = Output::channel();
    let mut session = Session::new(core, tx);
    let cases = [
        ("401", "unauthorized"),
        ("403", "forbidden"),
        ("404", "notFound"),
        ("429", "rateLimited"),
        ("503", "serverError"),
        ("418", "httpError"),
        // An answer that is not a manifest is not an addon (QA r1 Q6 row 13).
        ("200", "notAddon"),
    ];
    for (n, (status, kind)) in cases.into_iter().enumerate() {
        let url = format!("{base}/{status}/manifest.json");
        let id = n as u64 + 1;
        let reply = ask(
            &mut session,
            &mut rx,
            json!({"id": id, "op": "installAddon", "url": url}),
        )
        .await;
        assert_eq!(reply["ok"], false, "{reply}");
        assert_eq!(reply["kind"], kind, "{status}: {reply}");
    }
    // A web address that is not a manifest link, most often the addon's home page
    // (QA r1 Q6 row 12); a link that is no web address at all keeps its words.
    for (id, url, kind) in [
        (10, format!("{base}/"), "notAddonLink"),
        (11, "not a link".to_owned(), "invalidUrl"),
    ] {
        let reply = ask(
            &mut session,
            &mut rx,
            json!({"id": id, "op": "installAddon", "url": url}),
        )
        .await;
        assert_eq!(reply["kind"], kind, "{url}: {reply}");
    }
    let reply = ask(
        &mut session,
        &mut rx,
        json!({"id": 20, "op": "addPluginRepo", "url": "http://plugins.example/repo.json"}),
    )
    .await;
    assert_eq!(reply["kind"], "said", "{reply}");
    assert_eq!(reply["error"], "A repository link starts with https.");
    session
        .handle_text("{\"id\": 21, \"op\": \"whatever\"}")
        .await;
    let reply = reply_to(&mut rx, 21).await;
    assert_eq!(reply["kind"], "failed", "{reply}");
    assert!(reply["error"].as_str().unwrap().starts_with("bad request"));
}

/// Waits for a push on `sub` whose last update satisfies `done`.
async fn push_until(
    rx: &mut mpsc::UnboundedReceiver<Outgoing>,
    sub: u64,
    done: impl Fn(&Value) -> bool,
) -> Value {
    loop {
        let message = next(rx).await;
        if message["sub"].as_u64() == Some(sub)
            && let Some(last) = message["updates"].as_array().and_then(|u| u.last())
            && done(last)
        {
            return last.clone();
        }
    }
}

/// The install sheet's preview of a pasted link: what it adds, from where,
/// and nothing written; a link with a sign-in is refused first, as the
/// install is.
#[tokio::test]
async fn a_preview_names_the_addon_and_installs_nothing() {
    let base = local_addon().await;
    let core = Core::temporary("p").unwrap();
    let (tx, mut rx) = Output::channel();
    let mut session = Session::new(core.clone(), tx);
    let url = format!("{base}/manifest.json");
    session
        .handle_text(&json!({"id": 1, "op": "previewAddon", "url": url}).to_string())
        .await;
    let reply = next(&mut rx).await;
    assert_eq!(reply["ok"], true, "{reply}");
    let shown = &reply["result"];
    assert_eq!(shown["name"], "Local");
    assert_eq!(shown["host"], "127.0.0.1");
    assert_eq!(shown["provides"], json!(["stream"]));
    assert_eq!(shown["types"], json!(["movie"]));
    assert_eq!(
        shown["url"], "",
        "a link may hold keys: the app has its own"
    );
    assert!(
        core.library().addons("p").unwrap().is_empty(),
        "nothing installed"
    );
    let theirs = "https://trakt.example/eyJ0b2tlbiI6IngifQ/manifest.json";
    session
        .handle_text(&json!({"id": 2, "op": "previewAddon", "url": theirs}).to_string())
        .await;
    assert_eq!(next(&mut rx).await["code"], "tokenInLink");
    session
        .handle_text(
            &json!({"id": 3, "op": "previewAddon", "url": theirs, "acknowledgeToken": true})
                .to_string(),
        )
        .await;
    let tried = next(&mut rx).await;
    assert_eq!(tried["ok"], false);
    assert_ne!(tried["code"], "tokenInLink", "{tried}");
}

#[tokio::test]
async fn versions_then_playback_then_progress() {
    let base = local_addon().await;
    let core = Core::temporary("p").unwrap();
    let (tx, mut rx) = Output::channel();
    let mut session = Session::new(core.clone(), tx);
    let request = |v: Value| v.to_string();

    session
        .handle_text(&request(
            json!({"id": 1, "op": "installAddon", "url": format!("{base}/manifest.json")}),
        ))
        .await;
    assert_eq!(next(&mut rx).await["ok"], true);

    session
        .handle_text(&request(
            json!({"id": 2, "op": "subscribe", "view": "versions",
            "params": {"kind": "movie", "videoId": "tt1727587", "title": "Sintel"}}),
        ))
        .await;
    let versions = next(&mut rx).await["result"]["sub"].as_u64().unwrap();
    let snapshot = push_until(&mut rx, versions, |s| s["done"] == true).await;
    let key = snapshot["recommended"]["key"].as_str().unwrap().to_owned();

    session
        .handle_text(&request(
            json!({"id": 3, "op": "subscribe", "view": "playback",
            "params": {"versionsSub": versions, "key": key, "kind": "movie",
                       "itemId": "tt1727587", "videoId": "tt1727587", "name": "Sintel"}}),
        ))
        .await;
    let reply = next(&mut rx).await;
    assert_eq!(reply["result"]["snapshot"]["phase"], "resolving", "{reply}");
    let playback = reply["result"]["sub"].as_u64().unwrap();
    let ready = push_until(&mut rx, playback, |s| s["phase"] != "resolving").await;
    assert_eq!(ready["phase"], "ready", "{ready}");
    assert!(
        ready["url"]
            .as_str()
            .unwrap()
            .ends_with("/Sintel.2010.1080p.mkv")
    );

    session
        .handle_text(&request(json!({"id": 4, "op": "command", "sub": playback,
            "command": {"type": "progress", "positionMs": 30000, "durationMs": 888000}})))
        .await;
    assert_eq!(next(&mut rx).await["ok"], true);
    // `duration` needs its number; a report for another version is accepted
    // and ignored (no lookup starts, so no network in this test).
    session
        .handle_text(&request(json!({"id": 41, "op": "command", "sub": playback,
            "command": {"type": "duration", "key": key}})))
        .await;
    assert_eq!(next(&mut rx).await["ok"], false);
    session
        .handle_text(&request(json!({"id": 42, "op": "command", "sub": playback,
            "command": {"type": "duration", "key": "another-version", "durationMs": 888000}})))
        .await;
    assert_eq!(next(&mut rx).await["ok"], true);
    // `subtitleDelay` needs its ms; a URL that is not the core's track (an
    // in-file one) is accepted and changes nothing.
    session
        .handle_text(&request(json!({"id": 45, "op": "command", "sub": playback,
            "command": {"type": "subtitleDelay", "url": "http://127.0.0.1:1/x.vtt"}})))
        .await;
    assert_eq!(next(&mut rx).await["ok"], false);
    session
        .handle_text(&request(json!({"id": 46, "op": "command", "sub": playback,
            "command": {"type": "subtitleDelay", "url": "http://127.0.0.1:1/x.vtt", "ms": -1300}})))
        .await;
    assert_eq!(next(&mut rx).await["ok"], true);
    // With the ratio it is drawn at (a 32-bit float from Kotlin), or one
    // that is not a number (read as the track's own).
    for (id, ratio) in [(47, json!(1.042_708_3)), (48, json!("fast"))] {
        session
            .handle_text(&request(json!({"id": id, "op": "command", "sub": playback,
                "command": {"type": "subtitleDelay", "url": "http://127.0.0.1:1/x.vtt", "ms": 0, "ratio": ratio}})))
            .await;
        assert_eq!(next(&mut rx).await["ok"], true);
    }
    // `speech` (one second of silence) reaches the playback's timeline; a
    // channel that is not the downmix is refused.
    let pcm = "AAAA".repeat(16_000 * 2 / 3);
    session
        .handle_text(&request(json!({"id": 49, "op": "command", "sub": playback,
            "command": {"type": "speech", "gen": 1, "track": "1", "atMs": 30000, "channel": "downmix", "pcm": pcm}})))
        .await;
    assert_eq!(next(&mut rx).await["ok"], true);
    session
        .handle_text(&request(json!({"id": 50, "op": "command", "sub": playback,
            "command": {"type": "speech", "gen": 1, "track": "1", "atMs": 31000, "channel": "centre", "pcm": pcm}})))
        .await;
    assert_eq!(next(&mut rx).await["ok"], false);
    // A failOver about a source already given up on leaves this one playing.
    let gone = ready["attempt"].as_u64().unwrap() - 1;
    session
        .handle_text(&request(json!({"id": 43, "op": "command", "sub": playback,
            "command": {"type": "failOver", "attempt": gone, "error": "late"}})))
        .await;
    assert_eq!(next(&mut rx).await["ok"], true);
    let moved = tokio::time::timeout(
        Duration::from_millis(300),
        push_until(&mut rx, playback, |s| s["phase"] != "ready"),
    )
    .await;
    assert!(moved.is_err(), "{moved:?}");
    // The player reports what failed; the attempt list has the core's words.
    let current = ready["attempt"].as_u64().unwrap();
    session
        .handle_text(&request(json!({"id": 44, "op": "command", "sub": playback,
            "command": {"type": "failOver", "attempt": current, "kind": "http", "status": 404,
                        "error": "The source answered with HTTP 404"}})))
        .await;
    assert_eq!(next(&mut rx).await["ok"], true);
    let failed = push_until(&mut rx, playback, |s| s["phase"] == "failed").await;
    assert_eq!(
        failed["attempts"][0]["error"], "The link no longer exists",
        "{failed}"
    );
    session
        .handle_text(&request(
            json!({"id": 5, "op": "unsubscribe", "sub": playback}),
        ))
        .await;
    // The failed source relearns the versions view, which pushes.
    assert_eq!(reply_to(&mut rx, 5).await["ok"], true);
    assert_eq!(
        core.library().progress("p", "tt1727587").unwrap(),
        Some((30000, 888000))
    );
}

#[tokio::test]
async fn addons_view_follows_disable_and_remove() {
    let base = local_addon().await;
    let core = Core::temporary("p").unwrap();
    let (tx, mut rx) = Output::channel();
    let mut session = Session::new(core, tx);
    let url = format!("{base}/manifest.json");
    session
        .handle_text(&json!({"id": 1, "op": "installAddon", "url": url}).to_string())
        .await;
    assert_eq!(next(&mut rx).await["ok"], true);
    session
        .handle_text(&json!({"id": 2, "op": "subscribe", "view": "addons"}).to_string())
        .await;
    let reply = next(&mut rx).await;
    let sub = reply["result"]["sub"].as_u64().unwrap();
    assert_eq!(
        reply["result"]["snapshot"]["addons"][0]["provides"],
        json!(["stream"])
    );

    session
        .handle_text(
            &json!({"id": 3, "op": "setAddonEnabled", "url": url, "enabled": false}).to_string(),
        )
        .await;
    assert_eq!(next(&mut rx).await["ok"], true);
    let s = push_until(&mut rx, sub, |s| s["addons"][0]["enabled"] == false).await;
    assert_eq!(s["addons"][0]["host"], "127.0.0.1");

    session
        .handle_text(&json!({"id": 4, "op": "removeAddon", "url": url}).to_string())
        .await;
    assert_eq!(next(&mut rx).await["ok"], true);
    push_until(&mut rx, sub, |s| {
        s["addons"].as_array().is_some_and(Vec::is_empty)
    })
    .await;
    session
        .handle_text(&json!({"id": 5, "op": "removeAddon", "url": url}).to_string())
        .await;
    assert_eq!(next(&mut rx).await["ok"], false);
}

#[tokio::test]
async fn sync_account_then_two_devices_share_preferences() {
    let dir = std::env::temp_dir().join(format!("mq-bridge-sync-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let app = mq_sync_server::router(&dir.join("relay.sqlite"), Default::default()).unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let server = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { mq_sync_server::serve(listener, app).await.unwrap() });

    let (tx_a, mut rx_a) = Output::channel();
    let mut a = Session::new(Core::temporary("p").unwrap(), tx_a);
    a.handle_text(
        &json!({"id": 1, "op": "createSyncAccount", "server": server, "name": "Phone"}).to_string(),
    )
    .await;
    let record = next(&mut rx_a).await["result"].clone();
    assert_eq!(record["keys"]["ak"].as_str().unwrap().len(), 64);
    assert_ne!(record["keys"]["ak"], record["keys"]["idKey"]);
    let sync = json!({"op": "syncNow", "record": record});
    a.handle_text(&json!({"id": 9, "op": "syncDevices", "record": record}).to_string())
        .await;
    let devices = next(&mut rx_a).await;
    assert_eq!(
        devices["result"]["members"][0]["name"], "Phone",
        "{devices}"
    );
    assert_eq!(devices["result"]["fingerprint"].as_str().unwrap().len(), 12);
    // Without a fork both sides of the preview are the same, and nothing drops.
    a.handle_text(&json!({"id": 10, "op": "forkPreview", "record": record}).to_string())
        .await;
    let preview = next(&mut rx_a).await;
    assert_eq!(preview["result"]["mine"][0]["name"], "Phone", "{preview}");
    assert_eq!(
        preview["result"]["mine"][0]["thisDevice"], true,
        "{preview}"
    );
    assert_eq!(
        preview["result"]["mine"], preview["result"]["server"],
        "{preview}"
    );
    assert_eq!(preview["result"]["drops"], json!([]), "{preview}");
    assert_eq!(preview["result"]["onServer"], true, "{preview}");
    assert_eq!(preview["result"]["kits"], json!([]), "{preview}");
    assert!(
        preview["result"]["head"]
            .as_str()
            .is_some_and(|h| h.len() == 64),
        "{preview}"
    );

    a.handle_text(
        &json!({"id": 2, "op": "setPrefs", "patch": {"subtitleLanguages": ["tur"]}}).to_string(),
    )
    .await;
    assert_eq!(next(&mut rx_a).await["ok"], true);
    let mut push = sync.clone();
    push["id"] = json!(3);
    a.handle_text(&push.to_string()).await;
    let report = next(&mut rx_a).await;
    assert!(
        report["result"]["pushed"].as_u64().unwrap() >= 1,
        "{report}"
    );

    let (tx_b, mut rx_b) = Output::channel();
    let core_b = Core::temporary("p").unwrap();
    let mut b = Session::new(core_b.clone(), tx_b);
    let mut pull = sync.clone();
    pull["id"] = json!(4);
    b.handle_text(&pull.to_string()).await;
    assert_eq!(next(&mut rx_b).await["ok"], true);
    assert_eq!(core_b.prefs().subtitle_languages, ["tur"]);

    let mut bad = sync.clone();
    bad["id"] = json!(5);
    bad["record"]["keys"]["ak"] = json!("zz");
    b.handle_text(&bad.to_string()).await;
    assert_eq!(next(&mut rx_b).await["ok"], false);
    // Errors an app acts on carry a code next to the message.
    let mut far = sync;
    far["id"] = json!(6);
    far["record"]["server"] = json!("http://sync.example.com");
    b.handle_text(&far.to_string()).await;
    let failed = next(&mut rx_b).await;
    assert_eq!(failed["code"], "insecure", "{failed}");

    // An approval ended with cancelPairing rotates the key at once.
    let http = mq_http::HttpClient::new(mq_http::ClientConfig::default()).unwrap();
    let tv = mq_sync::pair::start_pairing_as(&http, &server, "Den\u{202E}", Some("tv"))
        .await
        .unwrap();
    // The sheet reads the code through the core: the name cleaned.
    a.handle_text(&json!({"id": 9, "op": "readPairingCode", "qr": tv.qr}).to_string())
        .await;
    let read = next(&mut rx_a).await;
    assert_eq!(read["result"]["name"], "Den", "{read}");
    assert_eq!(read["result"]["form"], "tv", "{read}");
    // A link from a screen that is not on this network (loopback never is)
    // approves nothing (plans/tv-qr-login.md Q2).
    a.handle_text(
        &json!({"id": 10, "op": "approvePairing", "record": record, "qr": tv.qr}).to_string(),
    )
    .await;
    let refused = next(&mut rx_a).await;
    assert_eq!(refused["code"], "scanRequired", "{refused}");
    a.handle_text(
        &json!({"id": 11, "op": "approvePairing", "record": record, "qr": tv.qr, "via": "scan", "unlocked": true}).to_string(),
    )
    .await;
    let approved = next(&mut rx_a).await;
    assert!(
        approved["result"]["member"]
            .as_str()
            .is_some_and(|m| !m.is_empty()),
        "{approved}"
    );
    let after = approved["result"]["record"].clone();
    a.handle_text(
        &json!({"id": 12, "op": "cancelPairing", "record": after, "qr": tv.qr}).to_string(),
    )
    .await;
    let cancelled = next(&mut rx_a).await;
    assert_eq!(cancelled["result"]["keys"]["epoch"], 1, "{cancelled}");

    // Only the owner makes a kit (D17); its reply names its own entry in
    // the device list.
    a.handle_text(
        &json!({"id": 16, "op": "createRecoveryKit", "record": cancelled["result"]}).to_string(),
    )
    .await;
    assert_eq!(next(&mut rx_a).await["code"], "notOwner");
    let (tx_k, mut rx_k) = Output::channel();
    let mut owner_a = Session::new(Core::temporary("default").unwrap(), tx_k);
    owner_a
        .handle_text(
            &json!({"id": 1, "op": "createRecoveryKit", "record": cancelled["result"]}).to_string(),
        )
        .await;
    let made = next(&mut rx_k).await;
    let kit_id = made["result"]["id"].clone();
    a.handle_text(
        &json!({"id": 17, "op": "syncDevices", "record": made["result"]["record"]}).to_string(),
    )
    .await;
    let listed = next(&mut rx_a).await;
    let members = listed["result"]["members"]
        .as_array()
        .expect("a device list");
    assert!(
        members
            .iter()
            .any(|m| m["id"] == kit_id && m["kit"] == true),
        "{kit_id} not a kit in {listed}"
    );

    // A made-up record (another account's) wipes nothing: refused with its own code.
    a.handle_text(
        &json!({"id": 14, "op": "createSyncAccount", "server": server, "name": "Other"})
            .to_string(),
    )
    .await;
    let other = next(&mut rx_a).await["result"].clone();
    a.handle_text(&json!({"id": 15, "op": "signOut", "record": other, "local": true}).to_string())
        .await;
    let refused = next(&mut rx_a).await;
    assert_eq!(refused["code"], "wrongRecord", "{refused}");

    // Leaving here only answers without any relay: this record names a dead one.
    let mut dead = record.clone();
    dead["server"] = json!("http://127.0.0.1:9");
    a.handle_text(&json!({"id": 13, "op": "signOut", "record": dead, "local": true}).to_string())
        .await;
    let left = next(&mut rx_a).await;
    assert_eq!(left["ok"], true, "{left}");

    // Only the owner profile deletes the account; this session runs as "p".
    a.handle_text(&json!({"id": 18, "op": "deleteAccount", "record": other}).to_string())
        .await;
    let refused = next(&mut rx_a).await;
    assert_eq!(refused["code"], "notOwner", "{refused}");
    // The owner's answer comes once the relay confirmed; the account then
    // answers `accountGone` to every sync.
    let (tx_o, mut rx_o) = Output::channel();
    let mut owner = Session::new(Core::temporary("default").unwrap(), tx_o);
    owner
        .handle_text(&json!({"id": 1, "op": "deleteAccount", "record": other}).to_string())
        .await;
    let deleted = next(&mut rx_o).await;
    assert_eq!(deleted["result"], json!({}), "{deleted}");
    a.handle_text(&json!({"id": 19, "op": "syncNow", "record": other}).to_string())
        .await;
    let gone = next(&mut rx_a).await;
    assert_eq!(gone["code"], "accountGone", "{gone}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A sync against a relay that never answers must not hold up the requests
/// after it (a sync on foreground used to delay playback commands).
#[tokio::test]
async fn a_hanging_sync_does_not_block_other_requests() {
    let dir = std::env::temp_dir().join(format!("mq-bridge-hang-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let app = mq_sync_server::router(&dir.join("relay.sqlite"), Default::default()).unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let server = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { mq_sync_server::serve(listener, app).await.unwrap() });
    let (tx, mut rx) = Output::channel();
    let mut session = Session::new(Core::temporary("p").unwrap(), tx);
    session
        .handle_text(
            &json!({"id": 1, "op": "createSyncAccount", "server": server, "name": "Phone"})
                .to_string(),
        )
        .await;
    let mut record = next(&mut rx).await["result"].clone();

    // A relay that accepts connections and never answers.
    let silent = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    record["server"] = json!(format!("http://{}", silent.local_addr().unwrap()));
    tokio::spawn(async move {
        let mut held = Vec::new();
        while let Ok((socket, _)) = silent.accept().await {
            held.push(socket);
        }
    });
    let sync = json!({"id": 2, "op": "syncNow", "record": record}).to_string();
    tokio::time::timeout(Duration::from_secs(2), session.handle_text(&sync))
        .await
        .expect("the request loop does not wait for the sync");
    session
        .handle_text(&json!({"id": 3, "op": "setPrefs", "patch": {}}).to_string())
        .await;
    let reply = next(&mut rx).await;
    assert_eq!(reply["id"], 3, "{reply}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// Sends `request` and returns the result of its successful reply.
async fn ok(
    session: &mut Session,
    rx: &mut mpsc::UnboundedReceiver<Outgoing>,
    request: Value,
) -> Value {
    session.handle_text(&request.to_string()).await;
    let reply = next(rx).await;
    assert_eq!(reply["ok"], true, "{reply}");
    reply["result"].clone()
}

#[tokio::test]
async fn debrid_records_round_trip_through_the_bridge() {
    let core = Core::temporary("p").unwrap();
    let (tx, mut rx) = Output::channel();
    let mut session = Session::new(core, tx);
    let (s, rx) = (&mut session, &mut rx);
    let reply = ok(s, rx, json!({"id": 1, "op": "subscribe", "view": "debrid"})).await;
    let sub = reply["sub"].as_u64().unwrap();
    // Debrid is the device's: the view stays open through a lock, and
    // every call works on a locked session.
    ok(s, rx, json!({"id": 2, "op": "lockSession"})).await;
    // As a JavaScript number this would lose its low bits.
    let generation = "fffffffffffffffffffffffffffffff1";
    let answer = ok(
        s,
        rx,
        json!({"id": 3, "op": "restoreDebrid", "records": [{
        "service": "premiumize", "generation": generation, "revision": 1,
        "credential": {"kind": "key", "key": "pm"}
    }], "tombstones": []}),
    )
    .await;
    assert_eq!(answer, json!({"refused": [], "tombstones": []}));
    let pushed = push_until(rx, sub, |v| {
        v["accounts"].as_array().is_some_and(|a| !a.is_empty())
    })
    .await;
    assert_eq!(
        pushed["accounts"],
        json!([{"service": "premiumize", "generation": generation, "state": "ok"}])
    );
    let reply = ok(
        s,
        rx,
        json!({"id": 4, "op": "setDebridKey", "service": "torbox", "key": "tb"}),
    )
    .await;
    let torbox = reply["generation"].as_str().unwrap().to_owned();
    assert_eq!(torbox.len(), 32);
    let pushed = push_until(rx, sub, |v| {
        v["pending"].as_array().is_some_and(|p| !p.is_empty())
    })
    .await;
    assert_eq!(
        pushed["pending"],
        json!([{"service": "torbox", "generation": torbox, "revision": 1,
                "credential": {"kind": "key", "key": "tb"}}])
    );
    ok(
        s,
        rx,
        json!({"id": 5, "op": "ackDebrid", "service": "torbox",
        "generation": torbox, "revision": 1}),
    )
    .await;
    push_until(rx, sub, |v| v["pending"] == json!([])).await;
    ok(
        s,
        rx,
        json!({"id": 6, "op": "disconnectDebrid", "service": "premiumize",
        "generation": generation}),
    )
    .await;
    let pushed = push_until(rx, sub, |v| {
        v["accounts"].as_array().is_some_and(|a| a.len() == 1)
    })
    .await;
    assert_eq!(pushed["accounts"][0]["service"], "torbox");
    // A sign-in is a screen: not while locked.
    s.handle_text(
        &json!({"id": 7, "op": "subscribe", "view": "debridLogin",
        "params": {"service": "torbox"}})
        .to_string(),
    )
    .await;
    assert_eq!(next(rx).await["ok"], false);
}

/// C19: a consumer that never reads under a burst. The reserved bytes stay
/// within the budget, the output closes with `overflow` once, and nothing is
/// queued after it; the session keeps answering requests without growing.
#[tokio::test]
async fn a_stalled_consumer_never_holds_more_than_the_budget() {
    const BUDGET: usize = 64 * 1024;
    let (tx, mut rx) = Output::with_limits(BUDGET, 4 * 1024);
    let out = tx.clone();
    let mut session = Session::new(Core::temporary("p").unwrap(), tx);
    let mut most = 0;
    for id in 1..=10_000 {
        session
            .handle_text(&json!({ "id": id, "op": "ping" }).to_string())
            .await;
        most = most.max(out.reserved());
    }
    assert!(most <= BUDGET, "reserved {most} of {BUDGET}");
    assert!(out.is_closed());
    let mut messages = 0;
    let mut overflow = 0;
    while let Ok(message) = rx.try_recv() {
        match message {
            Outgoing::Message { .. } => messages += 1,
            Outgoing::Overflow => overflow += 1,
        }
    }
    assert_eq!(overflow, 1);
    assert!(messages < 10_000, "{messages} queued");
    assert_eq!(out.reserved(), 0, "everything given back once dropped");
    // After the overflow nothing more is queued.
    session
        .handle_text(&json!({ "id": 10_001, "op": "ping" }).to_string())
        .await;
    assert!(rx.try_recv().is_err());
}

/// C19: a snapshot over the message limit opens no view; the client gets a
/// failed subscribe with `code: tooLarge`.
#[tokio::test]
async fn an_oversized_snapshot_opens_no_view() {
    // Small enough that the profiles picker's snapshot does not fit.
    let (tx, mut rx) = Output::with_limits(1024 * 1024, 120);
    let mut session = Session::new(Core::temporary("p").unwrap(), tx);
    session
        .handle_text(
            &json!({ "id": 1, "op": "subscribe", "view": "profiles", "params": {} }).to_string(),
        )
        .await;
    let reply = next(&mut rx).await;
    assert_eq!(reply["id"], 1);
    assert_eq!(reply["ok"], false);
    assert_eq!(reply["code"], "tooLarge");
    // The view was not kept: unsubscribing its would-be id finds nothing.
    session
        .handle_text(&json!({ "id": 2, "op": "unsubscribe", "sub": 1 }).to_string())
        .await;
    assert_eq!(next(&mut rx).await["ok"], false);
}

/// `useServerRoster` takes back the head `forkPreview` showed: a call without
/// it is refused before anything is read or written.
#[tokio::test]
async fn use_server_roster_without_a_head_is_refused() {
    let (tx, mut rx) = Output::channel();
    let mut session = Session::new(Core::temporary("p").unwrap(), tx);
    let record = SyncConfig {
        server: "https://relay.example".into(),
        device_token: "t".into(),
        member: Hex([1; 32]),
        keys: Bundle {
            v: 1,
            account: Hex([2; 16]),
            genesis: Hex([3; 32]),
            epoch: 0,
            ak: Hex([4; 32]),
            id_key: Hex([5; 32]),
        },
        checkpoint: RosterHead {
            seq: 0,
            hash: Hex([6; 32]),
        },
        relay_id: Hex([7; 16]),
        revision: 0,
    };
    session
        .handle_text(
            &json!({"id": 1, "op": "useServerRoster", "record": record, "drop": []}).to_string(),
        )
        .await;
    let reply = next(&mut rx).await;
    assert_eq!(reply["ok"], false, "{reply}");
    assert!(
        reply["error"]
            .as_str()
            .is_some_and(|e| e.contains("missing field `head`")),
        "{reply}"
    );
}

/// The defaults over the protocol (plans/m13-default-addons.md): read, then
/// installed with a switch off; and a pasted link carrying a sign-in is
/// refused until confirmed, before anything is fetched.
#[tokio::test]
async fn defaults_and_links_with_a_sign_in_over_the_protocol() {
    let (tx, mut rx) = Output::channel();
    let mut session = Session::new(Core::temporary("p").unwrap(), tx);
    session
        .handle_text(&json!({"id": 1, "op": "defaultAddons"}).to_string())
        .await;
    let listed = next(&mut rx).await;
    let addons = listed["result"]["addons"].as_array().unwrap();
    // The eleven addons, then the two plugin repositories (R7).
    assert_eq!(addons.len(), 13, "{listed}");
    assert_eq!(addons[11]["group"], "plugins");
    assert_eq!(addons[11]["key"], "nuvio-mhr");
    assert_eq!(addons[12]["key"], "nuvio-dexter");
    assert_eq!(addons[1]["key"], "torrentio");
    assert_eq!(addons[1]["installed"], "absent");
    session
        .handle_text(
            &json!({"id": 2, "op": "installDefaults", "choices": [
                {"key": "cinemeta", "on": true}, {"key": "torrentio", "on": false}]})
            .to_string(),
        )
        .await;
    assert_eq!(next(&mut rx).await["ok"], true);
    session
        .handle_text(&json!({"id": 3, "op": "defaultAddons"}).to_string())
        .await;
    let listed = next(&mut rx).await;
    assert_eq!(listed["result"]["addons"][1]["installed"], "off");
    assert_eq!(listed["result"]["addons"][0]["installed"], "on");
    assert_eq!(
        listed["result"]["addons"][2]["installed"], "absent",
        "a key left out is not installed"
    );

    let theirs = "https://trakt.example/eyJ0b2tlbiI6IngifQ/manifest.json";
    session
        .handle_text(&json!({"id": 4, "op": "installAddon", "url": theirs}).to_string())
        .await;
    let refused = next(&mut rx).await;
    assert_eq!(refused["ok"], false);
    assert_eq!(refused["code"], "tokenInLink", "{refused}");
    // Percent-encoded JSON settings are read too.
    let encoded = "https://a.example/%7B%22apikey%22%3A%22k%22%7D/manifest.json";
    session
        .handle_text(&json!({"id": 5, "op": "installAddon", "url": encoded}).to_string())
        .await;
    assert_eq!(next(&mut rx).await["code"], "tokenInLink");
    // Acknowledged, the install goes ahead (here it then fails to reach the made-up host).
    session
        .handle_text(
            &json!({"id": 6, "op": "installAddon", "url": theirs, "acknowledgeToken": true})
                .to_string(),
        )
        .await;
    let tried = next(&mut rx).await;
    assert_eq!(tried["ok"], false);
    assert_ne!(tried["code"], "tokenInLink", "{tried}");
}

/// A device that pairs into or recovers a sync account gets the account's
/// addons by sync: it never starts at the defaults step, also before its
/// first sync has stored the roster. One that creates an account still
/// gets the recommended addons.
#[tokio::test]
async fn joining_a_sync_account_ends_the_defaults_step() {
    use mq_runtime::views::pairing::{PairingSnapshot, PairingView};
    let dir = std::env::temp_dir().join(format!("mq-bridge-join-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let app = mq_sync_server::router(&dir.join("relay.sqlite"), Default::default()).unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let server = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { mq_sync_server::serve(listener, app).await.unwrap() });

    let core_a = Core::temporary("p").unwrap();
    assert!(core_a.addons_fresh());
    let (tx_a, mut rx_a) = Output::channel();
    let mut a = Session::new(core_a.clone(), tx_a);
    a.handle_text(
        &json!({"id": 1, "op": "createSyncAccount", "server": server, "name": "Phone"}).to_string(),
    )
    .await;
    let record = next(&mut rx_a).await["result"].clone();
    // A new account has nothing to bring: the recommended addons still come
    // (plans/accounts.md 3.3), also once its first sync stored the roster.
    assert!(core_a.addons_fresh(), "created an account");
    a.handle_text(&json!({"id": 40, "op": "syncNow", "record": record}).to_string())
        .await;
    let synced = next(&mut rx_a).await;
    assert_eq!(synced["ok"], true, "{synced}");
    assert!(core_a.library().in_sync_account().unwrap());
    assert!(core_a.addons_fresh(), "created, then synced");
    let record = match &synced["result"]["record"] {
        Value::Null => record,
        stored => stored.clone(),
    };

    // Paired: B shows its QR, A approves it, B joins with nothing asked.
    let core_b = Core::temporary("p").unwrap();
    assert!(core_b.addons_fresh());
    // An addons view open through the join drops `fresh` at once.
    let view = mq_runtime::views::addons::AddonsView::open(&core_b);
    assert!(view.snapshot().fresh);
    let pairing = PairingView::open(&core_b, &server, "TV", Some("tv"));
    let until = |want: fn(&PairingSnapshot) -> bool| {
        let pairing = &pairing;
        async move {
            tokio::time::timeout(Duration::from_secs(20), async {
                loop {
                    let now = pairing.snapshot();
                    if want(&now) {
                        return now;
                    }
                    tokio::time::sleep(Duration::from_millis(20)).await;
                }
            })
            .await
            .expect("pairing moved on")
        }
    };
    let PairingSnapshot::Waiting { qr, .. } =
        until(|s| matches!(s, PairingSnapshot::Waiting { .. })).await
    else {
        unreachable!()
    };
    a.handle_text(
        &json!({"id": 2, "op": "approvePairing", "record": record, "qr": qr, "via": "scan", "unlocked": true}).to_string(),
    )
    .await;
    let approved = next(&mut rx_a).await;
    assert_eq!(approved["ok"], true, "{approved}");
    until(|s| matches!(s, PairingSnapshot::Joined { .. })).await;
    assert!(!core_b.addons_fresh(), "paired");
    tokio::time::timeout(Duration::from_secs(5), async {
        while view.snapshot().fresh {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the open addons view follows the join");

    // Recovered with a kit, which the owner makes (D17).
    let (tx_k, mut rx_k) = Output::channel();
    let mut owner_a = Session::new(Core::temporary("default").unwrap(), tx_k);
    owner_a
        .handle_text(
            &json!({"id": 3, "op": "createRecoveryKit", "record": approved["result"]["record"]})
                .to_string(),
        )
        .await;
    let made = next(&mut rx_k).await;
    let core_c = Core::temporary("p").unwrap();
    assert!(core_c.addons_fresh());
    let (tx_c, mut rx_c) = Output::channel();
    let mut c = Session::new(core_c.clone(), tx_c);
    c.handle_text(
        &json!({"id": 1, "op": "recover", "server": server, "kit": made["result"]["kit"], "name": "Laptop"})
            .to_string(),
    )
    .await;
    let recovered = next(&mut rx_c).await;
    assert_eq!(recovered["ok"], true, "{recovered}");
    assert!(!core_c.addons_fresh(), "recovered");
    let _ = std::fs::remove_dir_all(&dir);
}

#[path = "../../mq-sync-server/tests/support/mock_oidc.rs"]
mod mock_oidc;

/// A relay with sign-in through the mock provider (route id `mock`): the
/// mock, the relay's address, and its directory (remove it after).
async fn sign_in_relay(name: &str) -> (mock_oidc::Mock, String, std::path::PathBuf) {
    let mock = mock_oidc::Mock::start(0).await;
    let dir = std::env::temp_dir().join(format!("mq-bridge-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let server = format!("http://{}", listener.local_addr().unwrap());
    let identity: mq_sync_server::IdentityFile = serde_json::from_value(json!({
        "key": "3".repeat(64),
        "publicUrl": server,
        "oidc": [{ "id": "mock", "issuer": mock.url, "clientId": "marquee", "clientSecret": "s" }],
        "email": {
            "accessKeyId": mock_oidc::MAIL_KEY_ID, "secretAccessKey": mock_oidc::MAIL_SECRET,
            "from": "noreply@example.org", "endpoint": mock.url,
        },
    }))
    .unwrap();
    let config = mq_sync_server::Config {
        public_host: Some("127.0.0.1".into()),
        identity: Some(identity),
        ..Default::default()
    };
    let app = mq_sync_server::router(&dir.join("relay.sqlite"), config).unwrap();
    tokio::spawn(async move { mq_sync_server::serve(listener, app).await.unwrap() });
    (mock, server, dir)
}

/// A proxy in front of `target` whose first `POST /v1/auth/token` never
/// reaches the relay (502, as a gateway whose upstream dropped); everything
/// else passes through.
async fn flaky_proxy(target: String) -> String {
    use axum::response::IntoResponse;
    use std::sync::atomic::{AtomicBool, Ordering};
    let dropped = std::sync::Arc::new(AtomicBool::new(false));
    let app = axum::Router::new().fallback(move |request: axum::extract::Request| {
        let (target, dropped) = (target.clone(), dropped.clone());
        async move {
            if request.uri().path() == "/v1/auth/token" && !dropped.swap(true, Ordering::Relaxed) {
                return (axum::http::StatusCode::BAD_GATEWAY, "upstream gone").into_response();
            }
            let (parts, body) = request.into_parts();
            let body = axum::body::to_bytes(body, usize::MAX).await.unwrap();
            let mut ask = reqwest::Client::new()
                .request(parts.method, format!("{target}{}", parts.uri))
                .body(body);
            if let Some(kind) = parts.headers.get("content-type") {
                ask = ask.header("content-type", kind);
            }
            let answer = ask.send().await.unwrap();
            let status = answer.status();
            (status, answer.bytes().await.unwrap()).into_response()
        }
    });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    url
}

/// Passkeys over the protocol (plans/accounts.md 3.1): saved from a PRF
/// output, opened again by `recover {prf}`, whose record carries `via`.
/// Over a plain link from another machine neither is taken: the output is
/// a key.
#[tokio::test]
async fn passkeys_over_the_protocol() {
    use base64::Engine as _;
    let dir = std::env::temp_dir().join(format!("mq-bridge-passkey-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let app = mq_sync_server::router(&dir.join("relay.sqlite"), Default::default()).unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let server = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { mq_sync_server::serve(listener, app).await.unwrap() });
    let session = |private: bool| {
        let (tx, rx) = Output::channel();
        (
            Session::over(Core::temporary("default").unwrap(), tx, private),
            rx,
        )
    };
    let b64 = |bytes: [u8; 32]| base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(bytes);
    let prf = b64([5u8; 32]);
    let (mut phone, mut phone_rx) = session(true);
    let made = ask(
        &mut phone,
        &mut phone_rx,
        json!({"id": 1, "op": "createSyncAccount", "server": server, "name": "Phone", "form": "phone"}),
    )
    .await;
    let record = made["result"].clone();
    // Sent padded, as a platform encoder may: taken.
    let saved = ask(
        &mut phone,
        &mut phone_rx,
        json!({"id": 2, "op": "savePasskey", "record": record, "prf": format!("{prf}="), "label": "Passkey, saved on the phone"}),
    )
    .await;
    let kit_id = saved["result"]["id"].clone();
    assert!(
        kit_id.is_string() && saved["result"]["kit"].is_null(),
        "{saved}"
    );
    let record = saved["result"]["record"].clone();
    // The save probe (3.1): this passkey already opens the account.
    let here = ask(
        &mut phone,
        &mut phone_rx,
        json!({"id": 3, "op": "savePasskey", "record": record, "prf": prf, "label": "x"}),
    )
    .await;
    assert_eq!(here["code"], "kitHere", "{here}");
    let mut joined = Vec::new();
    for (name, form) in [("Laptop", "computer"), ("Desk", "computer")] {
        let (mut device, mut rx) = session(true);
        let back = ask(
            &mut device,
            &mut rx,
            json!({"id": 1, "op": "recover", "server": server, "prf": prf, "name": name, "form": form}),
        )
        .await;
        assert_eq!(back["result"]["via"], "passkey", "{back}");
        assert!(
            back["result"]["record"]["deviceToken"].is_string(),
            "{back}"
        );
        assert!(
            back["result"]["record"]["via"].is_null(),
            "beside the record, never in it"
        );
        joined.push((device, rx, back["result"]["record"].clone()));
    }
    let devices = ask(
        &mut phone,
        &mut phone_rx,
        json!({"id": 4, "op": "syncDevices", "record": record}),
    )
    .await;
    // Each device hears what the others changed (3.2) until it acknowledges
    // it: the phone, of the two that joined with its passkey (caught up by
    // the list above), and never of its own save.
    let heard = |reply: &Value| -> Vec<(String, String)> {
        let said = reply["result"]["announcements"].as_array().unwrap();
        said.iter()
            .map(|a| {
                (
                    a["kind"].as_str().unwrap().into(),
                    a["name"].as_str().unwrap().into(),
                )
            })
            .collect()
    };
    let heard_kinds = |reply: &Value| -> Vec<String> {
        let said = reply["result"]["announcements"].as_array().unwrap();
        said.iter()
            .map(|a| a["kind"].as_str().unwrap().into())
            .collect()
    };
    let round = json!({"id": 40, "op": "syncNow", "record": record});
    let report = ask(&mut phone, &mut phone_rx, round).await;
    let two = [
        ("device".into(), "Laptop".into()),
        ("device".into(), "Desk".into()),
    ];
    assert_eq!(heard(&report), two, "{report}");
    assert_eq!(report["result"]["announcements"][1]["by"], kit_id);
    let ids: Vec<Value> = report["result"]["announcements"]
        .as_array()
        .unwrap()
        .iter()
        .map(|a| a["id"].clone())
        .collect();
    // A join is the owner's to dismiss: another profile sees it, and its OK
    // is refused and clears nothing (B P3-2).
    let made = json!({"id": 36, "op": "createProfile", "name": "Kid", "avatar": "fox:amber"});
    let made = ask(&mut phone, &mut phone_rx, made).await;
    let kid = made["result"]["profiles"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["name"] == "Kid")
        .unwrap()["id"]
        .clone();
    let to_kid = json!({"id": 37, "op": "switchProfile", "profile": kid});
    assert_eq!(ask(&mut phone, &mut phone_rx, to_kid).await["ok"], true);
    let ack = json!({"id": 38, "op": "ackAnnouncements", "ids": [ids[0]]});
    assert_eq!(
        ask(&mut phone, &mut phone_rx, ack).await["code"],
        "notOwner"
    );
    let round = json!({"id": 39, "op": "syncNow", "record": record});
    let seen = ask(&mut phone, &mut phone_rx, round).await;
    assert_eq!(heard(&seen), two, "{seen}");
    let back = json!({"id": 35, "op": "switchProfile", "profile": "default"});
    assert_eq!(ask(&mut phone, &mut phone_rx, back).await["ok"], true);
    // OK on the first only: the second comes again.
    let ack = json!({"id": 41, "op": "ackAnnouncements", "ids": [ids[0]]});
    assert_eq!(
        ask(&mut phone, &mut phone_rx, ack).await["result"],
        json!({})
    );
    let round = json!({"id": 42, "op": "syncNow", "record": record});
    let again = ask(&mut phone, &mut phone_rx, round).await;
    assert_eq!(heard(&again), [two[1].clone()], "{again}");
    let ack = json!({"id": 43, "op": "ackAnnouncements", "ids": [ids[1]]});
    ask(&mut phone, &mut phone_rx, ack).await;
    let round = json!({"id": 44, "op": "syncNow", "record": record});
    assert_eq!(heard(&ask(&mut phone, &mut phone_rx, round).await), []);
    let account = devices["result"]["account"].as_str().unwrap().to_owned();
    assert_eq!(
        account.len(),
        22,
        "16 bytes as base64url, the passkey's user.id"
    );
    let members = devices["result"]["members"].as_array().unwrap();
    let kit = members.iter().find(|m| m["kit"] == true).unwrap();
    assert_eq!(kit["passkey"], true, "{kit}");
    assert_eq!(kit["name"], "Passkey, saved on the phone");
    let laptop = members.iter().find(|m| m["name"] == "Laptop").unwrap();
    let desk = members.iter().find(|m| m["name"] == "Desk").unwrap();
    assert_eq!(
        (laptop["form"].as_str(), laptop["viaPasskey"].as_bool()),
        (Some("computer"), Some(true))
    );
    let lost = ask(
        &mut phone,
        &mut phone_rx,
        json!({"id": 5, "op": "lostPreview", "record": record, "lost": laptop["id"]}),
    )
    .await;
    assert_eq!(
        lost["result"]["passkeyJoined"],
        json!([desk["id"]]),
        "{lost}"
    );

    // Kits are the owner's to make (D17).
    let (mut kid, mut kid_rx) = {
        let (tx, rx) = Output::channel();
        (Session::new(Core::temporary("p").unwrap(), tx), rx)
    };
    for request in [
        json!({"id": 1, "op": "createRecoveryKit", "record": record}),
        json!({"id": 2, "op": "savePasskey", "record": record, "prf": b64([6; 32]), "label": "x"}),
    ] {
        let refused = ask(&mut kid, &mut kid_rx, request).await;
        assert_eq!(refused["code"], "notOwner", "{refused}");
    }

    // Removed, it is never let in again; and at the cap, no ninth kit.
    let removed = ask(
        &mut phone,
        &mut phone_rx,
        json!({"id": 6, "op": "removeDevice", "record": record, "device": kit_id}),
    )
    .await;
    let mut record = removed["result"].clone();
    let dropped = ask(
        &mut phone,
        &mut phone_rx,
        json!({"id": 7, "op": "savePasskey", "record": record, "prf": prf, "label": "x"}),
    )
    .await;
    assert_eq!(dropped["code"], "kitDropped", "{dropped}");
    let kit = json!({"id": 8, "op": "createRecoveryKit", "record": record});
    record = ask(&mut phone, &mut phone_rx, kit).await["result"]["record"].clone();
    for n in 0..7u8 {
        let saved = ask(
            &mut phone,
            &mut phone_rx,
            json!({"id": 10 + u64::from(n), "op": "savePasskey", "record": record, "prf": b64([20 + n; 32]), "label": "x"}),
        )
        .await;
        record = saved["result"]["record"].clone();
    }
    let full = ask(
        &mut phone,
        &mut phone_rx,
        json!({"id": 30, "op": "savePasskey", "record": record, "prf": b64([40; 32]), "label": "x"}),
    )
    .await;
    assert_eq!(full["code"], "tooManyKits", "{full}");
    // The laptop hears what came after its own join: Desk, the passkey the
    // phone removed, its recovery kit and its seven saves.
    let (mut laptop, mut laptop_rx, laptop_record) = joined.remove(0);
    let round = json!({"id": 2, "op": "syncNow", "record": laptop_record});
    let report = ask(&mut laptop, &mut laptop_rx, round).await;
    let kinds: Vec<String> = heard_kinds(&report);
    let mut expected = vec!["device".to_owned(), "removed".to_owned(), "kit".to_owned()];
    expected.resize(10, "passkey".to_owned());
    assert_eq!(kinds, expected, "{report}");
    let said = &report["result"]["announcements"];
    assert_eq!(said[1]["name"], "Passkey, saved on the phone");
    // A recovery kit made elsewhere is a way in, like a passkey: another
    // profile cannot dismiss it, but may dismiss a removal (B P2-2).
    let made = json!({"id": 3, "op": "createProfile", "name": "Kid", "avatar": "fox:amber"});
    let made = ask(&mut laptop, &mut laptop_rx, made).await;
    let kid = made["result"]["profiles"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["name"] == "Kid")
        .unwrap()["id"]
        .clone();
    let to_kid = json!({"id": 4, "op": "switchProfile", "profile": kid});
    assert_eq!(ask(&mut laptop, &mut laptop_rx, to_kid).await["ok"], true);
    let ack = json!({"id": 5, "op": "ackAnnouncements", "ids": [said[2]["id"]]});
    assert_eq!(
        ask(&mut laptop, &mut laptop_rx, ack).await["code"],
        "notOwner"
    );
    let ack = json!({"id": 6, "op": "ackAnnouncements", "ids": [said[1]["id"]]});
    assert_eq!(ask(&mut laptop, &mut laptop_rx, ack).await["ok"], true);
    drop((joined, laptop, laptop_rx));

    let (mut laptop, mut laptop_rx) = session(true);
    let (mut far, mut far_rx) = session(false);
    for request in [
        json!({"id": 1, "op": "savePasskey", "record": record, "prf": prf, "label": "x"}),
        json!({"id": 2, "op": "recover", "server": server, "prf": prf, "name": "x"}),
    ] {
        let refused = ask(&mut far, &mut far_rx, request).await;
        assert_eq!(refused["code"], "plainLink", "{refused}");
    }
    let both = ask(
        &mut laptop,
        &mut laptop_rx,
        json!({"id": 2, "op": "recover", "server": server, "prf": prf, "kit": "AAAA", "name": "x"}),
    )
    .await;
    assert_eq!(both["ok"], false, "a kit or a passkey, not both");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A native sign-in whose token request was lost on the way (no definite
/// answer): the flow stays, and the same token succeeds when sent again.
#[tokio::test]
async fn a_native_sign_in_sent_again_after_a_lost_request() {
    let (mock, server, dir) = sign_in_relay("retry").await;
    let proxy = flaky_proxy(server).await;
    let (tx, mut rx) = Output::channel();
    let mut s = Session::new(Core::temporary("default").unwrap(), tx);
    let mut ask = async |request: Value| {
        let id = request["id"].as_u64().unwrap();
        s.handle_text(&request.to_string()).await;
        reply_to(&mut rx, id).await
    };
    let started =
        ask(json!({"id": 1, "op": "nativeSignInStart", "server": proxy, "provider": "mock"})).await;
    let flow = &started["result"]["flow"];
    let token = mock.sign(mock.claims(
        "marquee",
        "alice",
        started["result"]["nonce"].as_str().unwrap(),
    ));
    let lost = ask(json!({"id": 2, "op": "nativeSignIn", "flow": flow, "idToken": token})).await;
    assert_eq!(lost["ok"], false, "{lost}");
    let again = ask(json!({"id": 3, "op": "nativeSignIn", "flow": flow, "idToken": token})).await;
    assert_eq!(again["result"]["phase"], "new", "{again}");
    // Taken: the flow is gone from the core now.
    let twice = ask(json!({"id": 4, "op": "nativeSignIn", "flow": flow, "idToken": token})).await;
    assert_eq!(twice["code"], "wrongFlow", "{twice}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// Sign-in over the protocol (plans/accounts.md 3.4), against the relay and
/// its mock provider: the relay's providers, a native sheet's token and the
/// brokered `signIn` view each end in a ticket; the ticket makes an account
/// linked to the identity, which the next sign-in finds. A flow this
/// session did not start is refused; a return for another flow is ignored,
/// a cancelled one fails the view. Links and unlinks answer `{record}`, the
/// owner only (D16); any profile reads the links and cancels a deletion.
#[tokio::test]
async fn sign_in_over_the_protocol() {
    let (mock, server, dir) = sign_in_relay("signin").await;
    let (tx, mut rx) = Output::channel();
    let mut s = Session::new(Core::temporary("default").unwrap(), tx);
    let mut ask = async |request: Value| {
        let id = request["id"].as_u64().unwrap();
        s.handle_text(&request.to_string()).await;
        reply_to(&mut rx, id).await
    };
    let offered = ask(json!({"id": 20, "op": "relayInfo", "server": server})).await;
    assert_eq!(
        offered["result"],
        json!({ "providers": ["email", "mock"] }),
        "{offered}"
    );
    let started =
        ask(json!({"id": 1, "op": "nativeSignInStart", "server": server, "provider": "mock"}))
            .await;
    let (flow, nonce) = (
        &started["result"]["flow"],
        started["result"]["nonce"].as_str().unwrap(),
    );
    assert!(
        started["result"]["expiresMs"].as_u64().unwrap() > 0,
        "{started}"
    );
    let token = mock.sign(mock.claims("marquee", "alice", nonce));
    let signed = ask(json!({"id": 2, "op": "nativeSignIn", "flow": flow, "idToken": token})).await;
    assert_eq!(signed["result"]["phase"], "new", "{signed}");
    let ticket = &signed["result"]["ticket"];
    let made = ask(json!({"id": 3, "op": "createSyncAccount", "server": server, "name": "Phone", "ticket": ticket})).await;
    let record = made["result"].clone();
    let links = ask(json!({"id": 4, "op": "identities", "record": record})).await;
    assert_eq!(
        links["result"]["links"].as_array().map(Vec::len),
        Some(1),
        "{links}"
    );
    let refused = ask(json!({"id": 5, "op": "nativeSignIn", "flow": "nope", "idToken": "x"})).await;
    assert_eq!(refused["code"], "wrongFlow", "{refused}");

    mock.next(mock_oidc::Next::Pick("alice".into()));
    let params = json!({"server": server, "provider": "mock", "return": "momotus://auth"});
    s.handle_text(
        &json!({"id": 6, "op": "subscribe", "view": "signIn", "params": params}).to_string(),
    )
    .await;
    let sub = reply_to(&mut rx, 6).await["result"]["sub"]
        .as_u64()
        .unwrap();
    let browser = push_until(&mut rx, sub, |u| u["phase"] == "browser").await;
    let fragment = mock_oidc::browse(browser["url"].as_str().unwrap()).await;
    s.handle_text(
        &json!({"id": 7, "op": "command", "sub": sub, "command": {"type": "returned", "fragment": fragment}})
            .to_string(),
    )
    .await;
    let found = push_until(&mut rx, sub, |u| {
        u["phase"] == "found" || u["phase"] == "failed"
    })
    .await;
    assert_eq!(found["account"], record["keys"]["account"], "{found}");

    // A return for another flow is ignored; this flow's cancel fails the view.
    mock.next(mock_oidc::Next::Cancel);
    s.handle_text(
        &json!({"id": 8, "op": "subscribe", "view": "signIn", "params": params}).to_string(),
    )
    .await;
    let sub = reply_to(&mut rx, 8).await["result"]["sub"]
        .as_u64()
        .unwrap();
    let browser = push_until(&mut rx, sub, |u| u["phase"] == "browser").await;
    assert!(browser["expiresMs"].as_u64().unwrap() > 0, "{browser}");
    let returned = |id: u64, fragment: &str| {
        json!({"id": id, "op": "command", "sub": sub, "command": {"type": "returned", "fragment": fragment}})
            .to_string()
    };
    s.handle_text(&returned(9, "flow=another&code=x&relay=127.0.0.1"))
        .await;
    let cancelled = mock_oidc::browse(browser["url"].as_str().unwrap()).await;
    s.handle_text(&returned(10, &cancelled)).await;
    let failed = push_until(&mut rx, sub, |u| u["phase"] == "failed").await;
    assert_eq!(failed["code"], "cancelled", "{failed}");

    // Link and unlink: `{record}` (none: the stored token was good).
    let mut ask = async |request: Value| {
        let id = request["id"].as_u64().unwrap();
        s.handle_text(&request.to_string()).await;
        reply_to(&mut rx, id).await
    };
    let bob =
        ask(json!({"id": 11, "op": "nativeSignInStart", "server": server, "provider": "mock"}))
            .await;
    let token = mock.sign(mock.claims("marquee", "bob", bob["result"]["nonce"].as_str().unwrap()));
    let bob = ask(
        json!({"id": 12, "op": "nativeSignIn", "flow": bob["result"]["flow"], "idToken": token}),
    )
    .await;
    let ticket = &bob["result"]["ticket"];
    let linked =
        ask(json!({"id": 13, "op": "linkIdentity", "record": record, "ticket": ticket})).await;
    assert_eq!(linked["result"], json!({ "record": null }), "{linked}");
    let links = ask(json!({"id": 14, "op": "identities", "record": record})).await;
    let links = links["result"]["links"].as_array().unwrap().clone();
    assert_eq!(links.len(), 2);
    let link = &links[1]["link"];

    // Another profile reads the links and cancels a deletion; it does not
    // change who signs in.
    let (tx_p, mut rx_p) = Output::channel();
    let mut p = Session::new(Core::temporary("p").unwrap(), tx_p);
    let mut ask_p = async |request: Value| {
        let id = request["id"].as_u64().unwrap();
        p.handle_text(&request.to_string()).await;
        reply_to(&mut rx_p, id).await
    };
    let refused =
        ask_p(json!({"id": 1, "op": "unlinkIdentity", "record": record, "link": link})).await;
    assert_eq!(refused["code"], "notOwner", "{refused}");
    let refused =
        ask_p(json!({"id": 2, "op": "linkIdentity", "record": record, "ticket": ticket})).await;
    assert_eq!(refused["code"], "notOwner", "{refused}");
    let read = ask_p(json!({"id": 3, "op": "identities", "record": record})).await;
    assert_eq!(
        read["result"]["links"].as_array().map(Vec::len),
        Some(2),
        "{read}"
    );
    let kept = ask_p(json!({"id": 4, "op": "cancelDeletion", "record": record})).await;
    assert_eq!(kept["result"], json!({ "record": null }), "{kept}");

    let unlinked =
        ask(json!({"id": 15, "op": "unlinkIdentity", "record": record, "link": link})).await;
    assert_eq!(unlinked["result"], json!({ "record": null }), "{unlinked}");
    let links = ask(json!({"id": 16, "op": "identities", "record": record})).await;
    assert_eq!(
        links["result"]["links"].as_array().map(Vec::len),
        Some(1),
        "{links}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// A device that left the account can never sync its Trakt sign-out, so its
/// flag stops counting on the devices still there (B P3-3): the last device
/// of the account to sign out of Trakt ends the profile's use of it.
#[tokio::test]
async fn a_device_that_left_no_longer_counts_as_signed_in_to_trakt() {
    use base64::Engine as _;
    let dir = std::env::temp_dir().join(format!("mq-bridge-trakt-left-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let app = mq_sync_server::router(&dir.join("relay.sqlite"), Default::default()).unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let server = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { mq_sync_server::serve(listener, app).await.unwrap() });
    let open = |name: &str, device: u64| {
        let config = mq_runtime::CoreConfig {
            data_dir: dir.join(name),
            profile_id: "default".into(),
            device_id: device,
        };
        let core = Core::open(config).unwrap();
        let (tx, rx) = Output::channel();
        (core.clone(), Session::over(core, tx, true), rx)
    };
    struct Peer {
        session: Session,
        rx: mpsc::UnboundedReceiver<Outgoing>,
        id: u64,
    }
    impl Peer {
        async fn ask(&mut self, mut request: Value) -> Value {
            self.id += 1;
            request["id"] = json!(self.id);
            self.session.handle_text(&request.to_string()).await;
            let reply = reply_to(&mut self.rx, self.id).await;
            assert_eq!(reply["ok"], true, "{request} -> {reply}");
            reply["result"].clone()
        }
        /// Rounds until the record settles, storing it like an app does.
        async fn settle(&mut self, mut record: Value) -> Value {
            loop {
                let report = self.ask(json!({"op": "syncNow", "record": record})).await;
                if !report["record"].is_null() {
                    record = report["record"].clone();
                }
                if report["again"] != true {
                    return record;
                }
            }
        }
    }
    let (phone_core, session, rx) = open("phone", 11);
    let mut phone = Peer { session, rx, id: 0 };
    let (laptop_core, session, rx) = open("laptop", 22);
    let mut laptop = Peer { session, rx, id: 0 };
    let made = json!({"op": "createSyncAccount", "server": server, "name": "Phone"});
    let record = phone.ask(made).await;
    let prf = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode([7u8; 32]);
    let save = json!({"op": "savePasskey", "record": record, "prf": prf, "label": "x"});
    let record = phone.ask(save).await["record"].clone();
    let join = json!({"op": "recover", "server": server, "prf": prf, "name": "Laptop"});
    let laptop_record = laptop.ask(join).await["record"].clone();

    // Both signed in to Trakt on the owner profile, as `setTrakt` marks it.
    for core in [&phone_core, &laptop_core] {
        let flag = format!("trakt.device.{}", core.clock().device());
        for key in [flag.as_str(), "trakt.account"] {
            core.library()
                .set_setting("default", key, "\"someone\"", core.clock())
                .unwrap();
        }
    }
    let laptop_record = laptop.settle(laptop_record).await;
    let record = phone.settle(record).await;
    // The laptop leaves still signed in: its flag stays in the account.
    laptop
        .ask(json!({"op": "signOut", "record": laptop_record}))
        .await;
    phone.settle(record).await;
    phone.ask(json!({"op": "traktSignOut"})).await;
    let account = phone_core
        .library()
        .settings("default")
        .unwrap()
        .into_iter()
        .find_map(|(k, v)| (k == "trakt.account").then_some(v));
    assert_eq!(
        account.as_deref(),
        Some("null"),
        "no device of it is signed in"
    );
    drop((phone, laptop, phone_core, laptop_core));
    let _ = std::fs::remove_dir_all(&dir);
}

/// An addon server answering only its manifest, under its own id.
async fn manifest_only(id: &str) -> String {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/manifest.json", listener.local_addr().unwrap());
    let body = json!({"id": id, "version": "1.0.0", "name": id, "types": ["movie"],
                      "resources": ["stream"], "catalogs": []})
    .to_string();
    tokio::spawn(async move {
        while let Ok((mut socket, _)) = listener.accept().await {
            let body = body.clone();
            tokio::spawn(async move {
                let mut buf = vec![0u8; 4096];
                let _ = socket.read(&mut buf).await;
                let reply = format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = socket.write_all(reply.as_bytes()).await;
            });
        }
    });
    url
}

/// The owner's ask (plans/accounts-social-sync.md 13): addons follow the
/// person across devices through a real relay. A installs, moves and
/// removes; B joins and its Addons view shows A's list in A's order; then
/// B edits and A shows B's.
#[tokio::test]
async fn addons_follow_the_account_both_ways_through_a_relay() {
    use mq_runtime::views::addons::AddonsView;
    use mq_runtime::views::pairing::{PairingSnapshot, PairingView};
    let dir = std::env::temp_dir().join(format!("mq-bridge-addons-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let app = mq_sync_server::router(&dir.join("relay.sqlite"), Default::default()).unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let server = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { mq_sync_server::serve(listener, app).await.unwrap() });
    let (one, two, three) = (
        manifest_only("one").await,
        manifest_only("two").await,
        manifest_only("three").await,
    );

    let core_a = Core::temporary("default").unwrap();
    let (tx_a, mut rx_a) = Output::channel();
    let mut a = Session::new(core_a.clone(), tx_a);
    let mut id = 100;
    let mut call = |request: Value| {
        id += 1;
        let mut request = request;
        request["id"] = json!(id);
        (id, request.to_string())
    };
    let (n, text) = call(json!({"op": "createSyncAccount", "server": server, "name": "Phone"}));
    a.handle_text(&text).await;
    let mut record_a = reply_to(&mut rx_a, n).await["result"].clone();
    for request in [
        json!({"op": "installAddon", "url": one}),
        json!({"op": "installAddon", "url": two}),
        json!({"op": "installAddon", "url": three}),
        json!({"op": "moveAddon", "url": three, "to": 0}),
        json!({"op": "removeAddon", "url": two}),
    ] {
        let (n, text) = call(request);
        a.handle_text(&text).await;
        assert_eq!(reply_to(&mut rx_a, n).await["ok"], true);
    }
    let shown = |core: &Core| -> Vec<String> {
        AddonsView::open(core)
            .snapshot()
            .addons
            .into_iter()
            .map(|a| a.url)
            .collect()
    };
    assert_eq!(shown(&core_a), [three.clone(), one.clone()]);
    let (n, text) = call(json!({"op": "syncNow", "record": record_a}));
    a.handle_text(&text).await;
    let synced = reply_to(&mut rx_a, n).await;
    assert_eq!(synced["ok"], true, "{synced}");
    if !synced["result"]["record"].is_null() {
        record_a = synced["result"]["record"].clone();
    }

    // B joins by the QR, A approving.
    let core_b = Core::temporary("default").unwrap();
    let (tx_b, mut rx_b) = Output::channel();
    let mut b = Session::new(core_b.clone(), tx_b);
    let pairing = PairingView::open(&core_b, &server, "Tablet", Some("tablet"));
    let until = |want: fn(&PairingSnapshot) -> bool| {
        let pairing = &pairing;
        async move {
            tokio::time::timeout(Duration::from_secs(20), async {
                loop {
                    let now = pairing.snapshot();
                    if want(&now) {
                        return now;
                    }
                    tokio::time::sleep(Duration::from_millis(20)).await;
                }
            })
            .await
            .expect("pairing moved on")
        }
    };
    let PairingSnapshot::Waiting { qr, .. } =
        until(|s| matches!(s, PairingSnapshot::Waiting { .. })).await
    else {
        unreachable!()
    };
    let (n, text) = call(
        json!({"op": "approvePairing", "record": record_a, "qr": qr, "via": "scan", "unlocked": true}),
    );
    a.handle_text(&text).await;
    let approved = reply_to(&mut rx_a, n).await;
    assert_eq!(approved["ok"], true, "{approved}");
    record_a = approved["result"]["record"].clone();
    let PairingSnapshot::Joined { record, .. } =
        until(|s| matches!(s, PairingSnapshot::Joined { .. })).await
    else {
        unreachable!()
    };
    let mut record_b = serde_json::to_value(&*record).unwrap();
    let (n, text) = call(json!({"op": "syncNow", "record": record_b}));
    b.handle_text(&text).await;
    let synced = reply_to(&mut rx_b, n).await;
    assert_eq!(synced["ok"], true, "{synced}");
    if !synced["result"]["record"].is_null() {
        record_b = synced["result"]["record"].clone();
    }
    // A syncs again (a profile whose list predates the defaults step is
    // given the newer defaults on each device after its pull, and those
    // meet too); after that both show one list in one order.
    let (n, text) = call(json!({"op": "syncNow", "record": record_a}));
    a.handle_text(&text).await;
    let synced = reply_to(&mut rx_a, n).await;
    assert_eq!(synced["ok"], true, "{synced}");
    if !synced["result"]["record"].is_null() {
        record_a = synced["result"]["record"].clone();
    }
    let (n, text) = call(json!({"op": "syncNow", "record": record_b}));
    b.handle_text(&text).await;
    assert_eq!(reply_to(&mut rx_b, n).await["ok"], true);
    let mine = |list: Vec<String>| -> Vec<String> {
        list.into_iter()
            .filter(|u| *u == one || *u == two || *u == three)
            .collect()
    };
    assert_eq!(
        shown(&core_b),
        shown(&core_a),
        "B shows A's list in A's order"
    );
    assert_eq!(mine(shown(&core_b)), [three.clone(), one.clone()]);

    // B edits: two back at the top, three removed; A follows.
    for request in [
        json!({"op": "installAddon", "url": two}),
        json!({"op": "moveAddon", "url": two, "to": 0}),
        json!({"op": "removeAddon", "url": three}),
    ] {
        let (n, text) = call(request);
        b.handle_text(&text).await;
        assert_eq!(reply_to(&mut rx_b, n).await["ok"], true);
    }
    let (n, text) = call(json!({"op": "syncNow", "record": record_b}));
    b.handle_text(&text).await;
    assert_eq!(reply_to(&mut rx_b, n).await["ok"], true);
    let (n, text) = call(json!({"op": "syncNow", "record": record_a}));
    a.handle_text(&text).await;
    let synced = reply_to(&mut rx_a, n).await;
    assert_eq!(synced["ok"], true, "{synced}");
    let (n, text) = call(json!({"op": "syncNow", "record": record_b}));
    b.handle_text(&text).await;
    assert_eq!(reply_to(&mut rx_b, n).await["ok"], true);
    assert_eq!(
        shown(&core_a),
        shown(&core_b),
        "A shows B's list in B's order"
    );
    assert_eq!(
        mine(shown(&core_a)),
        [two.clone(), one.clone()],
        "A shows B's edits"
    );

    // A recommended addon the account was given, turned off on B, stays off
    // on both, through more rounds on each.
    let given = shown(&core_a)
        .into_iter()
        .find(|u| *u != one && *u != two && *u != three)
        .expect("the newer defaults were given");
    let (n, text) = call(json!({"op": "setAddonEnabled", "url": given, "enabled": false}));
    b.handle_text(&text).await;
    assert_eq!(reply_to(&mut rx_b, n).await["ok"], true);
    for _ in 0..2 {
        let (n, text) = call(json!({"op": "syncNow", "record": record_b}));
        b.handle_text(&text).await;
        assert_eq!(reply_to(&mut rx_b, n).await["ok"], true);
        let (n, text) = call(json!({"op": "syncNow", "record": record_a}));
        a.handle_text(&text).await;
        assert_eq!(reply_to(&mut rx_a, n).await["ok"], true);
    }
    let enabled = |core: &Core| {
        AddonsView::open(core)
            .snapshot()
            .addons
            .into_iter()
            .find(|a| a.url == given)
            .map(|a| a.enabled)
    };
    assert_eq!(
        (enabled(&core_a), enabled(&core_b)),
        (Some(false), Some(false)),
        "off stays off"
    );
    assert_eq!(shown(&core_a), shown(&core_b));
    let _ = std::fs::remove_dir_all(&dir);
}

/// A title page's `titleVisible` reaches its view; without `visible` it is
/// refused, and a view that is not a title page has no such command.
#[tokio::test]
async fn title_visible_reaches_the_title_view() {
    let core = Core::temporary("p").unwrap();
    let (tx, mut rx) = Output::channel();
    let mut session = Session::new(core, tx);
    session
        .handle_text(
            &json!({"id": 1, "op": "subscribe", "view": "title", "params": {"kind": "movie", "id": "tt0111161"}})
                .to_string(),
        )
        .await;
    let reply = reply_to(&mut rx, 1).await;
    assert_eq!(reply["ok"], true, "{reply}");
    let sub = reply["result"]["sub"].as_u64().unwrap();
    let command = |id: u64, command: Value| {
        json!({"id": id, "op": "command", "sub": sub, "command": command}).to_string()
    };
    session
        .handle_text(&command(
            2,
            json!({"type": "titleVisible", "visible": true}),
        ))
        .await;
    assert_eq!(reply_to(&mut rx, 2).await["ok"], true);
    session
        .handle_text(&command(3, json!({"type": "titleVisible"})))
        .await;
    let reply = reply_to(&mut rx, 3).await;
    assert_eq!(reply["ok"], false);
    assert_eq!(reply["error"], "visible missing");
    session
        .handle_text(&json!({"id": 4, "op": "subscribe", "view": "home"}).to_string())
        .await;
    let home = reply_to(&mut rx, 4).await["result"]["sub"]
        .as_u64()
        .unwrap();
    session
        .handle_text(
            &json!({"id": 5, "op": "command", "sub": home, "command": {"type": "titleVisible", "visible": true}})
                .to_string(),
        )
        .await;
    assert_eq!(reply_to(&mut rx, 5).await["ok"], false);
}

/// Email sign-in over the protocol (plans/accounts-email.md): the code
/// mailed, a wrong one keeps the flow, the right one gives `new`; an
/// unknown flow and a malformed address answer their codes.
#[tokio::test]
async fn email_sign_in_over_the_protocol() {
    let (mock, server, dir) = sign_in_relay("email").await;
    let (tx, mut rx) = Output::channel();
    let mut s = Session::new(Core::temporary("default").unwrap(), tx);
    let mut ask = async |request: Value| {
        let id = request["id"].as_u64().unwrap();
        s.handle_text(&request.to_string()).await;
        reply_to(&mut rx, id).await
    };
    let bad =
        ask(json!({"id": 1, "op": "emailSignInStart", "server": server, "email": "nope"})).await;
    assert_eq!(bad["code"], "badAddress", "{bad}");
    let started = ask(
        json!({"id": 2, "op": "emailSignInStart", "server": server, "email": "Zoe@Example.org"}),
    )
    .await;
    let flow = started["result"]["flow"].clone();
    assert!(
        started["result"]["expiresMs"].as_u64().unwrap() > 0,
        "{started}"
    );
    let code = mock.code("zoe@example.org");
    let wrong = if code == "000000" { "111111" } else { "000000" };
    let missed = ask(json!({"id": 3, "op": "emailSignIn", "flow": flow, "code": wrong})).await;
    assert_eq!(missed["code"], "wrongCode", "{missed}");
    let short = ask(json!({"id": 4, "op": "emailSignIn", "flow": flow, "code": "123"})).await;
    assert_eq!(short["code"], "badCode", "{short}");
    let spaced = format!("{} {}", &code[..3], &code[3..]);
    let signed = ask(json!({"id": 5, "op": "emailSignIn", "flow": flow, "code": spaced})).await;
    assert_eq!(signed["result"]["phase"], "new", "{signed}");
    let again = ask(json!({"id": 6, "op": "emailSignIn", "flow": flow, "code": code})).await;
    assert_eq!(again["code"], "wrongFlow", "used once: {again}");
    let wait = ask(
        json!({"id": 7, "op": "emailSignInStart", "server": server, "email": "zoe@example.org"}),
    )
    .await;
    assert_eq!(wait["code"], "emailWait", "{wait}");
    let _ = std::fs::remove_dir_all(dir);
}

/// The owner's rule (plans/tv-qr-login.md Q5): the TV's code renews itself
/// for as long as the screen is open, with nothing pressed. Two codes end,
/// and the third still signs the screen in.
#[tokio::test]
async fn the_code_renews_itself_and_still_signs_the_screen_in() {
    use mq_runtime::views::pairing::{PairingSnapshot, PairingView};
    let dir = std::env::temp_dir().join(format!("mq-bridge-renew-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let config = mq_sync_server::Config {
        pairing_ms: 3_000,
        ..Default::default()
    };
    let app = mq_sync_server::router(&dir.join("relay.sqlite"), config).unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let server = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { mq_sync_server::serve(listener, app).await.unwrap() });

    let core_a = Core::temporary("p").unwrap();
    let (tx_a, mut rx_a) = Output::channel();
    let mut a = Session::new(core_a.clone(), tx_a);
    a.handle_text(
        &json!({"id": 1, "op": "createSyncAccount", "server": server, "name": "Phone"}).to_string(),
    )
    .await;
    let record = next(&mut rx_a).await["result"].clone();

    let core_b = Core::temporary("p").unwrap();
    let pairing = PairingView::open(&core_b, &server, "TV", Some("tv"));
    let mut seen: Vec<String> = Vec::new();
    tokio::time::timeout(Duration::from_secs(30), async {
        while seen.len() < 3 {
            if let PairingSnapshot::Waiting { qr, .. } = pairing.snapshot()
                && seen.last() != Some(&qr)
            {
                seen.push(qr);
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .expect("two codes ended and a third showed, with nothing pressed");
    a.handle_text(
        &json!({"id": 2, "op": "approvePairing", "record": record, "qr": seen[2], "via": "scan", "unlocked": true}).to_string(),
    )
    .await;
    let approved = next(&mut rx_a).await;
    assert_eq!(approved["ok"], true, "{approved}");
    tokio::time::timeout(Duration::from_secs(20), async {
        while !matches!(pairing.snapshot(), PairingSnapshot::Joined { by: Some(ref by), .. } if by == "Phone") {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .expect("joined, and says who let it in");

    // "Not you?" after the screen already pulled: its next round says it
    // was removed, so it drops to the doors instead of a stale Home.
    let PairingSnapshot::Joined {
        record: tv_record, ..
    } = pairing.snapshot()
    else {
        unreachable!()
    };
    let (tx_b, mut rx_b) = Output::channel();
    let mut b = Session::new(core_b, tx_b);
    let round = json!({"id": 1, "op": "syncNow", "record": tv_record});
    let pulled = ask(&mut b, &mut rx_b, round.clone()).await;
    assert_eq!(pulled["ok"], true, "{pulled}");
    let device = approved["result"]["member"].clone();
    let record = approved["result"]["record"].clone();
    let removed = ask(
        &mut a,
        &mut rx_a,
        json!({"id": 3, "op": "removeDevice", "record": record, "device": device}),
    )
    .await;
    assert_eq!(removed["ok"], true, "{removed}");
    let dropped = ask(&mut b, &mut rx_b, round).await;
    assert_eq!(dropped["code"], "dropped", "{dropped}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// What a phone signed in with puts in front of a TV signed in by its QR: the
/// TV's first pull holds every register of every synced collection (profiles,
/// kids and locks, addons and their order, the library, Continue Watching,
/// watched marks, settings, remembered streams), the same as on the phone.
#[tokio::test]
async fn a_screen_signed_in_by_qr_gets_the_whole_account() {
    use mq_library::{AddonRow, AllowedRow, LibraryItemRow, ProgressRow, SyncCursor, coll};
    use mq_runtime::views::pairing::{PairingSnapshot, PairingView};
    let dir = std::env::temp_dir().join(format!("mq-bridge-whole-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let app = mq_sync_server::router(&dir.join("relay.sqlite"), Default::default()).unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let server = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { mq_sync_server::serve(listener, app).await.unwrap() });

    // The phone's own data, from before it signed in.
    let phone = Core::temporary("p").unwrap();
    let (lib, clock) = (phone.library(), phone.clock());
    lib.update_profile("p", "Ada", "fox", 0, clock).unwrap();
    // A kids profile needs the owner's PIN first.
    let pin = "$argon2id$v=19$m=1,t=1,p=1$c2FsdA$aGFzaA";
    lib.set_pin_hash(mq_library::OWNER, Some(pin), clock)
        .unwrap();
    lib.create_kids_profile("kid", "Kid", "owl", clock).unwrap();
    let allowed = AllowedRow {
        item_id: "tt9".into(),
        kind: "movie".into(),
        name: "Allowed".into(),
        names: vec![],
        poster: None,
        allowed: true,
        added_ms: 1,
    };
    assert!(lib.write_allowed("kid", &allowed, &phone.hlc()).unwrap());
    lib.create_profile("guest", "Guest", "cat", clock).unwrap();
    lib.delete_profile("guest", clock).unwrap();
    lib.edit_addons("p", clock, |rows: &mut Vec<AddonRow>| {
        rows.push(AddonRow {
            transport_url: "https://addon.example/manifest.json".into(),
            manifest_json: "{\"id\":\"org.example\"}".into(),
            position: 0,
            enabled: true,
            allow_private: false,
        });
        Ok::<_, mq_library::LibraryError>(())
    })
    .unwrap();
    let item = LibraryItemRow {
        item_id: "tt1".into(),
        kind: "movie".into(),
        name: "Saved".into(),
        poster: None,
        poster_shape: None,
        added_ms: 1,
    };
    lib.upsert_item("p", &item, true, clock).unwrap();
    let progress = |video_id| ProgressRow {
        video_id,
        item_id: video_id,
        position_ms: 600_000,
        duration_ms: 6_000_000,
        updated_ms: 1,
    };
    lib.set_progress("p", progress("tt1"), clock).unwrap();
    lib.set_progress("p", progress("tt3"), clock).unwrap();
    lib.dismiss("p", "tt3", clock).unwrap();
    lib.set_watched("p", "tt2", "tt2", true, clock).unwrap();
    lib.set_setting("p", "subtitleLanguages", "[\"tur\"]", clock)
        .unwrap();
    lib.set_stream_memory("p", "tt1", Some("g"), "{\"key\":\"1\"}", clock)
        .unwrap();

    // It signs in (here: makes the account) and its first sync sends it all;
    // the second sends the recommended addons its first round gave it.
    let (tx_a, mut rx_a) = Output::channel();
    let mut a = Session::new(phone.clone(), tx_a);
    let made = ask(
        &mut a,
        &mut rx_a,
        json!({"id": 1, "op": "createSyncAccount", "server": server, "name": "Phone"}),
    )
    .await;
    let record = made["result"].clone();
    for id in [2, 3] {
        let sent = ask(
            &mut a,
            &mut rx_a,
            json!({"id": id, "op": "syncNow", "record": record}),
        )
        .await;
        assert_eq!(sent["ok"], true, "{sent}");
    }
    let all = |core: &Core| {
        core.library()
            .changed_since(&SyncCursor::default(), 100_000)
            .unwrap()
    };
    let mine = all(&phone);

    // The TV shows its QR; the phone scans it and approves.
    // A device of its own (temporary cores all share device 1): per-device
    // registers such as `sync.member.<device>` stay apart, as on real devices.
    let tv = Core::open(mq_runtime::CoreConfig {
        data_dir: dir.join("tv"),
        profile_id: "p".into(),
        device_id: 2,
    })
    .unwrap();
    let pairing = PairingView::open(&tv, &server, "Living room TV", Some("tv"));
    let qr = tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            if let PairingSnapshot::Waiting { qr, .. } = pairing.snapshot() {
                return qr;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .expect("the TV shows a code");
    let approved = ask(
        &mut a,
        &mut rx_a,
        json!({"id": 3, "op": "approvePairing", "record": record, "qr": qr, "via": "scan", "unlocked": true}),
    )
    .await;
    assert_eq!(approved["ok"], true, "{approved}");
    let tv_record = tokio::time::timeout(Duration::from_secs(20), async {
        loop {
            if let PairingSnapshot::Joined { record, .. } = pairing.snapshot() {
                return record;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .expect("the TV joined");

    // Its first pull.
    let (tx_b, mut rx_b) = Output::channel();
    let mut b = Session::new(tv.clone(), tx_b);
    let pulled = ask(
        &mut b,
        &mut rx_b,
        json!({"id": 1, "op": "syncNow", "record": tv_record}),
    )
    .await;
    assert_eq!(pulled["ok"], true, "{pulled}");

    let theirs = all(&tv);
    let colls: std::collections::BTreeSet<u8> = mine.iter().map(|r| r.coll).collect();
    let every = [
        coll::PROFILES,
        coll::ITEMS,
        coll::PROGRESS,
        coll::WATCHED,
        coll::SETTINGS,
        coll::STREAM_MEMORY,
        coll::PROFILE_LOCK,
        coll::PROFILE_GONE,
        coll::PROFILE_ACCESS,
        coll::ALLOWED,
        coll::DISMISSED,
        coll::ADDON,
        coll::ADDON_ORDER,
    ];
    assert!(
        every.iter().all(|c| colls.contains(c)),
        "the phone holds every collection: {colls:?}"
    );
    // Each register as the same version (a manifest refresh keeps its hlc),
    // or with the same value (what both made untouched, at their own zero).
    for r in &mine {
        assert!(
            theirs.iter().any(|t| t.coll == r.coll
                && t.key == r.key
                && (t.hlc == r.hlc || t.value == r.value)),
            "the TV lacks {r:?}"
        );
    }
    // And what the TV's screens read from it.
    let urls = |core: &Core| -> Vec<String> {
        let rows = core.library().addons("p").unwrap();
        rows.into_iter().map(|a| a.transport_url).collect()
    };
    assert!(urls(&tv).contains(&"https://addon.example/manifest.json".to_string()));
    assert_eq!(urls(&tv), urls(&phone), "the same addons in the same order");
    let cw = tv.library().continue_watching("p", 10).unwrap();
    assert_eq!(cw.len(), 1, "tt1 only: tt3 was taken off");
    assert!(tv.library().is_gone("guest").unwrap());
    let _ = std::fs::remove_dir_all(&dir);
}

/// The plugin ops over the protocol: the list, and a link that is no
/// repository refused before anything is asked or written.
#[tokio::test]
async fn plugin_repositories_over_the_protocol() {
    let (tx, mut rx) = Output::channel();
    let mut session = Session::new(Core::temporary("p").unwrap(), tx);
    let listed = ask(&mut session, &mut rx, json!({"id": 1, "op": "plugins"})).await;
    assert_eq!(listed["result"]["available"], true, "{listed}");
    assert_eq!(listed["result"]["repos"], json!([]));
    let refused = ask(
        &mut session,
        &mut rx,
        json!({"id": 2, "op": "addPluginRepo", "url": "http://example.com/"}),
    )
    .await;
    assert_eq!(refused["ok"], false, "{refused}");
    let switched = ask(
        &mut session,
        &mut rx,
        json!({"id": 3, "op": "setPluginEnabled", "url": "https://x.test/manifest.json", "plugin": "a", "enabled": false}),
    )
    .await;
    assert_eq!(switched["ok"], true, "{switched}");
}

/// Plans/2026-12-18-subtitle-menu-versions-panel.md 2.4.5: `showLarger`
/// lists the versions over the size filter's cap (the snapshot then says
/// nothing is left out), `show: false` leaves them out again, and anything
/// but a bool is refused.
#[tokio::test]
async fn show_larger_takes_an_optional_bool() {
    let core = Core::temporary("p").unwrap();
    let (tx, mut rx) = Output::channel();
    let mut session = Session::new(core, tx);
    let subscribed = ask(
        &mut session,
        &mut rx,
        json!({"id": 1, "op": "subscribe", "view": "versions",
               "params": {"kind": "movie", "videoId": "tt1727587", "title": "Sintel"}}),
    )
    .await;
    let sub = subscribed["result"]["sub"].as_u64().unwrap();
    let capped = |s: &Value| s.get("largerHidden").is_some_and(|l| !l.is_null());
    let lifted = |s: &Value| s.get("largerHidden").is_some_and(Value::is_null);
    push_until(&mut rx, sub, |s| s["done"] == true && capped(s)).await;
    // The reply, and the snapshot the command pushed, in either order.
    async fn answered(
        session: &mut Session,
        rx: &mut mpsc::UnboundedReceiver<Outgoing>,
        sub: u64,
        id: u64,
        command: Value,
        pushed: impl Fn(&Value) -> bool,
    ) -> Value {
        let request = json!({"id": id, "op": "command", "sub": sub, "command": command});
        session.handle_text(&request.to_string()).await;
        let (mut reply, mut seen) = (None, false);
        while reply.is_none() || !seen {
            let message = next(rx).await;
            if message["id"].as_u64() == Some(id) {
                reply = Some(message);
            } else if message["sub"].as_u64() == Some(sub)
                && let Some(last) = message["updates"].as_array().and_then(|u| u.last())
            {
                seen |= pushed(last);
            }
        }
        reply.unwrap()
    }
    let shown = answered(
        &mut session,
        &mut rx,
        sub,
        2,
        json!({"type": "showLarger"}),
        lifted,
    )
    .await;
    assert_eq!(shown["ok"], true, "{shown}");
    let hidden = answered(
        &mut session,
        &mut rx,
        sub,
        3,
        json!({"type": "showLarger", "show": false}),
        capped,
    )
    .await;
    assert_eq!(hidden["ok"], true, "{hidden}");
    let refused = ask(
        &mut session,
        &mut rx,
        json!({"id": 4, "op": "command", "sub": sub,
               "command": {"type": "showLarger", "show": "yes"}}),
    )
    .await;
    assert_eq!(refused["ok"], false, "{refused}");
}
