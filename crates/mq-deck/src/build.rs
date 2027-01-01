//! A title's facts from Wikidata's Action API, TVmaze and the meta addon
//! (plans/loading-deck-build.md 3): the relay's side, the port of
//! design/loading-ideas/fetch.py.
//!
//! Requests go one at a time. Answers are read into structs that keep only
//! the claims and fields used here; a claim's other properties are skipped
//! while parsing, so a large entity never sits in memory as a JSON tree.
//! A lookup that fails (a run of 429s, an answer over its cap) leaves its
//! part out and marks the facts incomplete; a build never fails.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::marker::PhantomData;
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use mq_http::{HttpClient, HttpError, RequestOptions};
use serde::de::{DeserializeOwned, IgnoredAny, MapAccess, SeqAccess, Visitor};
use serde::{Deserialize, Deserializer, Serialize};
use url::Url;

use crate::facts::{
    Award, Career, Composer, CrewMember, DeckId, DirectorBefore, EpisodeFacts, FACTS_VERSION,
    Follows, Lead, Places, Reception, Release, Role, Score, SeriesFacts, Source, Spot, TitleFacts,
    TopAward, Work,
};

/// Every answer a build reads, as (request URL, the parts it read
/// re-serialized, or None for a 404): the fixture recorder's tap.
pub type Recording = Arc<Mutex<Vec<(Url, Option<String>)>>>;

/// Where the build asks. Tests point these at a local fake and set
/// `private_ok`.
#[derive(Debug, Clone)]
pub struct Sources {
    pub wikidata: Url,
    pub tvmaze: Url,
    pub cinemeta: Url,
    pub private_ok: bool,
    /// Tests only: the day of the recording (`YYYY-MM-DD`), not the clock's.
    pub today: Option<String>,
    /// examples/record.rs only: every answer read, trimmed.
    pub record: Option<Recording>,
}

impl Default for Sources {
    fn default() -> Self {
        Self {
            wikidata: Url::parse("https://www.wikidata.org/w/api.php").expect("static url"),
            tvmaze: Url::parse("https://api.tvmaze.com/").expect("static url"),
            cinemeta: Url::parse("https://v3-cinemeta.strem.io/").expect("static url"),
            private_ok: false,
            today: None,
            record: None,
        }
    }
}

/// The User-Agent Wikimedia's policy asks for: a name and a way to reach us.
pub fn user_agent() -> String {
    format!(
        "momotus-relay/{} (https://github.com/momotusx/momotus)",
        env!("CARGO_PKG_VERSION")
    )
}

/// The highest season number counted (seasons named by year reach about 2100).
const MAX_SEASON: u32 = 2200;

/// What one requested entity may weigh. Blade Runner's own entity (claims,
/// en and mul labels, sitelinks) measured 235 KB on 2026-12-19, the largest
/// of Ridley Scott's films 268 KB; this is about twice that, and a batch may
/// weigh its count times this.
pub const ENTITY_BYTES: usize = 512 * 1024;
/// A search page of 50 bare hits is about 3 KB.
const SEARCH_BYTES: usize = 256 * 1024;
/// TVmaze's episode list of The Simpsons (about 780 episodes) measured
/// 730 KB, the meta addon's answer for a long series about the same.
const LIST_BYTES: usize = 4 * 1024 * 1024;
/// Entities with claims per wbgetentities call: twenty films are about 3 MB.
const BATCH: usize = 20;
/// Entities per call when only their labels are asked.
const LABEL_BATCH: usize = 50;
const TRIES: u32 = 4;
const MAX_WAIT: Duration = Duration::from_secs(30);

/// Claims read from any entity; every other property is skipped unparsed.
const CLAIMS: [&str; 27] = [
    "P31", "P50", "P57", "P58", "P86", "P136", "P144", "P155", "P161", "P166", "P170", "P179",
    "P344", "P345", "P444", "P495", "P569", "P577", "P625", "P915", "P1040", "P1411", "P2047",
    "P2061", "P2130", "P2554", "P4908",
];
/// Qualifiers read: release place, score source, date, review count, award
/// recipients, the work an award was for, the episode's number.
const QUALIFIERS: [&str; 8] = [
    "P291", "P447", "P585", "P7887", "P1346", "P2453", "P1686", "P1545",
];

/// Claims read from a film's own entity.
const TITLE_CLAIMS: [&str; 19] = [
    "P57", "P58", "P86", "P136", "P144", "P155", "P161", "P166", "P179", "P344", "P444", "P495",
    "P577", "P915", "P1040", "P1411", "P2061", "P2130", "P2554",
];
/// Claims read from each film in a filmography.
const FILM_CLAIMS: [&str; 5] = ["P31", "P577", "P2047", "P179", "P345"];
/// Film, feature film, animated film (no shorts).
const FILM_TYPES: [&str; 3] = ["Q11424", "Q24869", "Q202866"];
/// What counts as "the page": novel, literary work, book, short story and
/// the like (fetch.py's WRITTEN).
const WRITTEN: [&str; 12] = [
    "Q7725634",
    "Q8261",
    "Q571",
    "Q47461344",
    "Q49084",
    "Q25379",
    "Q149537",
    "Q725377",
    "Q1004",
    "Q8274",
    "Q1667921",
    "Q21198342",
];
const CREW: [(Role, &str); 5] = [
    (Role::Director, "P57"),
    (Role::Screenplay, "P58"),
    (Role::Cinematography, "P344"),
    (Role::Editor, "P1040"),
    (Role::ProductionDesign, "P2554"),
];

// ---------------------------------------------------------------------------
// Typed answers. Each also serializes back to the same shape, which is how
// the recorder writes trimmed fixtures.

#[derive(Debug, Default, Deserialize, Serialize)]
struct Entities {
    #[serde(default)]
    entities: BTreeMap<String, Entity>,
}

#[derive(Debug, Default, Deserialize, Serialize)]
struct Entity {
    #[serde(default, skip_serializing_if = "Labels::is_empty")]
    labels: Labels,
    #[serde(
        default,
        deserialize_with = "claim_map",
        skip_serializing_if = "BTreeMap::is_empty"
    )]
    claims: BTreeMap<String, Vec<Claim>>,
    /// Only how many there are: a stand-in for how well known it is.
    #[serde(default, deserialize_with = "count", skip_serializing_if = "is_zero")]
    sitelinks: u32,
}

#[derive(Debug, Default, Deserialize, Serialize)]
#[serde(default)]
struct Labels {
    #[serde(skip_serializing_if = "Option::is_none")]
    en: Option<Text>,
    #[serde(skip_serializing_if = "Option::is_none")]
    mul: Option<Text>,
}

impl Labels {
    fn is_empty(&self) -> bool {
        self.en.is_none() && self.mul.is_none()
    }
}

#[derive(Debug, Deserialize, Serialize)]
struct Text {
    value: String,
}

#[derive(Debug, Deserialize, Serialize)]
struct Claim {
    mainsnak: Snak,
    #[serde(default, skip_serializing)]
    rank: Option<String>,
    #[serde(
        default,
        deserialize_with = "qualifier_map",
        skip_serializing_if = "BTreeMap::is_empty"
    )]
    qualifiers: BTreeMap<String, Vec<Snak>>,
}

#[derive(Debug, Default, Deserialize, Serialize)]
struct Snak {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    datavalue: Option<DataValue>,
}

#[derive(Debug, Deserialize, Serialize)]
struct DataValue {
    value: Val,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(untagged)]
enum Val {
    Text(String),
    Item(Box<Obj>),
}

/// The fields of Wikidata's value kinds that are read: an item, a time, a
/// quantity, a coordinate.
#[derive(Debug, Default, Deserialize, Serialize)]
#[serde(default)]
struct Obj {
    #[serde(skip_serializing_if = "Option::is_none")]
    id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    time: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    precision: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    amount: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    unit: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    latitude: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    longitude: Option<f64>,
}

#[derive(Debug, Default, Deserialize, Serialize)]
struct ClaimsAnswer {
    #[serde(default, deserialize_with = "claim_map")]
    claims: BTreeMap<String, Vec<Claim>>,
}

#[derive(Debug, Default, Deserialize, Serialize)]
struct SearchAnswer {
    #[serde(default)]
    query: SearchQuery,
}

#[derive(Debug, Default, Deserialize, Serialize)]
struct SearchQuery {
    #[serde(default)]
    search: Vec<Hit>,
}

#[derive(Debug, Deserialize, Serialize)]
struct Hit {
    title: String,
}

#[derive(Debug, Default, Deserialize, Serialize)]
struct MetaAnswer {
    #[serde(default)]
    meta: Option<Meta>,
}

#[derive(Debug, Default, Clone, Deserialize, Serialize)]
struct Meta {
    #[serde(default)]
    name: String,
    #[serde(
        default,
        rename = "releaseInfo",
        skip_serializing_if = "Option::is_none"
    )]
    release_info: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    cast: Vec<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
struct Show {
    id: u64,
    #[serde(default)]
    name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    premiered: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    network: Option<Named>,
    #[serde(
        default,
        rename = "webChannel",
        skip_serializing_if = "Option::is_none"
    )]
    web_channel: Option<Named>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
struct Named {
    name: String,
}

#[derive(Debug, Deserialize, Serialize)]
struct TvEpisode {
    season: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    number: Option<u32>,
    #[serde(default)]
    name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    airdate: Option<String>,
    #[serde(default)]
    rating: Rating,
}

#[derive(Debug, Default, Deserialize, Serialize)]
struct Rating {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    average: Option<f64>,
}

fn is_zero(n: &u32) -> bool {
    *n == 0
}

/// A map of property to snaks or claims that keeps only `keep`. The API may
/// write an empty map as `[]`.
struct Kept<T>(&'static [&'static str], PhantomData<T>);

impl<'de, T: Deserialize<'de>> Visitor<'de> for Kept<T> {
    type Value = BTreeMap<String, Vec<T>>;

    fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("a map of properties")
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
        let mut out = BTreeMap::new();
        while let Some(key) = map.next_key::<String>()? {
            if self.0.contains(&key.as_str()) {
                out.insert(key, map.next_value()?);
            } else {
                map.next_value::<IgnoredAny>()?;
            }
        }
        Ok(out)
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
        while seq.next_element::<IgnoredAny>()?.is_some() {}
        Ok(BTreeMap::new())
    }
}

fn claim_map<'de, D: Deserializer<'de>>(d: D) -> Result<BTreeMap<String, Vec<Claim>>, D::Error> {
    d.deserialize_any(Kept(&CLAIMS, PhantomData))
}

fn qualifier_map<'de, D: Deserializer<'de>>(d: D) -> Result<BTreeMap<String, Vec<Snak>>, D::Error> {
    d.deserialize_any(Kept(&QUALIFIERS, PhantomData))
}

/// Sitelinks as a count: the API's map of them, or the number a fixture
/// keeps.
fn count<'de, D: Deserializer<'de>>(d: D) -> Result<u32, D::Error> {
    struct Count;
    impl<'de> Visitor<'de> for Count {
        type Value = u32;
        fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
            f.write_str("sitelinks")
        }
        fn visit_u64<E>(self, n: u64) -> Result<u32, E> {
            Ok(n.min(u32::MAX as u64) as u32)
        }
        fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<u32, A::Error> {
            let mut n = 0;
            while map.next_entry::<IgnoredAny, IgnoredAny>()?.is_some() {
                n += 1;
            }
            Ok(n)
        }
        fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<u32, A::Error> {
            let mut n = 0;
            while seq.next_element::<IgnoredAny>()?.is_some() {
                n += 1;
            }
            Ok(n)
        }
    }
    d.deserialize_any(Count)
}

impl Entity {
    /// English, then the language-neutral label.
    fn label(&self) -> Option<String> {
        self.labels
            .en
            .as_ref()
            .or(self.labels.mul.as_ref())
            .map(|t| t.value.clone())
    }

    fn claims(&self, prop: &str) -> &[Claim] {
        self.claims.get(prop).map_or(&[], Vec::as_slice)
    }

    /// The items a property names, in claim order.
    fn items(&self, prop: &str) -> Vec<String> {
        self.claims(prop)
            .iter()
            .filter_map(|c| c.item().map(str::to_owned))
            .collect()
    }

    fn prune(&mut self, props: &[&str]) {
        prune(&mut self.claims, props);
    }
}

/// Only `props`, and no deprecated claims: done before the recorder writes
/// an answer, since a fixture keeps no rank.
fn prune(claims: &mut BTreeMap<String, Vec<Claim>>, props: &[&str]) {
    claims.retain(|p, _| props.contains(&p.as_str()));
    for list in claims.values_mut() {
        list.retain(|c| c.rank.as_deref() != Some("deprecated"));
    }
}

impl Claim {
    fn val(&self) -> Option<&Val> {
        self.mainsnak.datavalue.as_ref().map(|d| &d.value)
    }

    fn item(&self) -> Option<&str> {
        self.val().and_then(Val::item)
    }

    fn quals(&self, prop: &str) -> impl Iterator<Item = &Val> {
        self.qualifiers
            .get(prop)
            .into_iter()
            .flatten()
            .filter_map(|s| s.datavalue.as_ref().map(|d| &d.value))
    }

    fn qual_items(&self, prop: &str) -> Vec<String> {
        self.quals(prop)
            .filter_map(|v| v.item().map(str::to_owned))
            .collect()
    }

    fn qual_date(&self, prop: &str) -> Option<String> {
        self.quals(prop).find_map(Val::date)
    }
}

impl Val {
    fn obj(&self) -> Option<&Obj> {
        match self {
            Val::Item(o) => Some(o),
            Val::Text(_) => None,
        }
    }

    fn item(&self) -> Option<&str> {
        self.obj()?.id.as_deref()
    }

    fn text(&self) -> Option<&str> {
        match self {
            Val::Text(s) => Some(s),
            Val::Item(_) => None,
        }
    }

    fn amount(&self) -> Option<f64> {
        self.obj()?.amount.as_deref()?.parse().ok()
    }

    /// `YYYY`, `YYYY-MM` or `YYYY-MM-DD`, as precise as Wikidata says.
    fn date(&self) -> Option<String> {
        let o = self.obj()?;
        let t = o.time.as_deref()?.trim_start_matches('+');
        let (y, m, d) = (t.get(..4)?, t.get(5..7)?, t.get(8..10)?);
        Some(match o.precision.unwrap_or(11.0) as u8 {
            0..=9 => y.to_owned(),
            10 => format!("{y}-{m}"),
            _ => format!("{y}-{m}-{d}"),
        })
    }
}

fn year(date: Option<&str>) -> Option<i32> {
    date?.get(..4)?.parse().ok()
}

/// The last day a date from [`Val::date`] can mean: "2027" is 2027-12-31.
fn last_day(date: &str) -> String {
    format!("{date}{}", "-12-31".get(date.len() - 4..).unwrap_or(""))
}

/// Today as `YYYY-MM-DD` (UTC), for "released yet".
fn today() -> String {
    let days = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() / 86_400) as i64;
    civil(days)
}

/// Days since 1970-01-01 as a date (Howard Hinnant's civil_from_days).
fn civil(days: i64) -> String {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{y:04}-{m:02}-{d:02}")
}

/// Whole years between two full dates.
fn age(born: &str, on: &str) -> Option<u32> {
    let part = |s: &str, r: std::ops::Range<usize>| s.get(r)?.parse::<i32>().ok();
    let (by, bm, bd) = (part(born, 0..4)?, part(born, 5..7)?, part(born, 8..10)?);
    let (ry, rm, rd) = (part(on, 0..4)?, part(on, 5..7)?, part(on, 8..10)?);
    let years = ry - by - i32::from((rm, rd) < (bm, bd));
    u32::try_from(years).ok()
}

/// A lookup failed: its part is left out and the facts are incomplete.
#[derive(Debug)]
struct Gap;

type Got<T> = Result<T, Gap>;

/// A film in someone's filmography.
#[derive(Debug, Clone)]
struct Film {
    q: String,
    title: Option<String>,
    /// The earliest release date, as precise as known.
    first: String,
    year: i32,
    sitelinks: u32,
    series: Vec<String>,
    short: bool,
    imdb: Option<String>,
}

impl Film {
    fn work(&self) -> Work {
        Work {
            title: self.title.clone().unwrap_or_default(),
            year: self.year,
            sitelinks: self.sitelinks,
        }
    }
}

/// One build's state: whether every lookup worked, and what it already
/// fetched (a director's films serve both the crew and the career line).
struct Build<'a> {
    http: &'a HttpClient,
    sources: &'a Sources,
    complete: bool,
    today: String,
    labels: HashMap<String, String>,
    films: HashMap<(String, &'static str), Option<Vec<Film>>>,
}

/// `id`'s facts. Never fails: a lookup that failed leaves its fields empty
/// and `complete` false.
pub async fn build(http: &HttpClient, sources: &Sources, id: &DeckId) -> TitleFacts {
    let mut b = Build {
        http,
        sources,
        complete: true,
        today: sources.today.clone().unwrap_or_else(today),
        labels: HashMap::new(),
        films: HashMap::new(),
    };
    let mut facts = TitleFacts {
        version: FACTS_VERSION,
        ..Default::default()
    };
    match id.episode {
        Some((season, number)) => b.episode(&id.imdb, season, number, &mut facts).await,
        // TVmaze knows series, not films: its answer says which this is.
        None => match b.show(&id.imdb).await {
            Ok(Some(show)) => b.series(&id.imdb, show, &mut facts).await,
            Ok(None) => b.film(&id.imdb, &mut facts).await,
            Err(Gap) => b.complete = false,
        },
    }
    facts.complete = b.complete;
    facts
}

impl Build<'_> {
    /// The value, or None with the facts marked incomplete.
    fn ok<T>(&mut self, got: Got<T>) -> Option<T> {
        match got {
            Ok(v) => Some(v),
            Err(Gap) => {
                self.complete = false;
                None
            }
        }
    }

    /// One GET, retried on 429, 5xx, Wikidata's maxlag and network errors
    /// (Retry-After honoured, at most 30 s); a 404 is None. `trim` drops what
    /// the caller will not read before the recorder sees it.
    async fn get<T: DeserializeOwned + Serialize>(
        &mut self,
        url: Url,
        cap: usize,
        trim: impl FnOnce(&mut T),
    ) -> Got<Option<T>> {
        let opts = RequestOptions {
            allow_private: self.sources.private_ok,
            max_bytes: cap,
            timeout: Duration::from_secs(20),
            headers: vec![("User-Agent".into(), user_agent())],
            ..Default::default()
        };
        for attempt in 0..TRIES {
            let wait = match self.http.get(url.as_str(), &opts).await {
                Ok(resp) => match resp.header("mediawiki-api-error") {
                    Some("maxlag") => resp
                        .header("retry-after")
                        .and_then(|s| s.trim().parse().ok())
                        .map(Duration::from_secs),
                    Some(_) => return Err(Gap),
                    None => {
                        let mut value: T = resp.json().map_err(|_| Gap)?;
                        trim(&mut value);
                        self.record(&url, Some(&value));
                        return Ok(Some(value));
                    }
                },
                Err(HttpError::Status { status: 404, .. }) => {
                    self.record::<T>(&url, None);
                    return Ok(None);
                }
                Err(HttpError::Status {
                    status: 429 | 500..=599,
                    retry_after,
                    ..
                }) => retry_after,
                Err(HttpError::Timeout(_) | HttpError::Network(_)) => None,
                Err(_) => return Err(Gap),
            };
            if attempt + 1 < TRIES {
                let wait = wait.unwrap_or(Duration::from_secs(2 + 3 * u64::from(attempt)));
                tokio::time::sleep(wait.min(MAX_WAIT)).await;
            }
        }
        Err(Gap)
    }

    fn record<T: Serialize>(&self, url: &Url, value: Option<&T>) {
        if let Some(rec) = &self.sources.record {
            let body = value.and_then(|v| serde_json::to_string(v).ok());
            rec.lock()
                .unwrap_or_else(|e| e.into_inner())
                .push((url.clone(), body));
        }
    }

    fn wikidata(&self, params: &[(&str, &str)]) -> Url {
        let mut url = self.sources.wikidata.clone();
        url.query_pairs_mut().extend_pairs(params).extend_pairs([
            ("format", "json"),
            ("formatversion", "2"),
            ("maxlag", "5"),
        ]);
        url
    }

    /// Wikidata's search over statements (`haswbstatement`), on the Action
    /// API: up to `limit` item ids.
    async fn search(&mut self, expr: &str, limit: usize) -> Got<Vec<String>> {
        let page = limit.min(50);
        let mut out = Vec::new();
        while out.len() < limit {
            let (n, offset) = (page.to_string(), out.len().to_string());
            let url = self.wikidata(&[
                ("action", "query"),
                ("list", "search"),
                ("srsearch", expr),
                ("srlimit", &n),
                ("sroffset", &offset),
                ("srprop", ""),
                ("srinfo", ""),
            ]);
            let got: SearchAnswer = self.get(url, SEARCH_BYTES, |_| {}).await?.ok_or(Gap)?;
            let hits = got.query.search.len();
            out.extend(got.query.search.into_iter().map(|h| h.title));
            if hits < page {
                break;
            }
        }
        out.truncate(limit);
        Ok(out)
    }

    /// The entities with `props`' claims (none: labels only), and their
    /// sitelink counts when asked. `trim` thins each one further.
    async fn entities(
        &mut self,
        ids: &[String],
        props: &[&str],
        sitelinks: bool,
        trim: fn(&mut Entity),
    ) -> Got<HashMap<String, Entity>> {
        let mut unique: Vec<&str> = Vec::new();
        for id in ids {
            if !id.is_empty() && !unique.contains(&id.as_str()) {
                unique.push(id);
            }
        }
        let mut what = String::from("labels");
        if !props.is_empty() {
            what.push_str("|claims");
        }
        if sitelinks {
            what.push_str("|sitelinks");
        }
        let batch = if props.is_empty() { LABEL_BATCH } else { BATCH };
        let mut out = HashMap::new();
        for chunk in unique.chunks(batch) {
            let ids = chunk.join("|");
            let url = self.wikidata(&[
                ("action", "wbgetentities"),
                ("ids", &ids),
                ("props", &what),
                ("languages", "en|mul"),
            ]);
            let got: Entities = self
                .get(url, chunk.len() * ENTITY_BYTES, |r: &mut Entities| {
                    for e in r.entities.values_mut() {
                        e.prune(props);
                        trim(e);
                    }
                })
                .await?
                .ok_or(Gap)?;
            for (q, e) in got.entities {
                if let Some(l) = e.label() {
                    self.labels.insert(q.clone(), l);
                }
                out.insert(q, e);
            }
        }
        Ok(out)
    }

    async fn entity(&mut self, q: &str, props: &[&str]) -> Got<Entity> {
        let mut got = self.entities(&[q.to_owned()], props, false, |_| {}).await?;
        got.remove(q).ok_or(Gap)
    }

    /// Fills the label cache for `ids`.
    async fn labels(&mut self, ids: &[String]) -> Got<()> {
        let missing: Vec<String> = ids
            .iter()
            .filter(|q| !self.labels.contains_key(*q))
            .cloned()
            .collect();
        if !missing.is_empty() {
            self.entities(&missing, &[], false, |_| {}).await?;
        }
        Ok(())
    }

    fn label(&self, q: &str) -> Option<String> {
        self.labels.get(q).cloned()
    }

    /// The labelled items a property names: (id, label).
    fn names(&self, e: &Entity, prop: &str) -> Vec<(String, String)> {
        e.items(prop)
            .into_iter()
            .filter_map(|q| self.label(&q).map(|l| (q, l)))
            .collect()
    }

    fn name_list(&self, e: &Entity, prop: &str) -> Vec<String> {
        self.names(e, prop).into_iter().map(|(_, n)| n).collect()
    }

    /// One property's claims of one entity (`wbgetclaims`): a country's
    /// coordinates without its megabyte of other claims.
    async fn claims_of(&mut self, q: &str, prop: &str) -> Got<Vec<Claim>> {
        let url = self.wikidata(&[("action", "wbgetclaims"), ("entity", q), ("property", prop)]);
        let got: ClaimsAnswer = self
            .get(url, ENTITY_BYTES, |r: &mut ClaimsAnswer| {
                prune(&mut r.claims, &[prop])
            })
            .await?
            .unwrap_or_default();
        Ok(got.claims.into_values().flatten().collect())
    }

    async fn coords(&mut self, q: &str) -> Got<Option<(f64, f64)>> {
        Ok(self.claims_of(q, "P625").await?.iter().find_map(|c| {
            let o = c.val()?.obj()?;
            Some((o.latitude?, o.longitude?))
        }))
    }

    async fn qid(&mut self, imdb: &str) -> Got<Option<String>> {
        Ok(self
            .search(&format!("haswbstatement:P345={imdb}"), 5)
            .await?
            .into_iter()
            .next())
    }

    async fn meta(&mut self, kind: &str, imdb: &str) -> Got<Meta> {
        let url = self
            .sources
            .cinemeta
            .join(&format!("meta/{kind}/{imdb}.json"))
            .map_err(|_| Gap)?;
        let got: Option<MetaAnswer> = self.get(url, LIST_BYTES, |_| {}).await?;
        Ok(got.and_then(|m| m.meta).unwrap_or_default())
    }

    async fn show(&mut self, imdb: &str) -> Got<Option<Show>> {
        let mut url = self.sources.tvmaze.join("lookup/shows").map_err(|_| Gap)?;
        url.query_pairs_mut().append_pair("imdb", imdb);
        self.get(url, SEARCH_BYTES, |_| {}).await
    }

    async fn episodes(&mut self, show: u64) -> Got<Vec<TvEpisode>> {
        let url = self
            .sources
            .tvmaze
            .join(&format!("shows/{show}/episodes"))
            .map_err(|_| Gap)?;
        Ok(self.get(url, LIST_BYTES, |_| {}).await?.unwrap_or_default())
    }

    /// Every released film with this person in this role, in search order.
    async fn films_with(&mut self, person: &str, prop: &'static str) -> Got<Vec<Film>> {
        let key = (person.to_owned(), prop);
        if let Some(hit) = self.films.get(&key) {
            return hit.clone().ok_or(Gap);
        }
        let got = self.films_uncached(person, prop).await;
        self.films.insert(key, got.as_ref().ok().cloned());
        got
    }

    async fn films_uncached(&mut self, person: &str, prop: &str) -> Got<Vec<Film>> {
        let types = FILM_TYPES.map(|t| format!("P31={t}")).join("|");
        let ids = self
            .search(
                &format!("haswbstatement:{prop}={person} haswbstatement:{types}"),
                200,
            )
            .await?;
        // Only the earliest release matters here, and no qualifier.
        let ents = self
            .entities(&ids, &FILM_CLAIMS, true, |e| {
                for list in e.claims.values_mut() {
                    for c in list.iter_mut() {
                        c.qualifiers.clear();
                    }
                }
                if let Some(dates) = e.claims.get_mut("P577") {
                    let first = dates
                        .iter()
                        .enumerate()
                        .filter_map(|(i, c)| Some((last_day(&c.val()?.date()?), i)))
                        .min()
                        .map(|(_, i)| i);
                    let keep: Vec<Claim> =
                        first.map(|i| dates.swap_remove(i)).into_iter().collect();
                    *dates = keep;
                }
            })
            .await?;
        let mut out = Vec::new();
        for q in ids {
            let Some(e) = ents.get(&q) else { continue };
            if !e
                .items("P31")
                .iter()
                .any(|t| FILM_TYPES.contains(&t.as_str()))
            {
                continue;
            }
            let Some(first) = e
                .claims("P577")
                .iter()
                .filter_map(|c| c.val()?.date())
                .min()
            else {
                continue;
            };
            if last_day(&first) > self.today {
                continue; // not released yet
            }
            let minutes = e.claims("P2047").iter().find_map(|c| {
                let v = c.val()?;
                let amount = v.amount()?;
                let hours = v
                    .obj()?
                    .unit
                    .as_deref()
                    .is_some_and(|u| u.ends_with("Q25235"));
                Some(if hours { amount * 60.0 } else { amount })
            });
            out.push(Film {
                title: e.label(),
                year: year(Some(&first)).unwrap_or_default(),
                first,
                sitelinks: e.sitelinks,
                series: e.items("P179"),
                short: minutes.is_some_and(|m| m < 60.0),
                imdb: e
                    .claims("P345")
                    .iter()
                    .find_map(|c| Some(c.val()?.text()?.to_owned())),
                q,
            });
        }
        Ok(out)
    }

    /// A person's best-known films in a role, ranked by sitelinks: labelled,
    /// not shorts, not this title or its series, released before `before`.
    async fn other_works(
        &mut self,
        person: &str,
        prop: &'static str,
        exclude: &HashSet<String>,
        n: usize,
        before: Option<&str>,
    ) -> Got<Vec<Film>> {
        let mut films = self.films_with(person, prop).await?;
        films.sort_by_key(|f| std::cmp::Reverse(f.sitelinks));
        Ok(films
            .into_iter()
            .filter(|f| {
                f.title.is_some()
                    && !f.short
                    && !exclude.contains(&f.q)
                    && !f.series.iter().any(|s| exclude.contains(s))
                    && before.is_none_or(|b| f.first.as_str() < b)
            })
            .take(n)
            .collect())
    }

    /// Features in release order (shorts out).
    async fn filmography(&mut self, person: &str) -> Got<Vec<Film>> {
        let mut films: Vec<Film> = self
            .films_with(person, "P57")
            .await?
            .into_iter()
            .filter(|f| !f.short)
            .collect();
        films.sort_by(|a, b| a.first.cmp(&b.first));
        Ok(films)
    }

    /// Awards or nominations on a title: label, year, the people named.
    fn awards(&self, e: &Entity, prop: &str, who: &str) -> Vec<Award> {
        e.claims(prop)
            .iter()
            .filter_map(|c| {
                Some(Award {
                    award: self.label(c.item()?)?,
                    year: year(c.qual_date("P585").as_deref()),
                    who: c
                        .qual_items(who)
                        .iter()
                        .filter_map(|q| self.label(q))
                        .collect(),
                })
            })
            .collect()
    }

    /// The item ids a title names that need a label.
    fn refs(e: &Entity, props: &[&str]) -> Vec<String> {
        let mut out: Vec<String> = props.iter().flat_map(|p| e.items(p)).collect();
        for (prop, qual) in [
            ("P166", "P1346"),
            ("P1411", "P2453"),
            ("P577", "P291"),
            ("P444", "P447"),
        ] {
            for c in e.claims(prop) {
                out.extend(c.qual_items(qual));
            }
        }
        out
    }

    /// Ratio, genres and reception: what films and series share.
    fn common(&self, e: &Entity, facts: &mut TitleFacts) {
        facts.ratio = e.claims("P2061").iter().find_map(|c| match c.val()? {
            Val::Text(s) => Some(s.clone()),
            Val::Item(o) => self.label(o.id.as_deref()?),
        });
        facts.genres = self.name_list(e, "P136");
        let wins = self.awards(e, "P166", "P1346");
        let noms = self.awards(e, "P1411", "P2453");
        let budget = e.claims("P2130").iter().find_map(|c| {
            let v = c.val()?;
            Some((v.amount()?, v.obj()?.unit.clone().unwrap_or_default()))
        });
        facts.reception = Reception {
            scores: self.critic_scores(e),
            academy_nominations: noms
                .iter()
                .filter(|n| n.award.contains("Academy Award"))
                .count() as u32,
            wins,
            // Only US dollars are labelled.
            budget_usd: budget
                .filter(|(_, unit)| unit.ends_with("/Q4917"))
                .map(|(amount, _)| amount as u64),
        };
    }

    /// Rotten Tomatoes (the percent) and Metacritic from P444, the latest of
    /// each, with the review count and the date.
    fn critic_scores(&self, e: &Entity) -> Vec<Score> {
        let mut out: Vec<Score> = Vec::new();
        for c in e.claims("P444") {
            let Some(source) = c.qual_items("P447").first().and_then(|q| self.label(q)) else {
                continue;
            };
            if source != "Rotten Tomatoes" && source != "Metacritic" {
                continue;
            }
            let Some(value) = c.val().and_then(Val::text) else {
                continue;
            };
            if source == "Rotten Tomatoes" && !value.ends_with('%') {
                continue; // the average-rating form; the percent is the one people know
            }
            let date = c.qual_date("P585").unwrap_or_default();
            let score = Score {
                count: c.quals("P7887").find_map(Val::amount).map(|n| n as u32),
                date: (!date.is_empty()).then(|| date.clone()),
                value: value.to_owned(),
                source,
                of: None,
            };
            match out.iter_mut().find(|s| s.source == score.source) {
                Some(old) if old.date.clone().unwrap_or_default() < date => *old = score,
                Some(_) => {}
                None => out.push(score),
            }
        }
        out
    }

    async fn film(&mut self, imdb: &str, facts: &mut TitleFacts) {
        let meta = self.meta("movie", imdb).await;
        let meta = self.ok(meta).unwrap_or_default();
        facts.name = meta.name.clone();
        facts.year = year(meta.release_info.as_deref());
        let got = self.qid(imdb).await;
        let Some(q) = self.ok(got).flatten() else {
            return;
        };
        let got = self.entity(&q, &TITLE_CLAIMS).await;
        let Some(ent) = self.ok(got) else { return };
        let refs = Self::refs(
            &ent,
            &[
                "P2061", "P57", "P58", "P344", "P1040", "P86", "P2554", "P161", "P136", "P915",
                "P495", "P144", "P166", "P1411", "P179", "P155",
            ],
        );
        let got = self.labels(&refs).await;
        if self.ok(got).is_none() {
            return;
        }

        let releases: Vec<(String, Option<String>)> = ent
            .claims("P577")
            .iter()
            .filter_map(|c| Some((c.val()?.date()?, c.qual_items("P291").into_iter().next())))
            .collect();
        let first_release = releases.iter().map(|r| r.0.clone()).min();
        let first_full = releases
            .iter()
            .map(|r| r.0.clone())
            .filter(|d| d.len() == 10)
            .min();
        let mut exclude: HashSet<String> = ent.items("P179").into_iter().collect();
        exclude.insert(q.clone());
        if facts.name.is_empty() {
            facts.name = ent.label().unwrap_or_default();
        }
        facts.year = year(first_release.as_deref()).or(facts.year);
        self.common(&ent, facts);
        let noms = self.awards(&ent, "P1411", "P2453");

        // The crew, one role each, with their best-known other films.
        for (role, prop) in CREW {
            let people = self.names(&ent, prop);
            let Some((pq, _)) = people.first().cloned() else {
                continue;
            };
            let names: Vec<String> = people.into_iter().map(|(_, n)| n).collect();
            // Two directors get no card, so nothing is looked up for them.
            let single = role != Role::Director || names.len() == 1;
            let mut member = CrewMember {
                role,
                won: named(&facts.reception.wins, &names),
                nominated: named(&noms, &names),
                names,
                ..Default::default()
            };
            if role != Role::Screenplay && single {
                let got = self.other_works(&pq, prop, &exclude, 3, None).await;
                member.other = self
                    .ok(got)
                    .unwrap_or_default()
                    .iter()
                    .map(Film::work)
                    .collect();
            }
            if role == Role::Director && single {
                let got = self.filmography(&pq).await;
                member.filmography = self
                    .ok(got)
                    .unwrap_or_default()
                    .into_iter()
                    .filter_map(|f| f.imdb)
                    .collect();
            }
            facts.crew.push(member);
        }

        facts.music = self.composer(&ent, &q, &exclude, &noms, facts).await;
        let got = self.places(&ent, &releases).await;
        facts.place = self.ok(got);
        let got = self.page(&ent).await;
        facts.page = self.ok(got).flatten();
        facts.career = self
            .career(&ent, &q, &meta, &exclude, first_release, first_full)
            .await;
        let got = self.follows(&ent, facts.year).await;
        facts.follows = self.ok(got).flatten();
    }

    async fn composer(
        &mut self,
        ent: &Entity,
        q: &str,
        exclude: &HashSet<String>,
        noms: &[Award],
        facts: &TitleFacts,
    ) -> Option<Composer> {
        let (cq, name) = self.names(ent, "P86").into_iter().next()?;
        let who = [name.clone()];
        let got = self.other_works(&cq, "P86", exclude, 3, None).await;
        let other = self.ok(got).unwrap_or_default();
        let got = self.top_award(&cq, q).await;
        let top = self.ok(got).flatten();
        Some(Composer {
            other: other.iter().map(Film::work).collect(),
            won: named(&facts.reception.wins, &who),
            nominated: named(noms, &who),
            top,
            name,
        })
    }

    /// A person's best award (Academy, then BAFTA, then Golden Globe), only
    /// when it was for another work.
    async fn top_award(&mut self, person: &str, this: &str) -> Got<Option<TopAward>> {
        let claims = self.claims_of(person, "P166").await?;
        let refs: Vec<String> = claims
            .iter()
            .flat_map(|c| {
                c.item()
                    .map(str::to_owned)
                    .into_iter()
                    .chain(c.qual_items("P1686"))
            })
            .collect();
        self.labels(&refs).await?;
        let best = claims
            .iter()
            .filter_map(|c| {
                let award = self.label(c.item()?)?;
                let rank = ["Academy Award", "BAFTA", "Golden Globe"]
                    .iter()
                    .position(|k| award.contains(k))?;
                Some((rank, award, c))
            })
            .min_by_key(|(rank, _, _)| *rank);
        let Some((_, award, c)) = best else {
            return Ok(None);
        };
        let work = c.qual_items("P1686").into_iter().next();
        Ok(work
            .filter(|w| w != this)
            .and_then(|w| self.label(&w))
            .map(|work| TopAward {
                award,
                year: year(c.qual_date("P585").as_deref()),
                work,
            }))
    }

    /// Filming places with coordinates, and the first release in each
    /// country with a full date, four at most, in date order.
    async fn places(&mut self, ent: &Entity, releases: &[(String, Option<String>)]) -> Got<Places> {
        let mut out = Places {
            countries: self.name_list(ent, "P495"),
            ..Default::default()
        };
        for (pq, name) in self.names(ent, "P915") {
            if out.filming.len() == 3 {
                break;
            }
            if let Some((lat, lon)) = self.coords(&pq).await? {
                out.filming.push(Spot { name, lat, lon });
            }
        }
        let mut sorted: Vec<&(String, Option<String>)> = releases.iter().collect();
        sorted.sort_by(|a, b| a.0.cmp(&b.0));
        let mut seen = HashSet::new();
        for (date, place) in sorted {
            if out.releases.len() == 4 {
                break;
            }
            let Some(pq) = place else { continue };
            let Some(country) = self.label(pq) else {
                continue;
            };
            if date.len() < 10 || !seen.insert(country.clone()) {
                continue;
            }
            if let Some((lat, lon)) = self.coords(pq).await? {
                out.releases.push(Release {
                    date: date.clone(),
                    country,
                    lat,
                    lon,
                });
            }
        }
        Ok(out)
    }

    /// What the title is based on, when that is a written work.
    async fn page(&mut self, ent: &Entity) -> Got<Option<Source>> {
        for bq in ent.items("P144") {
            let book = self.entity(&bq, &["P50", "P31", "P577"]).await?;
            let types = book.items("P31");
            if !types.iter().any(|t| WRITTEN.contains(&t.as_str())) {
                continue; // a remake's source film is not "the page"
            }
            let Some(title) = book.label() else { continue };
            let author = book.items("P50").into_iter().next();
            let refs: Vec<String> = author.iter().chain(types.first()).cloned().collect();
            self.labels(&refs).await?;
            return Ok(Some(Source {
                title,
                author: author.and_then(|a| self.label(&a)),
                year: year(
                    book.claims("P577")
                        .iter()
                        .find_map(|c| c.val()?.date())
                        .as_deref(),
                ),
                kind: types.first().and_then(|t| self.label(t)),
            }));
        }
        Ok(None)
    }

    /// The one director's two earlier well-known films (no count: Wikidata
    /// mixes shorts and segments into features), and the lead's age at
    /// release with the film just before.
    async fn career(
        &mut self,
        ent: &Entity,
        q: &str,
        meta: &Meta,
        exclude: &HashSet<String>,
        first_release: Option<String>,
        first_full: Option<String>,
    ) -> Option<Career> {
        let mut career = Career::default();
        let directors = self.names(ent, "P57");
        if let ([(dq, name)], Some(_)) = (directors.as_slice(), &first_release) {
            let got = self.filmography(dq).await;
            let films = self.ok(got).unwrap_or_default();
            if let Some(at) = films.iter().position(|f| f.q == q) {
                let before: Vec<Work> = films[..at]
                    .iter()
                    .filter(|f| f.title.is_some() && f.sitelinks >= 10)
                    .map(Film::work)
                    .collect();
                let before = before[before.len().saturating_sub(2)..].to_vec();
                if !before.is_empty() {
                    career.director = Some(DirectorBefore {
                        name: name.clone(),
                        before,
                    });
                }
            }
        }
        // The lead is the meta addon's first billed name, found among the
        // cast by label.
        let lead = meta.cast.first().and_then(|first| {
            self.names(ent, "P161")
                .into_iter()
                .find(|(_, label)| label == first)
        });
        if let (Some((lq, name)), Some(released)) = (lead, &first_full) {
            let got = self.claims_of(&lq, "P569").await;
            let born = self
                .ok(got)
                .unwrap_or_default()
                .iter()
                .find_map(|c| c.val()?.date());
            if let Some(age) = born.as_deref().and_then(|b| age(b, released)) {
                let got = self
                    .other_works(&lq, "P161", exclude, 10, Some(released))
                    .await;
                let floor = year(Some(released)).unwrap_or_default() - 4;
                let prev = self
                    .ok(got)
                    .unwrap_or_default()
                    .into_iter()
                    .filter(|f| f.year >= floor)
                    .min_by_key(|f| (std::cmp::Reverse(f.year), std::cmp::Reverse(f.sitelinks)))
                    .map(|f| f.work());
                career.lead = Some(Lead { name, age, prev });
            }
        }
        (career.director.is_some() || career.lead.is_some()).then_some(career)
    }

    /// The title this one follows, when it came out in an earlier year.
    async fn follows(&mut self, ent: &Entity, this: Option<i32>) -> Got<Option<Follows>> {
        let Some(fq) = ent.items("P155").into_iter().next() else {
            return Ok(None);
        };
        let before = self.entity(&fq, &["P577", "P155"]).await?;
        let first = before
            .claims("P577")
            .iter()
            .filter_map(|c| c.val()?.date())
            .min();
        Ok(match (year(first.as_deref()), this, before.label()) {
            (Some(y), Some(t), Some(title)) if y < t => Some(Follows {
                title,
                year: y,
                more_before: !before.claims("P155").is_empty(),
            }),
            _ => None,
        })
    }

    /// A series' own row: its creators, composer, where it was filmed, its
    /// seasons from TVmaze's episode list, and what films get too.
    async fn series(&mut self, imdb: &str, show: Show, facts: &mut TitleFacts) {
        let got = self.episodes(show.id).await;
        let episodes = self.ok(got).unwrap_or_default();
        let got = self.meta("series", imdb).await;
        let meta = self.ok(got).unwrap_or_default();
        facts.name = if meta.name.is_empty() {
            show.name.clone()
        } else {
            meta.name
        };
        facts.year = year(show.premiered.as_deref());
        let mut series = SeriesFacts {
            network: show.network.or(show.web_channel).map(|n| n.name),
            ..Default::default()
        };
        for e in &episodes {
            // A season numbered by year (2019) is real; past that it is bad data, not a list to allocate.
            if e.season == 0 || e.season > MAX_SEASON {
                continue;
            }
            let at = e.season as usize - 1;
            if series.season_episodes.len() <= at {
                series.season_episodes.resize(at + 1, 0);
            }
            series.season_episodes[at] += 1;
        }
        let aired = episodes
            .iter()
            .filter_map(|e| e.airdate.clone().filter(|d| d.len() == 10));
        series.first_aired = aired.clone().min();
        series.last_aired = aired.max();
        let got = self.qid(imdb).await;
        if let Some(q) = self.ok(got).flatten() {
            let got = self.series_wikidata(&q, &mut series, facts).await;
            self.ok(got);
        }
        facts.series = Some(series);
    }

    async fn series_wikidata(
        &mut self,
        q: &str,
        series: &mut SeriesFacts,
        facts: &mut TitleFacts,
    ) -> Got<()> {
        // No awards for a series, as in the mock: Wikidata lists every season's
        // guild and acting awards, which say more about the cast than the show.
        let ent = self
            .entity(
                q,
                &["P170", "P86", "P915", "P136", "P2061", "P444", "P2130"],
            )
            .await?;
        let refs = Self::refs(&ent, &["P170", "P86", "P915", "P136", "P2061"]);
        self.labels(&refs).await?;
        series.creators = self.name_list(&ent, "P170");
        series.composers = self.name_list(&ent, "P86");
        if let Some((pq, name)) = self.names(&ent, "P915").into_iter().next()
            && let Some((lat, lon)) = self.coords(&pq).await?
        {
            series.filming.push(Spot { name, lat, lon });
        }
        self.common(&ent, facts);
        Ok(())
    }

    /// An episode's row: its title, air date and score from TVmaze, its
    /// director, writers and director of photography from Wikidata.
    async fn episode(&mut self, imdb: &str, season: u32, number: u32, facts: &mut TitleFacts) {
        let mut ep = EpisodeFacts {
            season,
            number,
            ..Default::default()
        };
        let got = self.show(imdb).await;
        if let Some(show) = self.ok(got).flatten() {
            facts.name = show.name.clone();
            facts.year = year(show.premiered.as_deref());
            ep.network = show.network.or(show.web_channel).map(|n| n.name);
            let got = self.episodes(show.id).await;
            let list = self.ok(got).unwrap_or_default();
            if let Some(e) = list
                .into_iter()
                .find(|e| e.season == season && e.number == Some(number))
            {
                ep.title = e.name;
                ep.aired = e.airdate.filter(|d| !d.is_empty());
                if let Some(avg) = e.rating.average {
                    facts.reception.scores.push(Score {
                        source: "TVmaze".into(),
                        value: format!("{avg:.1}/10"),
                        of: Some("episode".into()),
                        ..Default::default()
                    });
                }
            }
        }
        let got = self.episode_crew(imdb, season, number, &mut ep).await;
        self.ok(got);
        facts.episode = Some(ep);
    }

    /// The episode's item: the series' season items by label ("... season
    /// 1"), then that season's episodes by their number qualifier.
    async fn episode_crew(
        &mut self,
        imdb: &str,
        season: u32,
        number: u32,
        ep: &mut EpisodeFacts,
    ) -> Got<()> {
        let Some(sq) = self.qid(imdb).await? else {
            return Ok(());
        };
        let seasons = self
            .search(
                &format!("haswbstatement:P179={sq} haswbstatement:P31=Q3464665"),
                100,
            )
            .await?;
        self.labels(&seasons).await?;
        let suffix = format!("season {season}");
        let Some(season_q) = seasons.into_iter().find(|s| {
            self.label(s)
                .is_some_and(|l| l.to_lowercase().ends_with(&suffix))
        }) else {
            return Ok(());
        };
        let ids = self
            .search(&format!("haswbstatement:P4908={season_q}"), 200)
            .await?;
        let ents = self
            .entities(&ids, &["P4908", "P57", "P58", "P344"], false, |_| {})
            .await?;
        let number = number.to_string();
        let Some(e) = ids.iter().filter_map(|q| ents.get(q)).find(|e| {
            e.claims("P4908").iter().any(|c| {
                c.item() == Some(season_q.as_str())
                    && c.quals("P1545").any(|v| v.text() == Some(number.as_str()))
            })
        }) else {
            return Ok(());
        };
        let refs: Vec<String> = ["P57", "P58", "P344"]
            .iter()
            .flat_map(|p| e.items(p))
            .collect();
        self.labels(&refs).await?;
        ep.directors = self.name_list(e, "P57");
        ep.writers = self.name_list(e, "P58");
        ep.cinematographers = self.name_list(e, "P344");
        Ok(())
    }
}

/// The awards that name one of `names`.
fn named(list: &[Award], names: &[String]) -> Vec<Award> {
    list.iter()
        .filter(|a| a.who.iter().any(|w| names.contains(w)))
        .cloned()
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn days_become_dates() {
        assert_eq!(civil(0), "1970-01-01");
        assert_eq!(civil(11_016), "2000-02-29");
        assert_eq!(civil(20_806), "2026-12-19");
    }

    #[test]
    fn a_vague_date_means_its_last_day() {
        assert_eq!(last_day("2027"), "2027-12-31");
        assert_eq!(last_day("2027-03"), "2027-03-31");
        assert_eq!(last_day("2027-03-05"), "2027-03-05");
    }

    #[test]
    fn ages_count_whole_years() {
        assert_eq!(age("1942-07-13", "1982-06-25"), Some(39));
        assert_eq!(age("1942-06-25", "1982-06-25"), Some(40));
        assert_eq!(age("1942-07", "1982-06-25"), None);
    }

    #[test]
    fn entities_keep_only_what_is_read() {
        let raw = r#"{"entities":{"Q1":{"labels":{"de":{"value":"x"},"mul":{"value":"Eins"}},
            "claims":{"P18":[{"mainsnak":{"datavalue":{"value":"a.jpg"}}}],
              "P577":[{"rank":"deprecated","mainsnak":{"datavalue":{"value":{"time":"+1990-01-01T00:00:00Z","precision":11}}}},
                      {"rank":"normal","mainsnak":{"datavalue":{"value":{"time":"+1982-06-25T00:00:00Z","precision":11}}},
                       "qualifiers":{"P291":[{"datavalue":{"value":{"id":"Q30"}}}],"P123":[{}]}}]},
            "sitelinks":{"enwiki":{"title":"x"},"dewiki":{"title":"y"}}},
            "Q2":{"labels":[],"claims":[],"sitelinks":[]}}}"#;
        let mut got: Entities = serde_json::from_str(raw).unwrap();
        let one = got.entities.get_mut("Q1").unwrap();
        one.prune(&["P577"]);
        assert_eq!(one.label().as_deref(), Some("Eins"));
        assert_eq!(one.sitelinks, 2);
        assert_eq!(one.claims("P577").len(), 1);
        assert_eq!(one.claims("P577")[0].qual_items("P291"), ["Q30"]);
        assert_eq!(
            one.claims("P577")[0].val().unwrap().date().as_deref(),
            Some("1982-06-25")
        );
        assert!(one.claims("P18").is_empty());
        // What the recorder writes reads back the same.
        let again: Entities = serde_json::from_str(&serde_json::to_string(&got).unwrap()).unwrap();
        assert_eq!(again.entities["Q1"].sitelinks, 2);
        assert_eq!(again.entities["Q1"].claims("P577").len(), 1);
        assert!(again.entities["Q2"].label().is_none());
    }
}
