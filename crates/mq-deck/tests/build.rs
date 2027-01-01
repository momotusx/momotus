//! The relay's build against a local fake of Wikidata, TVmaze and the meta
//! addon serving the recorded answers in tests/fixtures (see the README
//! there), with faults injected per request.

#![cfg(feature = "fetch")]

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::sync::{Arc, Mutex};

use mq_deck::build::{Sources, build, user_agent};
use mq_deck::{DeckId, TitleFacts};
use mq_http::{ClientConfig, HttpClient};
use url::Url;

/// What the fake answers for one request: its status, extra headers and
/// body.
type Answer = (u16, Vec<(String, String)>, String);
/// Called with the request key and how often it was asked before; Some
/// replaces the recorded answer.
type Fault = Box<dyn Fn(&str, usize) -> Option<Answer> + Send + Sync>;

/// The day the fixtures were recorded (their README).
const RECORDED: &str = "2026-12-19";

struct Fake {
    sources: Sources,
    /// Every request key, in order, and its User-Agent.
    seen: Arc<Mutex<Vec<(String, String)>>>,
}

fn fixtures(dir: &str) -> (HashMap<String, Option<String>>, TitleFacts) {
    let root = format!("{}/tests/fixtures/{dir}", env!("CARGO_MANIFEST_DIR"));
    let answers: HashMap<String, Option<serde_json::Value>> = serde_json::from_str(
        &std::fs::read_to_string(format!("{root}/answers.json")).expect("answers.json"),
    )
    .expect("answers json");
    let facts = serde_json::from_str(
        &std::fs::read_to_string(format!("{root}/facts.json")).expect("facts"),
    )
    .expect("facts json");
    let answers = answers
        .into_iter()
        .map(|(k, v)| (k, v.map(|v| v.to_string())))
        .collect();
    (answers, facts)
}

/// A plain HTTP host on loopback: the request's path past the first `/` is
/// the key the recorder wrote. An unknown key is a 404 (and fails the
/// golden tests through `seen`).
fn fake(answers: HashMap<String, Option<String>>, fault: Fault) -> Fake {
    let listener = TcpListener::bind("127.0.0.1:0").expect("a loopback port");
    let base = format!("http://{}", listener.local_addr().expect("bound"));
    let seen = Arc::new(Mutex::new(Vec::<(String, String)>::new()));
    let log = seen.clone();
    std::thread::spawn(move || {
        for socket in listener.incoming().flatten() {
            let mut reader = BufReader::new(socket.try_clone().expect("socket"));
            let mut line = String::new();
            if reader.read_line(&mut line).is_err() {
                continue;
            }
            let key = line
                .split(' ')
                .nth(1)
                .unwrap_or_default()
                .trim_start_matches('/')
                .to_owned();
            let mut agent = String::new();
            loop {
                let mut header = String::new();
                if reader.read_line(&mut header).unwrap_or(0) == 0 || header == "\r\n" {
                    break;
                }
                if let Some((name, value)) = header.split_once(':')
                    && name.eq_ignore_ascii_case("user-agent")
                {
                    agent = value.trim().to_owned();
                }
            }
            let asked = {
                let mut log = log.lock().unwrap();
                let asked = log.iter().filter(|(k, _)| *k == key).count();
                log.push((key.clone(), agent));
                asked
            };
            let (status, headers, body) =
                fault(&key, asked).unwrap_or_else(|| match answers.get(&key) {
                    Some(Some(body)) => (200, vec![], body.clone()),
                    _ => (404, vec![], "{}".into()),
                });
            let mut head = format!(
                "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n",
                body.len()
            );
            for (name, value) in headers {
                head.push_str(&format!("{name}: {value}\r\n"));
            }
            let mut socket = socket;
            let _ = socket.write_all(format!("{head}\r\n{body}").as_bytes());
        }
    });
    let at = |path: &str| Url::parse(&format!("{base}/{path}")).expect("fake url");
    Fake {
        sources: Sources {
            wikidata: at("wikidata"),
            tvmaze: at("tvmaze/"),
            cinemeta: at("cinemeta/"),
            private_ok: true,
            today: Some(RECORDED.into()),
            record: None,
        },
        seen,
    }
}

fn no_fault() -> Fault {
    Box::new(|_, _| None)
}

async fn run(dir: &str, fault: Fault) -> (TitleFacts, TitleFacts, Vec<(String, String)>) {
    run_on(RECORDED, dir, fault).await
}

async fn run_on(
    today: &str,
    dir: &str,
    fault: Fault,
) -> (TitleFacts, TitleFacts, Vec<(String, String)>) {
    let (answers, recorded) = fixtures(dir);
    let mut f = fake(answers.clone(), fault);
    f.sources.today = Some(today.into());
    let http = HttpClient::new(ClientConfig::default()).expect("client");
    let id = DeckId::parse(&dir.replacen('-', ":", 2)).expect("id");
    let facts = build(&http, &f.sources, &id).await;
    let seen = f.seen.lock().unwrap().clone();
    (facts, recorded, seen)
}

/// The build asked only for what was recorded, as the relay names itself.
fn asked_only_recorded(dir: &str, seen: &[(String, String)]) {
    let (answers, _) = fixtures(dir);
    for (key, agent) in seen {
        assert!(answers.contains_key(key), "not recorded: {key}");
        assert_eq!(agent, &user_agent());
    }
}

#[tokio::test]
async fn blade_runner_gives_the_mock_values() {
    let (facts, recorded, seen) = run("tt0083658", no_fault()).await;
    asked_only_recorded("tt0083658", &seen);
    assert_eq!(facts, recorded);
    assert!(facts.complete);
    assert_eq!(
        (facts.name.as_str(), facts.year),
        ("Blade Runner", Some(1982))
    );
    let career = facts.career.as_ref().unwrap();
    let lead = career.lead.as_ref().unwrap();
    assert_eq!((lead.name.as_str(), lead.age), ("Harrison Ford", 39));
    let prev = lead.prev.as_ref().unwrap();
    assert_eq!(
        (prev.title.as_str(), prev.year),
        ("Raiders of the Lost Ark", 1981)
    );
    let before: Vec<(&str, i32)> = career
        .director
        .as_ref()
        .unwrap()
        .before
        .iter()
        .map(|w| (w.title.as_str(), w.year))
        .collect();
    assert_eq!(before, [("The Duellists", 1977), ("Alien", 1979)]);
    let rt = facts
        .reception
        .scores
        .iter()
        .find(|s| s.source == "Rotten Tomatoes")
        .unwrap();
    assert_eq!((rt.value.as_str(), rt.count), ("89%", Some(132)));
    assert_eq!(facts.reception.budget_usd, Some(28_000_000));
    assert_eq!(facts.ratio.as_deref(), Some("2.35:1"));
    let page = facts.page.as_ref().unwrap();
    assert_eq!(page.author.as_deref(), Some("Philip K. Dick"));
    let director = &facts.crew[0];
    assert_eq!(director.names, ["Ridley Scott"]);
    // Oldest first: the core keeps this order for the history card.
    assert_eq!(
        director.filmography[..3],
        ["tt0075968", "tt0078748", "tt0083658"],
        "The Duellists, Alien, Blade Runner"
    );
    assert_eq!(facts.music.as_ref().unwrap().name, "Vangelis");
}

/// Rendezvous with Rama among the crew's films, known in the recording only
/// as "2027".
fn rama(facts: &TitleFacts) -> bool {
    let mut films = facts.crew.iter().flat_map(|c| &c.filmography);
    films.any(|id| id == "tt0134933")
}

/// Known as "2027" and as March 5, it is released on March 5.
#[tokio::test]
async fn an_exact_date_wins_over_its_year() {
    let year =
        r#"{"mainsnak":{"datavalue":{"value":{"precision":9.0,"time":"+2027-00-00T00:00:00Z"}}}}"#;
    let day = year
        .replace("9.0", "11.0")
        .replace("2027-00-00", "2027-03-05");
    for (today, out) in [("2027-03-04", false), ("2027-03-05", true)] {
        let (answers, _) = fixtures("tt1856101");
        let both = format!("{year},{day}");
        let fault: Fault = Box::new(move |key, _| {
            let body = answers.get(key)?.as_ref()?;
            body.contains(year)
                .then(|| (200, vec![], body.replace(year, &both)))
        });
        let (facts, ..) = run_on(today, "tt1856101", fault).await;
        assert_eq!(rama(&facts), out, "on {today}");
    }
}

/// January 1 does not release a film known only by its year.
#[tokio::test]
async fn a_film_with_only_a_year_waits_for_its_end() {
    for (today, out) in [
        ("2027-01-01", false),
        ("2027-12-30", false),
        ("2027-12-31", true),
    ] {
        let (facts, ..) = run_on(today, "tt1856101", no_fault()).await;
        assert_eq!(rama(&facts), out, "on {today}");
    }
}

#[tokio::test]
async fn blade_runner_2049_follows_the_first() {
    let (facts, recorded, seen) = run("tt1856101", no_fault()).await;
    asked_only_recorded("tt1856101", &seen);
    assert_eq!(facts, recorded);
    let before: Vec<&str> = facts
        .career
        .as_ref()
        .unwrap()
        .director
        .as_ref()
        .unwrap()
        .before
        .iter()
        .map(|w| w.title.as_str())
        .collect();
    assert_eq!(before, ["Sicario", "Arrival"]);
    let follows = facts.follows.as_ref().unwrap();
    assert_eq!(
        (follows.title.as_str(), follows.year),
        ("Blade Runner", 1982)
    );
    assert_eq!(facts.reception.budget_usd, Some(150_000_000));
}

#[tokio::test]
async fn breaking_bad_and_its_pilot() {
    let (series, recorded, seen) = run("tt0903747", no_fault()).await;
    asked_only_recorded("tt0903747", &seen);
    assert_eq!(series, recorded);
    let s = series.series.as_ref().unwrap();
    assert_eq!(s.season_episodes, [7, 13, 13, 13, 16]);
    assert_eq!(s.network.as_deref(), Some("AMC"));
    assert_eq!(s.first_aired.as_deref(), Some("2008-01-20"));
    assert_eq!(s.last_aired.as_deref(), Some("2013-09-29"));
    assert_eq!(s.creators, ["Vince Gilligan"]);
    assert!(series.crew.is_empty() && series.episode.is_none());

    let (episode, recorded, seen) = run("tt0903747-1-1", no_fault()).await;
    asked_only_recorded("tt0903747-1-1", &seen);
    assert_eq!(episode, recorded);
    let e = episode.episode.as_ref().unwrap();
    assert_eq!((e.season, e.number, e.title.as_str()), (1, 1, "Pilot"));
    assert_eq!(e.aired.as_deref(), Some("2008-01-20"));
    assert_eq!(e.network.as_deref(), Some("AMC"));
    assert_eq!(e.directors, ["Vince Gilligan"]);
    assert_eq!(e.cinematographers, ["John Toll"]);
    let score = &episode.reception.scores[0];
    assert_eq!(
        (score.source.as_str(), score.of.as_deref()),
        ("TVmaze", Some("episode"))
    );
    assert!(episode.series.is_none() && episode.crew.is_empty());
}

#[tokio::test]
async fn invertigo_has_no_composer_and_no_scores() {
    let (facts, recorded, seen) = run("tt2281299", no_fault()).await;
    asked_only_recorded("tt2281299", &seen);
    assert_eq!(facts, recorded);
    assert!(facts.complete);
    assert!(facts.music.is_none());
    assert!(facts.reception.scores.is_empty());
    assert_eq!(facts.crew[0].names, ["D.J. Caruso"]);
}

/// The second page of the lead's films answers 429 every time: the build
/// gives up on that list (four tries, Retry-After honoured), leaves the
/// lead's previous film out rather than pick it from half the list, and
/// keeps everything else.
#[tokio::test]
async fn a_run_of_429s_mid_build_leaves_no_partial_list() {
    let page_two = "P161%3DQ81328";
    let fault: Fault = Box::new(move |key, _| {
        (key.contains(page_two) && key.contains("sroffset=50"))
            .then(|| (429, vec![("Retry-After".into(), "0".into())], "{}".into()))
    });
    let (facts, recorded, seen) = run("tt0083658", fault).await;
    assert!(!facts.complete);
    let tries = seen
        .iter()
        .filter(|(k, _)| k.contains(page_two) && k.contains("sroffset=50"))
        .count();
    assert_eq!(tries, 4);
    let lead = facts.career.as_ref().unwrap().lead.as_ref().unwrap();
    assert_eq!((lead.name.as_str(), lead.age), ("Harrison Ford", 39));
    assert_eq!(lead.prev, None);
    assert_eq!(facts.crew, recorded.crew);
    assert_eq!(facts.page, recorded.page);
    assert_eq!(facts.reception, recorded.reception);
}

/// Ridley Scott's 33 films come in two entity batches; the second fails.
/// The first batch alone would give a wrong "also directed" list and a
/// wrong career line, so the director gets neither.
#[tokio::test]
async fn a_failed_batch_leaves_the_whole_filmography_out() {
    let (answers, recorded) = fixtures("tt0083658");
    let search = answers
        .iter()
        .find(|(k, _)| k.contains("haswbstatement%3AP57%3DQ56005"))
        .and_then(|(_, v)| v.clone())
        .expect("the director's search");
    let hits: serde_json::Value = serde_json::from_str(&search).unwrap();
    let second = hits["query"]["search"][20]["title"]
        .as_str()
        .expect("a 21st film")
        .to_owned();
    let fault: Fault = Box::new(move |key, _| {
        key.contains(&format!("ids={second}%7C"))
            .then(|| (429, vec![("Retry-After".into(), "0".into())], "{}".into()))
    });
    let (facts, _, _) = run("tt0083658", fault).await;
    assert!(!facts.complete);
    let director = &facts.crew[0];
    assert_eq!(director.names, ["Ridley Scott"]);
    assert!(director.other.is_empty() && director.filmography.is_empty());
    let career = facts.career.as_ref().unwrap();
    assert_eq!(career.director, None);
    assert_eq!(career.lead, recorded.career.as_ref().unwrap().lead);
    assert_eq!(facts.crew[1..], recorded.crew[1..]);
}

/// "From the page" is only for a written work: the same source typed as a
/// film (a remake's original) gives no page.
#[tokio::test]
async fn a_source_that_is_a_film_is_not_the_page() {
    let fault: Fault = Box::new(|key, _| {
        key.contains("ids=Q605249&props=labels%7Cclaims&").then(|| {
            (
                200,
                vec![],
                r#"{"entities":{"Q605249":{"labels":{"en":{"value":"Some Film"}},
                    "claims":{"P31":[{"mainsnak":{"datavalue":{"value":{"id":"Q11424"}}}}]}}}}"#
                    .into(),
            )
        })
    });
    let (facts, recorded, _) = run("tt0083658", fault).await;
    assert!(recorded.page.is_some());
    assert_eq!(facts.page, None);
    assert!(facts.complete);
}

/// Wikidata's maxlag answer (200 with an error header) is waited out and
/// asked again.
#[tokio::test]
async fn maxlag_is_retried() {
    let fault: Fault = Box::new(|key, asked| {
        (key.contains("wbgetentities") && asked == 0).then(|| {
            (
                200,
                vec![
                    ("MediaWiki-API-Error".into(), "maxlag".into()),
                    ("Retry-After".into(), "0".into()),
                ],
                r#"{"error":{"code":"maxlag"}}"#.into(),
            )
        })
    });
    let (facts, recorded, _) = run("tt2281299", fault).await;
    assert_eq!(facts, recorded);
    assert!(facts.complete);
}

/// An answer over its cap (one entity's worth for the title's own entity)
/// marks the facts incomplete; the build still returns what it has.
#[tokio::test]
async fn an_answer_over_the_cap_is_incomplete_not_an_error() {
    let fault: Fault = Box::new(|key, _| {
        (key.contains("action=wbgetentities&ids=Q184843&")).then(|| {
            let pad = "x".repeat(mq_deck::build::ENTITY_BYTES + 1);
            (200, vec![], format!(r#"{{"entities":{{}},"pad":"{pad}"}}"#))
        })
    });
    let (facts, _, _) = run("tt0083658", fault).await;
    assert!(!facts.complete);
    assert_eq!(facts.name, "Blade Runner");
    assert!(facts.crew.is_empty() && facts.reception.scores.is_empty());
}

/// TVmaze not answering at all: whether this is a series is unknown, so
/// nothing is guessed.
#[tokio::test]
async fn no_answer_on_the_kind_gives_empty_incomplete_facts() {
    let fault: Fault = Box::new(|key, _| {
        key.starts_with("tvmaze/")
            .then(|| (503, vec![("Retry-After".into(), "0".into())], "{}".into()))
    });
    let (facts, _, seen) = run("tt2281299", fault).await;
    assert!(!facts.complete);
    assert!(facts.name.is_empty() && facts.crew.is_empty());
    assert_eq!(seen.len(), 4);
}

/// The relay runs a build on its own task.
#[test]
fn a_build_can_move_between_threads() {
    fn send<T: Send>(_: T) {}
    let http = HttpClient::new(ClientConfig::default()).expect("client");
    let sources = Sources::default();
    let id = DeckId::parse("tt0083658").unwrap();
    send(build(&http, &sources, &id));
}
