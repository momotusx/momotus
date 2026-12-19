//! The loading deck in a real playback (plans/loading-deck-build.md 5): when
//! it shows, how it rotates, when it ends, when the relay is asked, and what
//! the device hands the cards. The cards here are made by hand
//! (`set_deck_cards`), so the rules tested are the core's own; the cards'
//! texts and order are mq-deck's tests.

use mq_deck::card::Local;
use mq_deck::{DeckCard, DeckForm, DeckView, TitleFacts};
use mq_library::{AddonRow, AllowedRow, LibraryItemRow, OWNER};
use mq_protocol::decode_streams;
use mq_runtime::{Core, PlayTarget, PlaybackPhase, PlaybackSnapshot, PlaybackView};
use mq_streams::{ParsedStream, normalize};
use serde_json::json;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

/// Titles the relay asked about, in order.
static ASKED: Mutex<Vec<String>> = Mutex::new(Vec::new());

fn asked(id: &str) -> usize {
    ASKED.lock().unwrap().iter().filter(|a| *a == id).count()
}

/// Blade Runner's row: Ridley Scott's films, The Duellists, Alien and this.
fn blade_runner() -> serde_json::Value {
    json!({
        "version": mq_deck::FACTS_VERSION, "complete": true, "ratio": "2.39:1",
        "crew": [{"role": "director", "names": ["Ridley Scott"],
                  "filmography": ["tt0075968", "tt0078748", "tt0083658"]}],
        "aFieldFromANewerRelay": {"ignored": true}
    })
}

/// The relay's answer to the `nth` ask for `id`: tt9000001 is busy once.
fn relay_answer(id: &str, nth: usize) -> (u16, String) {
    let facts = |ratio: &str| {
        json!({"version": mq_deck::FACTS_VERSION, "complete": true, "ratio": ratio}).to_string()
    };
    match id {
        "tt0083658" => (200, blade_runner().to_string()),
        "tt9000001" if nth == 0 => (503, String::new()),
        "tt9000001" => (200, facts("1.85:1")),
        "tt0903747" | "tt0903747:1:1" => (200, facts("1.78:1")),
        _ => (404, String::new()),
    }
}

/// The relay every test here shares (`reportContext` names one per
/// process), on a thread of its own so it outlives each test's runtime.
fn relay() -> String {
    static BASE: OnceLock<String> = OnceLock::new();
    BASE.get_or_init(|| {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        std::thread::spawn(move || {
            let rt = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap();
            rt.block_on(async move {
                let listener = TcpListener::from_std(listener).unwrap();
                while let Ok((mut socket, _)) = listener.accept().await {
                    tokio::spawn(async move {
                        let mut buf = vec![0u8; 4096];
                        let n = socket.read(&mut buf).await.unwrap_or(0);
                        let head = String::from_utf8_lossy(&buf[..n]).into_owned();
                        let path = head.split_whitespace().nth(1).unwrap_or_default();
                        let (status, body) = match path.strip_prefix("/v1/deck/") {
                            Some(id) => {
                                let id = id.replace("%3A", ":");
                                let nth = {
                                    let mut asked = ASKED.lock().unwrap();
                                    asked.push(id.clone());
                                    asked.iter().filter(|a| **a == id).count() - 1
                                };
                                relay_answer(&id, nth)
                            }
                            None => (404, String::new()),
                        };
                        let retry = if status == 503 { "Retry-After: 1\r\n" } else { "" };
                        let reply = format!(
                            "HTTP/1.1 {status} X\r\n{retry}Content-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                            body.len()
                        );
                        let _ = socket.write_all(reply.as_bytes()).await;
                    });
                }
            });
        });
        base
    })
    .clone()
}

fn name_relay(core: &Core) {
    let device = mq_reports::Device {
        app: mq_reports::App::Android,
        channel: mq_reports::Channel::Release,
        version: "0.16.2".into(),
        build: String::new(),
        core: String::new(),
        os: "Android 15".into(),
        model: "Pixel".into(),
        abi: String::new(),
        form: mq_reports::Form::Phone,
        core_build: mq_reports::CoreBuild::Own,
    };
    core.report_context(device, relay());
}

/// A meta addon and a stream origin in one: metas with genres and an IMDb
/// rating, Breaking Bad's pilot; `/hang*` never answers, `/ok.mkv` is a
/// one-byte file.
async fn host() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move {
        while let Ok((mut socket, _)) = listener.accept().await {
            tokio::spawn(async move {
                let mut buf = vec![0u8; 4096];
                let n = socket.read(&mut buf).await.unwrap_or(0);
                let head = String::from_utf8_lossy(&buf[..n]).into_owned();
                let path = head
                    .split_whitespace()
                    .nth(1)
                    .unwrap_or_default()
                    .to_owned();
                if path.starts_with("/hang") {
                    tokio::time::sleep(Duration::from_secs(120)).await;
                    return;
                }
                let reply: Vec<u8> = if path.starts_with("/ok.mkv") {
                    b"HTTP/1.1 206 Partial Content\r\nContent-Range: bytes 0-0/10\r\nContent-Length: 1\r\nConnection: close\r\n\r\nM".to_vec()
                } else {
                    let body = meta(&path);
                    let status = if body.is_empty() { 404 } else { 200 };
                    format!(
                        "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    )
                    .into_bytes()
                };
                let _ = socket.write_all(&reply).await;
            });
        }
    });
    base
}

fn meta(path: &str) -> String {
    let links = json!([
        {"name": "Science Fiction", "category": "Genres", "url": "stremio:///discover"},
        {"name": "8.1", "category": "imdb", "url": "https://imdb.com/title/tt0083658"}
    ]);
    if let Some(id) = path
        .strip_prefix("/meta/movie/")
        .and_then(|p| p.strip_suffix(".json"))
    {
        return json!({"meta": {"id": id, "type": "movie", "name": format!("Film {id}"),
                               "releaseInfo": "1982", "links": links}})
        .to_string();
    }
    if let Some(id) = path
        .strip_prefix("/meta/series/")
        .and_then(|p| p.strip_suffix(".json"))
    {
        let videos = json!([
            {"id": format!("{id}:1:1"), "title": "Pilot", "season": 1, "episode": 1, "released": "2008-01-20T00:00:00Z"},
            {"id": format!("{id}:1:2"), "title": "Cat's in the Bag...", "season": 1, "episode": 2, "released": "2008-01-27T00:00:00Z"}
        ]);
        return json!({"meta": {"id": id, "type": "series", "name": "Breaking Bad",
                               "releaseInfo": "2008-2013", "links": links, "videos": videos}})
        .to_string();
    }
    String::new()
}

const LOCAL_ADDON: &str = "http://127.0.0.1:9/manifest.json";

fn rows(host: &str) -> Vec<AddonRow> {
    let row = |url: String, id: &str, resource: &str, position| AddonRow {
        transport_url: url,
        manifest_json: json!({
            "id": id, "version": "1.0.0", "name": id, "types": ["movie", "series"],
            "resources": [resource], "idPrefixes": ["tt"], "catalogs": []
        })
        .to_string(),
        position,
        enabled: true,
        allow_private: true,
    };
    vec![
        row(LOCAL_ADDON.into(), "local", "stream", 0),
        row(format!("{host}/manifest.json"), "meta", "meta", 1),
    ]
}

/// A core of profile `p` whose relay is the shared one.
async fn core() -> (Core, String) {
    let host = host().await;
    let core = Core::temporary("p").unwrap();
    core.library()
        .set_addons("p", &rows(&host), &core.hlc())
        .unwrap();
    name_relay(&core);
    (core, host)
}

/// `hang` sources that never answer (a start of over a minute), then a
/// live one when `ok`.
fn sources(host: &str, hang: usize, ok: bool) -> Vec<ParsedStream> {
    let mut streams: Vec<_> = (0..hang)
        .map(|i| {
            json!({"name": format!("Source {i}"), "url": format!("{host}/hang{i}.mkv"),
                        "behaviorHints": {"filename": "Film.1982.1080p.BluRay.x264.mkv"}})
        })
        .collect();
    if ok {
        streams.push(json!({"name": "Live", "url": format!("{host}/ok.mkv"),
                            "behaviorHints": {"filename": "Film.1982.1080p.BluRay.x264.mkv"}}));
    }
    parsed(streams)
}

fn parsed(streams: Vec<serde_json::Value>) -> Vec<ParsedStream> {
    let body = json!({ "streams": streams }).to_string();
    let addon_url = url::Url::parse(LOCAL_ADDON).unwrap();
    decode_streams(body.as_bytes())
        .unwrap()
        .streams
        .iter()
        .enumerate()
        .map(|(i, w)| ParsedStream {
            addon_url: Some(addon_url.clone()),
            ..normalize(w, "local", "Local", 0, i as u32)
        })
        .collect()
}

fn film(id: &str) -> PlayTarget {
    PlayTarget {
        kind: "movie".into(),
        item_id: id.into(),
        video_id: id.into(),
        name: Some(format!("Film {id}")),
        ..PlayTarget::default()
    }
}

fn pilot() -> PlayTarget {
    PlayTarget {
        kind: "series".into(),
        item_id: "tt0903747".into(),
        video_id: "tt0903747:1:1".into(),
        name: Some("Breaking Bad".into()),
        season: Some(1),
        episode: Some(1),
        ..PlayTarget::default()
    }
}

fn card(kind: &str) -> DeckCard {
    DeckCard {
        kind: kind.into(),
        eyebrow: kind.into(),
        dwell_ms: 5000,
        ..DeckCard::default()
    }
}

/// What the last composition was handed: the two rows and the device's part.
type Seen = Arc<Mutex<Option<(Option<TitleFacts>, Option<TitleFacts>, Local)>>>;

/// Cards by hand, one per thing known: the episode first, the stream's
/// quality, the meta genres, the relay's ratio, the director's films.
fn hand_cards(core: &Core) -> Seen {
    let seen: Seen = Arc::default();
    let keep = seen.clone();
    core.set_deck_cards(Some(Arc::new(move |facts, series, local| {
        *keep.lock().unwrap() = Some((facts.cloned(), series.cloned(), local.clone()));
        let mut cards = Vec::new();
        if local.episode.is_some() {
            cards.push(card("episode"));
        }
        if local.quality.is_some() {
            cards.push(card("tech"));
        }
        if !local.genres.is_empty() {
            cards.push(card("genre"));
        }
        if facts.and_then(|f| f.ratio.as_ref()).is_some() {
            cards.push(card("ratio"));
        }
        if !local.watched_by_director.is_empty() {
            cards.push(card("history"));
        }
        cards
    })));
    seen
}

/// The first snapshot that `holds`, within `secs`.
async fn until(
    view: &PlaybackView,
    secs: u64,
    what: &str,
    holds: impl Fn(&PlaybackSnapshot) -> bool,
) -> PlaybackSnapshot {
    let deadline = Instant::now() + Duration::from_secs(secs);
    loop {
        let s = view.snapshot();
        if holds(&s) {
            return s;
        }
        assert!(Instant::now() < deadline, "{what}: {s:?}");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

/// No deck for `secs`, watched all along.
async fn never_a_deck(view: &PlaybackView, secs: u64) {
    let end = Instant::now() + Duration::from_secs(secs);
    while Instant::now() < end {
        let s = view.snapshot();
        assert_eq!(s.deck, None, "{s:?}");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

fn kind(view: &DeckView) -> &str {
    &view.card.kind
}

#[tokio::test]
async fn no_deck_before_8_s_then_a_card_at_8_s() {
    let (core, host) = core().await;
    hand_cards(&core);
    let opened = Instant::now();
    let view = PlaybackView::open(&core, sources(&host, 12, false), film("tt9000002"));
    never_a_deck(&view, 7).await;
    let s = until(&view, 4, "the deck", |s| s.deck.is_some()).await;
    let at = opened.elapsed();
    assert!(at >= Duration::from_millis(7900), "{at:?}");
    assert_eq!(s.phase, PlaybackPhase::Resolving);
    let deck = s.deck.unwrap();
    assert_eq!(
        (deck.index, deck.count, deck.hold),
        (0, 2, false),
        "{deck:?}"
    );
}

#[tokio::test]
async fn cards_rotate_each_for_its_dwell_and_the_last_is_held() {
    let (core, host) = core().await;
    hand_cards(&core);
    let view = PlaybackView::open(&core, sources(&host, 12, false), film("tt9000005"));
    let first = until(&view, 10, "the first card", |s| s.deck.is_some()).await;
    let shown = Instant::now();
    let first = first.deck.unwrap();
    assert_eq!((first.index, first.hold), (0, false), "{first:?}");
    let second = until(&view, 7, "the second card", |s| {
        s.deck.as_ref().is_some_and(|d| d.index == 1)
    })
    .await
    .deck
    .unwrap();
    let dwell = shown.elapsed();
    assert!(
        (Duration::from_millis(4800)..Duration::from_millis(5800)).contains(&dwell),
        "{dwell:?}"
    );
    assert_ne!(kind(&second), kind(&first));
    // Two cards: the film keeps its last one, held.
    assert!(second.hold, "{second:?}");
    tokio::time::sleep(Duration::from_secs(6)).await;
    assert_eq!(view.snapshot().deck, Some(second));
}

#[tokio::test]
async fn a_busy_relay_is_asked_again_and_its_facts_add_cards() {
    let (core, host) = core().await;
    let seen = hand_cards(&core);
    let view = PlaybackView::open(&core, sources(&host, 12, false), film("tt9000001"));
    until(&view, 20, "the ratio card", |s| {
        s.deck.as_ref().is_some_and(|d| d.card.kind == "ratio")
    })
    .await;
    assert_eq!(asked("tt9000001"), 2);
    let (facts, series, _) = seen.lock().unwrap().clone().unwrap();
    assert_eq!(facts.unwrap().ratio.as_deref(), Some("1.85:1"));
    assert_eq!(series, None);
}

#[tokio::test]
async fn the_deck_outlives_ready_and_the_first_frame_ends_it() {
    let (core, host) = core().await;
    hand_cards(&core);
    let view = PlaybackView::open(&core, sources(&host, 0, true), film("tt9000006"));
    until(&view, 5, "ready", |s| s.phase == PlaybackPhase::Ready).await;
    assert_eq!(view.snapshot().deck, None);
    let s = until(&view, 10, "the deck after ready", |s| s.deck.is_some()).await;
    assert_eq!(s.phase, PlaybackPhase::Ready);
    // A first report is no playing on; a second a second later is.
    view.report_progress(0, 5_400_000, false);
    assert!(view.snapshot().deck.is_some());
    tokio::time::sleep(Duration::from_millis(1200)).await;
    view.report_progress(1200, 5_400_000, false);
    assert_eq!(view.snapshot().deck, None);
    never_a_deck(&view, 6).await;
}

#[tokio::test]
async fn an_episode_asks_both_rows_and_its_card_comes_first() {
    let (core, host) = core().await;
    let seen = hand_cards(&core);
    let view = PlaybackView::open(&core, sources(&host, 12, false), pilot());
    let s = until(&view, 10, "the deck", |s| s.deck.is_some()).await;
    assert_eq!(kind(s.deck.as_ref().unwrap()), "episode");
    assert_eq!((asked("tt0903747:1:1"), asked("tt0903747")), (1, 1));
    let (facts, series, local) = seen.lock().unwrap().clone().unwrap();
    assert!(facts.is_some() && series.is_some());
    assert!(local.series && !local.auto_next);
    assert_eq!(local.episode, Some((1, 1, "Pilot".to_owned())));
    assert_eq!(local.name, "Breaking Bad");
    assert_eq!(local.form, DeckForm::Tv);
}

/// The app's form and its autoplay reach the cards: an autoplayed episode
/// shows its episode card, the phone gets the phone's trims.
#[tokio::test]
async fn the_form_and_an_autoplayed_episode_reach_the_cards() {
    let (core, host) = core().await;
    let seen = hand_cards(&core);
    let view = PlaybackView::open(&core, sources(&host, 12, false), pilot());
    view.deck_for(DeckForm::Phone, true);
    let s = until(&view, 10, "the deck", |s| s.deck.is_some()).await;
    assert_eq!(kind(s.deck.as_ref().unwrap()), "episode");
    let (_, _, local) = seen.lock().unwrap().clone().unwrap();
    assert!(local.auto_next);
    assert_eq!(local.form, DeckForm::Phone);
}

#[tokio::test]
async fn the_device_hands_over_what_it_knows() {
    let (core, host) = core().await;
    let seen = hand_cards(&core);
    let view = PlaybackView::open(&core, sources(&host, 12, false), film("tt9000007"));
    until(&view, 10, "the deck", |s| s.deck.is_some()).await;
    let (facts, _, local) = seen.lock().unwrap().clone().unwrap();
    assert_eq!(facts, None);
    assert_eq!(local.quality.as_deref(), Some("1080p"));
    assert_eq!(local.genres, ["Science Fiction"]);
    assert_eq!(local.imdb_rating.as_deref(), Some("8.1"));
    assert_eq!(local.year, Some(1982));
    assert!(!local.series && local.episode.is_none());
}

#[tokio::test]
async fn the_directors_watched_films_come_from_the_library() {
    let (core, host) = core().await;
    let seen = hand_cards(&core);
    for (id, name, watched) in [
        ("tt0075968", "The Duellists", true),
        ("tt0078748", "Alien", true),
        ("tt0083658", "Blade Runner", true),
        ("tt0000009", "Someone Else's", true),
    ] {
        let item = LibraryItemRow {
            item_id: id.into(),
            kind: "movie".into(),
            name: name.into(),
            poster: None,
            poster_shape: None,
            added_ms: 1,
        };
        core.library()
            .upsert_item("p", &item, false, &core.hlc())
            .unwrap();
        core.library()
            .set_watched("p", id, id, watched, &core.hlc())
            .unwrap();
    }
    let view = PlaybackView::open(&core, sources(&host, 12, false), film("tt0083658"));
    // The relay answers at once: the first card's deck has the history card.
    let s = until(&view, 10, "the deck", |s| s.deck.is_some()).await;
    assert_eq!(s.deck.unwrap().count, 4);
    let (_, _, local) = seen.lock().unwrap().clone().unwrap();
    // This film and another director's are not the director's others.
    assert_eq!(local.watched_by_director, ["The Duellists", "Alien"]);
}

#[tokio::test]
async fn a_relay_without_facts_leaves_the_devices_cards() {
    let (core, host) = core().await;
    let seen = hand_cards(&core);
    let view = PlaybackView::open(&core, sources(&host, 12, false), film("tt9000404"));
    let s = until(&view, 10, "the deck", |s| s.deck.is_some()).await;
    assert_eq!(s.deck.unwrap().count, 2);
    assert_eq!(asked("tt9000404"), 1);
    assert_eq!(seen.lock().unwrap().clone().unwrap().0, None);
}

#[tokio::test]
async fn no_deck_and_no_relay_in_a_zap() {
    let (core, host) = core().await;
    hand_cards(&core);
    let view =
        PlaybackView::open_zap_at(&core, sources(&host, 12, false), film("tt9000010"), 600_000);
    never_a_deck(&view, 10).await;
    assert_eq!(view.snapshot().phase, PlaybackPhase::Resolving);
    assert_eq!(asked("tt9000010"), 0);
}

#[tokio::test]
async fn no_deck_and_no_relay_with_the_setting_off() {
    let (core, host) = core().await;
    hand_cards(&core);
    core.set_prefs(&json!({ "deckWhileLoading": false }))
        .unwrap();
    let view = PlaybackView::open(&core, sources(&host, 12, false), film("tt9000011"));
    never_a_deck(&view, 10).await;
    assert_eq!(view.snapshot().phase, PlaybackPhase::Resolving);
    assert_eq!(asked("tt9000011"), 0);
}

#[tokio::test]
async fn no_deck_and_no_relay_for_a_kids_profile() {
    let host = host().await;
    let owner = Core::temporary(OWNER).unwrap();
    owner.set_pin(OWNER, Some("1357"), None).await.unwrap();
    owner
        .library()
        .set_addons(OWNER, &rows(&host), &owner.hlc())
        .unwrap();
    name_relay(&owner);
    let kid = owner.for_profile(&owner.create_kids_profile("Kid", "fox").unwrap());
    let allowed = AllowedRow {
        item_id: "tt9000012".into(),
        kind: "movie".into(),
        name: "Film tt9000012".into(),
        names: vec![],
        poster: None,
        allowed: true,
        added_ms: 1,
    };
    kid.library()
        .write_allowed(kid.profile(), &allowed, &kid.hlc())
        .unwrap();
    hand_cards(&kid);
    let view = PlaybackView::open(&kid, sources(&host, 12, false), film("tt9000012"));
    never_a_deck(&view, 10).await;
    assert_eq!(view.snapshot().phase, PlaybackPhase::Resolving);
    assert_eq!(asked("tt9000012"), 0);
}

#[tokio::test]
async fn no_deck_after_a_reopen() {
    let (core, host) = core().await;
    hand_cards(&core);
    let view = PlaybackView::open(&core, sources(&host, 0, true), film("tt9000013"));
    let first = until(&view, 5, "ready", |s| s.phase == PlaybackPhase::Ready).await;
    for at in (0..=35_000).step_by(5_000) {
        view.report_progress(at, 5_400_000, false);
    }
    view.fail_over(Some(first.attempt), Some("timeout"), None, "Source error");
    assert!(view.snapshot().reopened);
    never_a_deck(&view, 10).await;
}

#[tokio::test]
async fn no_deck_after_a_short_play_fails_over() {
    let (core, host) = core().await;
    hand_cards(&core);
    // Two live versions: the second takes over when the first fails early.
    let two = parsed(
        ["ok.mkv", "ok.mkv?2"]
            .map(|path| {
                json!({"name": path, "url": format!("{host}/{path}"),
                               "behaviorHints": {"filename": "Film.1982.1080p.BluRay.x264.mkv"}})
            })
            .into(),
    );
    let view = PlaybackView::open(&core, two, film("tt9000014"));
    let first = until(&view, 5, "ready", |s| s.phase == PlaybackPhase::Ready).await;
    // Played on for a second, well under the 30 s that count as progress.
    view.report_progress(0, 5_400_000, false);
    tokio::time::sleep(Duration::from_millis(1200)).await;
    view.report_progress(1200, 5_400_000, false);
    view.fail_over(Some(first.attempt), Some("decode"), None, "Source error");
    until(&view, 5, "the next version", |s| s.attempt != first.attempt).await;
    never_a_deck(&view, 10).await;
}

#[tokio::test]
async fn incognito_shows_the_devices_cards_and_asks_no_relay() {
    let (host_core, host) = core().await;
    let core = host_core.open_incognito().unwrap();
    let seen = hand_cards(&core);
    let view = PlaybackView::open(&core, sources(&host, 12, false), film("tt9000015"));
    until(&view, 10, "the deck", |s| s.deck.is_some()).await;
    assert_eq!(asked("tt9000015"), 0);
    assert_eq!(seen.lock().unwrap().clone().unwrap().0, None);
}
