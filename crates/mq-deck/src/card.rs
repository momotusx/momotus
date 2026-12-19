//! The cards the apps draw (plans/loading-deck-build.md 2): one generic
//! struct, so each app has one renderer. The core composes them per form,
//! orders them and drives the rotation; apps draw the sections present, in
//! the order declared here.

use serde::Serialize;

use crate::facts::{
    Award, Career, Composer, CrewMember, EpisodeFacts, Follows, Places, Reception, Role, Score,
    Source, TitleFacts, Work,
};
use crate::land;

/// Where the deck is drawn. Desktop takes the TV layout scaled, so it gets
/// TV's trims.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, serde::Deserialize)]
#[cfg_attr(
    feature = "ts",
    derive(ts_rs::TS),
    ts(export, export_to = "../../../apps/web/src/core/generated/")
)]
#[serde(rename_all = "camelCase")]
pub enum DeckForm {
    #[default]
    Tv,
    Phone,
    Desktop,
}

impl DeckForm {
    pub fn wide(self) -> bool {
        !matches!(self, DeckForm::Phone)
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
#[cfg_attr(
    feature = "ts",
    derive(ts_rs::TS),
    ts(export, export_to = "../../../apps/web/src/core/generated/")
)]
#[serde(rename_all = "camelCase")]
pub enum DeckLayout {
    /// Everything in one column.
    #[default]
    Stack,
    /// Text on the left; `list`, `facts` or `map` in a right column.
    Split,
    /// Text on the left; the `cover` box on the right.
    Cover,
}

/// The card on screen now, in `PlaybackSnapshot.deck` (null before 8 s and
/// once the first frame shows).
#[derive(Debug, Clone, PartialEq, Serialize)]
#[cfg_attr(
    feature = "ts",
    derive(ts_rs::TS),
    ts(export, export_to = "../../../apps/web/src/core/generated/")
)]
#[serde(rename_all = "camelCase")]
pub struct DeckView {
    pub card: DeckCard,
    /// Its place in this start's order, from 0, and how many there are.
    pub index: u32,
    pub count: u32,
    /// Every card has been shown: this one stays, and the time bar hides.
    pub hold: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[cfg_attr(
    feature = "ts",
    derive(ts_rs::TS),
    ts(export, export_to = "../../../apps/web/src/core/generated/")
)]
#[serde(rename_all = "camelCase")]
pub struct DeckCard {
    /// `tech`, `ratio`, `genre`, `pilot`, `crew`, `music`, `where`, `page`,
    /// `career`, `first`, `reception`, `history`, `episode`, `series`.
    pub kind: String,
    pub layout: DeckLayout,
    /// The small line above ("Director of photography").
    pub eyebrow: String,
    pub title: Option<String>,
    /// `title` is a person's name, drawn larger.
    pub big: bool,
    pub body: Option<String>,
    /// Lines of text, each a run of spans; a strong span is drawn bold.
    pub lines: Vec<Vec<DeckSpan>>,
    /// Award pills.
    pub chips: Vec<String>,
    pub list: Option<DeckList>,
    pub scores: Vec<DeckScore>,
    pub facts: Vec<DeckFact>,
    pub strip: Option<DeckStrip>,
    pub cover: Option<DeckCover>,
    pub map: Option<DeckMap>,
    /// How long it stays: 1.5 s plus 0.22 s a word of this form's text,
    /// 5 to 10 s.
    pub dwell_ms: u32,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[cfg_attr(
    feature = "ts",
    derive(ts_rs::TS),
    ts(export, export_to = "../../../apps/web/src/core/generated/")
)]
pub struct DeckSpan {
    pub text: String,
    pub strong: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[cfg_attr(
    feature = "ts",
    derive(ts_rs::TS),
    ts(export, export_to = "../../../apps/web/src/core/generated/")
)]
pub struct DeckList {
    pub heading: String,
    pub rows: Vec<DeckRow>,
}

/// A list row: text on the left, a value (a year, a date) on the right.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[cfg_attr(
    feature = "ts",
    derive(ts_rs::TS),
    ts(export, export_to = "../../../apps/web/src/core/generated/")
)]
pub struct DeckRow {
    pub text: String,
    pub value: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[cfg_attr(
    feature = "ts",
    derive(ts_rs::TS),
    ts(export, export_to = "../../../apps/web/src/core/generated/")
)]
pub struct DeckScore {
    /// "8.1/10", "89%".
    pub value: String,
    /// "IMDb", "Rotten Tomatoes, series".
    pub source: String,
    /// "132 reviews, as of January 2026".
    pub note: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[cfg_attr(
    feature = "ts",
    derive(ts_rs::TS),
    ts(export, export_to = "../../../apps/web/src/core/generated/")
)]
pub struct DeckFact {
    pub label: String,
    pub value: String,
}

/// The season strip: one mark per episode, `index` (from 0) filled.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[cfg_attr(
    feature = "ts",
    derive(ts_rs::TS),
    ts(export, export_to = "../../../apps/web/src/core/generated/")
)]
pub struct DeckStrip {
    pub index: u32,
    pub count: u32,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[cfg_attr(
    feature = "ts",
    derive(ts_rs::TS),
    ts(export, export_to = "../../../apps/web/src/core/generated/")
)]
pub struct DeckCover {
    pub title: String,
    pub author: Option<String>,
}

/// A map in the card's own units (Mercator, the world 2048 wide): the view
/// box, land outlines cropped to it as flat `x, y, x, y, ...` rings, and the
/// points. At most 4 KB as JSON.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[cfg_attr(
    feature = "ts",
    derive(ts_rs::TS),
    ts(export, export_to = "../../../apps/web/src/core/generated/")
)]
pub struct DeckMap {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
    pub land: Vec<Vec<i32>>,
    pub points: Vec<DeckPoint>,
    /// Draw a dashed line through the points that are not `main`, in order
    /// (the release order).
    pub route: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[cfg_attr(
    feature = "ts",
    derive(ts_rs::TS),
    ts(export, export_to = "../../../apps/web/src/core/generated/")
)]
pub struct DeckPoint {
    pub x: i32,
    pub y: i32,
    pub label: Option<String>,
    /// The filming place: a larger dot with a halo.
    pub main: bool,
}

/// What the device knows that the relay does not: the form, the stream, the
/// meta addon's answer, the title page's scores and the library.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Local {
    pub form: DeckForm,
    pub name: String,
    pub year: Option<i32>,
    pub series: bool,
    /// The chosen stream's quality as the release name says it ("1080p").
    pub quality: Option<String>,
    /// The meta addon's genres.
    pub genres: Vec<String>,
    /// The meta addon's IMDb rating ("8.1").
    pub imdb_rating: Option<String>,
    /// The title page's TMDB and Trakt answers, when it fetched them: a
    /// percent and the votes behind it.
    pub tmdb: Option<(u32, u32)>,
    pub trakt: Option<(u32, u32)>,
    /// The meta addon's episode: season, number, its title.
    pub episode: Option<(u32, u32, String)>,
    /// Titles of the library's watched films by this title's director (other
    /// than this one), oldest first.
    pub watched_by_director: Vec<String>,
    /// The app's own autoplay opened this start (the next episode).
    pub auto_next: bool,
}

// The lessons: written once for every title, picked by what the data says
// (the approved mock's texts, design/loading-ideas/deck.html).

const RATIO: [(&str, &str, &str); 5] = [
    (
        "2.35:1",
        "Why the picture is so wide",
        "is framed at 2.35:1, the widescreen \"scope\" ratio. It is usually made with anamorphic lenses, which squeeze a wide view onto the film; the projector's lens stretched it back out.",
    ),
    (
        "2.39:1",
        "Why the picture is so wide",
        "is framed at 2.39:1, today's widescreen \"scope\" ratio. The bars above and below the picture on a 16:9 screen are part of the design, not a fault of the file.",
    ),
    (
        "2.40:1",
        "Why the picture is so wide",
        "is framed at 2.40:1, the widescreen \"scope\" ratio. The bars above and below the picture on a 16:9 screen are part of the design, not a fault of the file.",
    ),
    (
        "1.85:1",
        "A frame made for cinemas",
        "is framed at 1.85:1, the usual widescreen frame of cinemas. It is close to a 16:9 television, so it fills the screen almost to the edges.",
    ),
    (
        "1.37:1",
        "The Academy frame",
        "is framed at 1.37:1, the \"Academy ratio\" of the sound era. On a wide screen it sits between bars at the sides, as it was shot.",
    ),
];

/// The first entry any genre label contains (lowercase) wins, in this order.
const GENRE: [(&[&str], &str, &str); 8] = [
    (
        &["neo-noir"],
        "Neo-noir",
        "Films made after the classic noir years of the 1940s and 1950s that bring back their look and mood: hard shadows, wet streets, a tired hero and no clean right or wrong.",
    ),
    (
        &["cyberpunk"],
        "Cyberpunk",
        "High tech, low life: crowded cities, giant companies and machines that come close to people. The word comes from science fiction writing of the early 1980s.",
    ),
    (
        &["film noir"],
        "Film noir",
        "French critics gave the name, \"black film\", to the dark American crime films of the 1940s: low light, deep shadows, voice-over and a world where everyone has something to hide.",
    ),
    (
        &["horror"],
        "How horror works",
        "Horror leans on what you do not see. Sound and the edge of the frame do much of the work; a long shot of an empty room can be scarier than any monster.",
    ),
    (
        &["thriller", "crime"],
        "Suspense",
        "Hitchcock's example: a bomb under the table that suddenly goes off gives the audience fifteen seconds of surprise. Show them the bomb first, and you get fifteen minutes of suspense.",
    ),
    (
        &["mystery"],
        "The fair-play clue",
        "A good mystery shows you every clue it needs. When the answer comes, it should feel surprising and, looking back, obvious.",
    ),
    (
        &["science fiction", "sci-fi"],
        "Science fiction on film",
        "Science fiction asks \"what if?\" about science and machines. On screen it has always pushed effects forward, from models and painted backdrops to digital worlds.",
    ),
    (
        &["drama"],
        "The close-up",
        "Drama lives in faces. A close-up lets a small change in an actor's eyes carry a scene that a wide shot would lose.",
    ),
];

const PILOT: (&str, &str) = (
    "The pilot",
    "A pilot is the first episode, made to sell a series. It is often shot long before the rest of the season, which is why sets, casting or even faces can change in episode two.",
);

/// The file's resolution as the release name says it: what to call it and
/// what that means.
const TECH: [(&[&str], &str, &str); 4] = [
    (
        &["2160", "4k", "uhd"],
        "4K",
        "Up to 3840 by 2160 pixels, four times the detail of 1080p; it shows best on a large 4K screen. A wide film uses fewer lines and leaves bars.",
    ),
    (
        &["1080"],
        "1080p",
        "Up to 1920 by 1080 pixels, every line drawn on every frame; the \"p\" stands for progressive. A wide film uses fewer lines and leaves bars.",
    ),
    (
        &["720"],
        "720p",
        "Up to 1280 by 720 pixels, every line drawn on every frame; the \"p\" stands for progressive. A wide film uses fewer lines and leaves bars.",
    ),
    (
        &["576", "480"],
        "standard definition",
        "The resolution of DVDs and older television, about 720 pixels across. On a large screen it looks soft, as it did when it was made.",
    ),
];

const PRESTIGE: [&str; 6] = [
    "Academy Award",
    "BAFTA",
    "Golden Globe",
    "Cannes",
    "Venice",
    "Berlin",
];

const MONTHS: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];

fn role_label(role: Role) -> &'static str {
    match role {
        Role::Director => "Director",
        Role::Screenplay => "Screenplay",
        Role::Cinematography => "Director of photography",
        Role::Editor => "Editor",
        Role::ProductionDesign => "Production designer",
    }
}

fn role_text(role: Role) -> &'static str {
    match role {
        Role::Director => {
            "Has the last word on what the film is: the performances, the shots, the cut."
        }
        Role::Screenplay => "Writes the story, the scenes and the words everyone says.",
        Role::Cinematography => {
            "Decides how every shot looks: the light, the lens, where the camera stands and how it moves."
        }
        Role::Editor => {
            "Chooses which take, which shot and for how long; much of a film's rhythm is made in the cut."
        }
        Role::ProductionDesign => {
            "Designs the world on screen: the sets, the places, the look of every room and street."
        }
    }
}

fn role_also(role: Role) -> &'static str {
    match role {
        Role::Director => "Also directed",
        Role::Cinematography => "Also shot",
        Role::Editor => "Also cut",
        Role::Screenplay | Role::ProductionDesign => "Also designed",
    }
}

/// "A", "A and B", "A, B and C".
fn join(items: &[String]) -> String {
    match items {
        [] => String::new(),
        [one] => one.clone(),
        [head @ .., last] => format!("{} and {last}", head.join(", ")),
    }
}

/// `1982-06-25` as "25 June 1982"; anything shorter as it is.
fn long_date(date: &str) -> String {
    let month = date.get(5..7).and_then(|m| m.parse::<usize>().ok());
    match (
        date.len(),
        month,
        date.get(8..10).and_then(|d| d.parse::<u32>().ok()),
    ) {
        (10, Some(m @ 1..=12), Some(d)) => match date.get(..4) {
            Some(y) => format!("{d} {} {y}", MONTHS[m - 1]),
            None => date.to_owned(),
        },
        _ => date.to_owned(),
    }
}

/// `2026-01-15` or `2026-01` as "January 2026".
fn month_year(date: &str) -> String {
    match (
        date.get(5..7).and_then(|m| m.parse::<usize>().ok()),
        date.get(..4),
    ) {
        (Some(m @ 1..=12), Some(y)) => format!("{} {y}", MONTHS[m - 1]),
        _ => date.to_owned(),
    }
}

fn ordinal(n: usize) -> String {
    let suffix = match (n % 10, n % 100) {
        (_, 11..=13) => "th",
        (1, _) => "st",
        (2, _) => "nd",
        (3, _) => "rd",
        _ => "th",
    };
    format!("{n}{suffix}")
}

/// 28000000 as "28 million", 1500000 as "1.5 million", 15844 as "16 thousand".
fn amount(n: u64) -> String {
    if n >= 10_000_000 {
        format!("{} million", (n as f64 / 1e6).round())
    } else if n >= 1_000_000 {
        format!("{:.1} million", n as f64 / 1e6)
    } else if n >= 1000 {
        format!("{} thousand", (n as f64 / 1e3).round())
    } else {
        n.to_string()
    }
}

fn prestige(award: &str) -> usize {
    PRESTIGE
        .iter()
        .position(|k| award.contains(k))
        .unwrap_or(PRESTIGE.len())
}

/// The awards best known first (Academy, BAFTA, Golden Globe, Cannes,
/// Venice, Berlin), the rest in their own order.
fn by_prestige(list: &[Award]) -> Vec<&Award> {
    let mut out: Vec<&Award> = list.iter().collect();
    out.sort_by_key(|a| prestige(&a.award));
    out
}

/// Country names that read with "the" ("the United States").
fn country(name: &str) -> String {
    const THE: [&str; 6] = [
        "United ",
        "Netherlands",
        "People's Republic",
        "Czech Republic",
        "Philippines",
        "Bahamas",
    ];
    if THE.iter().any(|t| name.starts_with(t)) {
        format!("the {name}")
    } else {
        name.to_owned()
    }
}

fn years_after(later: i32, earlier: i32) -> String {
    match later.saturating_sub(earlier) {
        0 => "the same year as".into(),
        1 => "a year after".into(),
        d => format!("{d} years after"),
    }
}

fn span(text: impl Into<String>, strong: bool) -> DeckSpan {
    DeckSpan {
        text: text.into(),
        strong,
    }
}

fn plain(text: impl Into<String>) -> Vec<DeckSpan> {
    vec![span(text, false)]
}

/// "Created by " plus a bold name.
fn labelled(label: &str, value: impl Into<String>) -> Vec<DeckSpan> {
    vec![span(label, false), span(value, true)]
}

fn card(kind: &str, eyebrow: impl Into<String>) -> DeckCard {
    DeckCard {
        kind: kind.into(),
        eyebrow: eyebrow.into(),
        ..Default::default()
    }
}

fn row(text: impl Into<String>, value: impl Into<String>) -> DeckRow {
    DeckRow {
        text: text.into(),
        value: value.into(),
    }
}

fn fact(label: &str, value: impl Into<String>) -> DeckFact {
    DeckFact {
        label: label.into(),
        value: value.into(),
    }
}

/// Every word the card shows on this form, for its reading time.
fn words(c: &DeckCard) -> usize {
    let count = |s: &str| s.split_whitespace().count();
    let mut n = count(&c.eyebrow)
        + c.title.as_deref().map_or(0, count)
        + c.body.as_deref().map_or(0, count)
        + c.lines
            .iter()
            .flatten()
            .map(|s| count(&s.text))
            .sum::<usize>()
        + c.chips.iter().map(|s| count(s)).sum::<usize>()
        + c.scores
            .iter()
            .map(|s| count(&s.value) + count(&s.source) + s.note.as_deref().map_or(0, count))
            .sum::<usize>()
        + c.facts
            .iter()
            .map(|f| count(&f.label) + count(&f.value))
            .sum::<usize>();
    if let Some(list) = &c.list {
        n += count(&list.heading)
            + list
                .rows
                .iter()
                .map(|r| count(&r.text) + count(&r.value))
                .sum::<usize>();
    }
    if let Some(map) = &c.map {
        n += map
            .points
            .iter()
            .filter_map(|p| p.label.as_deref())
            .map(count)
            .sum::<usize>();
    }
    n
}

fn done(mut c: DeckCard) -> DeckCard {
    c.dwell_ms = dwell_ms(words(&c));
    c
}

/// Per-form trims (plans/loading-deck-build.md 2): the TV and the desktop
/// show more of a list than a phone.
struct Trim {
    works: usize,
    scores: usize,
    wins: usize,
    /// The budget line and the episode's director of photography.
    extra: bool,
}

impl Trim {
    fn of(form: DeckForm) -> Trim {
        if form.wide() {
            Trim {
                works: 3,
                scores: 5,
                wins: 2,
                extra: true,
            }
        } else {
            Trim {
                works: 2,
                scores: 4,
                wins: 1,
                extra: false,
            }
        }
    }
}

/// Every card with data for this title on this form, before ordering.
/// `facts` is the title's (or the episode's) row, `series` the series' row
/// for an episode.
pub fn cards(
    facts: Option<&TitleFacts>,
    series: Option<&TitleFacts>,
    local: &Local,
) -> Vec<DeckCard> {
    let trim = Trim::of(local.form);
    // The row with the title-wide facts: the series' own for an episode.
    let (row, episode) = if local.series {
        (
            series.or(facts.filter(|f| f.episode.is_none())),
            facts.and_then(|f| f.episode.as_ref()),
        )
    } else {
        (facts, None)
    };
    let name = if local.name.is_empty() {
        row.map(|r| r.name.clone()).unwrap_or_default()
    } else {
        local.name.clone()
    };
    let year = row.and_then(|r| r.year).or(local.year);
    let mut out = Vec::new();

    if local.series {
        out.extend(episode_card(episode, row, local, &trim));
        out.extend(row.and_then(|r| series_card(r, &name)));
        let first = episode
            .map(|e| (e.season, e.number))
            .or(local.episode.as_ref().map(|e| (e.0, e.1)));
        if first == Some((1, 1)) {
            let mut c = card("pilot", "Film school");
            c.title = Some(PILOT.0.into());
            c.body = Some(PILOT.1.into());
            out.push(done(c));
        }
    }
    out.extend(tech_card(local));
    let what = if local.series { "series" } else { "film" };
    if let Some((_, head, text)) = row
        .and_then(|r| r.ratio.as_deref())
        .and_then(|ratio| RATIO.iter().find(|(r, _, _)| *r == ratio))
    {
        let mut c = card("ratio", format!("Film school, this {what}'s frame"));
        c.title = Some((*head).into());
        c.body = Some(format!("{name} {text}"));
        out.push(done(c));
    }
    let labels: Vec<String> = row
        .map(|r| r.genres.as_slice())
        .unwrap_or_default()
        .iter()
        .chain(&local.genres)
        .map(|g| g.to_lowercase())
        .collect();
    if let Some((_, head, text)) = GENRE
        .iter()
        .find(|(keys, _, _)| keys.iter().any(|k| labels.iter().any(|l| l.contains(k))))
    {
        let mut c = card("genre", format!("Film school, this {what}'s genre"));
        c.title = Some((*head).into());
        c.body = Some((*text).into());
        out.push(done(c));
    }
    if let Some(f) = row.filter(|_| !local.series) {
        out.extend(crew_cards(f, &trim));
        out.extend(f.music.as_ref().map(|m| music_card(m, &trim)));
        out.extend(f.place.as_ref().and_then(|p| where_card(p, year)));
        out.extend(f.page.as_ref().map(|p| page_card(p, f, year)));
        out.extend(f.career.as_ref().and_then(|c| career_card(c, year)));
        out.extend(f.follows.as_ref().and_then(|p| first_card(p, year)));
    }
    let episode_row = facts.filter(|f| f.episode.is_some());
    out.extend(reception_card(row, episode_row, local, &trim));
    if !local.series {
        out.extend(history_card(row, local));
    }
    out
}

fn episode_card(
    episode: Option<&EpisodeFacts>,
    row: Option<&TitleFacts>,
    local: &Local,
    trim: &Trim,
) -> Option<DeckCard> {
    let (season, number, title) = match (episode, &local.episode) {
        (Some(e), from_meta) => {
            let title = if e.title.is_empty() {
                from_meta.as_ref().map(|m| m.2.clone()).unwrap_or_default()
            } else {
                e.title.clone()
            };
            (e.season, e.number, title)
        }
        (None, Some((s, n, t))) => (*s, *n, t.clone()),
        (None, None) => return None,
    };
    let count = row
        .and_then(|r| r.series.as_ref())
        .and_then(|s| s.season_episodes.get((season as usize).checked_sub(1)?))
        .copied()
        .filter(|&n| n >= number && n > 0);
    let mut c = card(
        "episode",
        match count {
            Some(n) => format!("Season {season}, episode {number} of {n}"),
            None => format!("Season {season}, episode {number}"),
        },
    );
    c.title = (!title.is_empty()).then_some(title);
    c.strip = count.map(|count| DeckStrip {
        index: number.saturating_sub(1),
        count,
    });
    if let Some(e) = episode {
        if let Some(aired) = &e.aired {
            let value = match &e.network {
                Some(net) => format!("{}, {net}", long_date(aired)),
                None => long_date(aired),
            };
            c.facts.push(fact("First aired", value));
        }
        match (e.writers.first(), e.directors.first()) {
            (Some(w), Some(d)) if w == d => c.facts.push(fact("Written and directed by", w)),
            _ => {
                if !e.writers.is_empty() {
                    let two: Vec<String> = e.writers.iter().take(2).cloned().collect();
                    c.facts.push(fact("Written by", join(&two)));
                }
                if let Some(d) = e.directors.first() {
                    c.facts.push(fact("Directed by", d));
                }
            }
        }
        if let Some(dp) = e.cinematographers.first().filter(|_| trim.extra) {
            c.facts.push(fact("Cinematography", dp));
        }
    }
    Some(done(c))
}

fn series_card(row: &TitleFacts, name: &str) -> Option<DeckCard> {
    let s = row.series.as_ref()?;
    if s.creators.is_empty() && s.composers.is_empty() && s.filming.is_empty() {
        return None;
    }
    let mut c = card("series", name);
    if !s.creators.is_empty() {
        let two: Vec<String> = s.creators.iter().take(2).cloned().collect();
        c.lines.push(labelled("Created by ", join(&two)));
    }
    if let Some(m) = s.composers.first() {
        c.lines.push(labelled("Music by ", m));
    }
    if let Some(place) = s.filming.first() {
        c.lines.push(labelled("Filmed in ", &place.name));
        c.map = land::map(
            &[(place.lat, place.lon, Some(place.name.clone()), true)],
            false,
        );
        c.layout = DeckLayout::Split;
    }
    Some(done(c))
}

fn tech_card(local: &Local) -> Option<DeckCard> {
    let quality = local.quality.as_deref()?.to_lowercase();
    let (_, head, text) = TECH
        .iter()
        .find(|(keys, _, _)| keys.iter().any(|k| quality.contains(k)))?;
    let mut c = card("tech", "What you are about to watch");
    c.title = Some(format!("This file: {head}"));
    c.body = Some((*text).into());
    Some(done(c))
}

/// One card per crew role: the director only when there is one, the
/// screenplay only when fewer than three other roles have a card.
fn crew_cards(f: &TitleFacts, trim: &Trim) -> Vec<DeckCard> {
    let shown: Vec<&CrewMember> = f
        .crew
        .iter()
        .filter(|c| !c.names.is_empty())
        .filter(|c| c.role != Role::Director || c.names.len() == 1)
        .collect();
    let others = shown.iter().filter(|c| c.role != Role::Screenplay).count();
    shown
        .into_iter()
        .filter(|c| c.role != Role::Screenplay || others < 3)
        .map(|m| crew_card(m, trim))
        .collect()
}

fn crew_card(m: &CrewMember, trim: &Trim) -> DeckCard {
    let mut c = card("crew", role_label(m.role));
    let names: Vec<String> = m.names.iter().take(2).cloned().collect();
    c.title = Some(join(&names));
    c.big = true;
    c.body = Some(role_text(m.role).into());
    // Awards only for the crew, never for the cast: a cast award can give
    // the story away.
    if let Some(won) = by_prestige(&m.won).first() {
        c.chips.push(match won.year {
            Some(y) => format!("Won the {}, {y}, for this film", won.award),
            None => format!("Won the {} for this film", won.award),
        });
    } else if let Some(nom) = by_prestige(&m.nominated).first() {
        c.chips.push(match nom.year {
            Some(y) => format!("Nominated for the {}, {y}", nom.award),
            None => format!("Nominated for the {}", nom.award),
        });
    }
    if !m.other.is_empty() {
        c.layout = DeckLayout::Split;
        c.list = Some(works_list(role_also(m.role), &m.other, trim));
    }
    done(c)
}

fn works_list(heading: &str, works: &[Work], trim: &Trim) -> DeckList {
    DeckList {
        heading: heading.into(),
        rows: works
            .iter()
            .take(trim.works)
            .map(|w| row(&w.title, w.year.to_string()))
            .collect(),
    }
}

fn music_card(m: &Composer, trim: &Trim) -> DeckCard {
    let mut c = card("music", "Music");
    c.title = Some(m.name.clone());
    c.big = true;
    c.body = Some(
        "Writes the score: the music under the scenes that the characters themselves do not hear."
            .into(),
    );
    if let Some(won) = by_prestige(&m.won).first() {
        c.chips.push(format!("Won the {} for this film", won.award));
    } else if let Some(nom) = by_prestige(&m.nominated).first() {
        c.chips.push(format!("Nominated for the {}", nom.award));
    }
    if let Some(top) = &m.top {
        c.chips
            .push(format!("Won the {} for {}", top.award, top.work));
    }
    if !m.other.is_empty() {
        c.layout = DeckLayout::Split;
        c.list = Some(works_list("Also scored", &m.other, trim));
    }
    done(c)
}

/// The map and the release order: at least two places in all.
fn where_card(p: &Places, year: Option<i32>) -> Option<DeckCard> {
    let releases = &p.releases[..p.releases.len().min(4)];
    if p.filming.len() + releases.len() < 2 {
        return None;
    }
    let mut c = card(
        "where",
        if p.countries.is_empty() {
            year.map(|y| y.to_string()).unwrap_or_default()
        } else {
            let names: Vec<String> = p.countries.iter().map(|n| country(n)).collect();
            format!("Made in {}", join(&names))
        },
    );
    c.layout = DeckLayout::Split;
    let rows = if releases.is_empty() {
        p.filming
            .iter()
            .map(|s| row("Filmed in", &s.name))
            .collect()
    } else {
        releases
            .iter()
            .enumerate()
            .map(|(i, r)| row(format!("{}. {}", i + 1, r.country), long_date(&r.date)))
            .collect()
    };
    c.list = Some(DeckList {
        heading: String::new(),
        rows,
    });
    let points: Vec<_> = p
        .filming
        .iter()
        .map(|s| (s.lat, s.lon, Some(format!("Filmed in {}", s.name)), true))
        .chain(
            releases
                .iter()
                .enumerate()
                .map(|(i, r)| (r.lat, r.lon, Some((i + 1).to_string()), false)),
        )
        .collect();
    c.map = land::map(&points, true);
    Some(done(c))
}

fn page_card(p: &Source, f: &TitleFacts, year: Option<i32>) -> DeckCard {
    let book = p
        .kind
        .as_deref()
        .is_some_and(|k| ["novel", "literary", "book"].iter().any(|w| k.contains(w)));
    let mut c = card(
        "page",
        if book {
            "Based on the book"
        } else {
            "Based on"
        },
    );
    c.layout = DeckLayout::Cover;
    c.title = Some(p.title.clone());
    let mut body = Vec::new();
    if let Some(author) = &p.author {
        body.push(match p.year {
            Some(y) => format!("by {author}, {y}."),
            None => format!("by {author}."),
        });
    }
    let screenplay: Vec<String> = f
        .crew
        .iter()
        .find(|c| c.role == Role::Screenplay)
        .map(|c| c.names.iter().take(2).cloned().collect())
        .unwrap_or_default();
    if !screenplay.is_empty() {
        body.push(format!("Screenplay by {}.", join(&screenplay)));
    }
    c.body = (!body.is_empty()).then(|| body.join(" "));
    if let Some(gap) = year
        .zip(p.year)
        .and_then(|(film, book)| film.checked_sub(book))
        .filter(|&gap| gap > 0)
    {
        c.lines
            .push(plain(format!("{gap} years from the page to the screen.")));
    }
    c.cover = Some(DeckCover {
        title: p.title.clone(),
        author: p.author.clone(),
    });
    done(c)
}

fn career_card(career: &Career, year: Option<i32>) -> Option<DeckCard> {
    let mut c = card("career", "Where they were");
    if let Some(d) = career.director.as_ref().filter(|d| !d.before.is_empty()) {
        let before: Vec<String> = d
            .before
            .iter()
            .map(|w| format!("{} ({})", w.title, w.year))
            .collect();
        c.lines.push(plain(format!(
            "{} made it after {}.",
            d.name,
            before.join(" and ")
        )));
    }
    if let Some(l) = &career.lead {
        let prev = match (&l.prev, year) {
            (Some(p), Some(y)) => format!(", {} {}", years_after(y, p.year), p.title),
            _ => String::new(),
        };
        c.lines.push(plain(format!(
            "{} was {} when it came out{prev}.",
            l.name, l.age
        )));
    }
    (!c.lines.is_empty()).then(|| done(c))
}

/// Only for a title released in an earlier year.
fn first_card(p: &Follows, year: Option<i32>) -> Option<DeckCard> {
    let gap = year?.checked_sub(p.year)?;
    if gap <= 0 {
        return None;
    }
    let mut c = card("first", "Before this one");
    c.title = Some(format!("This follows {} ({}).", p.title, p.year));
    let came = if gap == 1 {
        "It came a year earlier.".to_owned()
    } else {
        format!("It came {gap} years earlier.")
    };
    c.body = Some(if p.more_before {
        format!("{came} There are earlier ones too.")
    } else {
        format!("{came} Seen it already? You are ready.")
    });
    Some(done(c))
}

fn reception_card(
    row: Option<&TitleFacts>,
    episode_row: Option<&TitleFacts>,
    local: &Local,
    trim: &Trim,
) -> Option<DeckCard> {
    // What a score rates, said when the title is a series.
    let series_of = |of: &Option<String>| match of {
        Some(of) => Some(of.clone()),
        None => local.series.then(|| "series".to_owned()),
    };
    let mut scores: Vec<Score> = Vec::new();
    if let Some(r) = &local.imdb_rating {
        scores.push(Score {
            source: "IMDb".into(),
            value: format!("{r}/10"),
            of: series_of(&None),
            ..Default::default()
        });
    }
    for s in row
        .into_iter()
        .chain(episode_row)
        .flat_map(|r| &r.reception.scores)
    {
        scores.push(Score {
            of: series_of(&s.of),
            ..s.clone()
        });
    }
    for (source, got) in [("TMDB", local.tmdb), ("Trakt", local.trakt)] {
        if let Some((percent, votes)) = got {
            scores.push(Score {
                source: source.into(),
                value: format!("{percent}%"),
                count: Some(votes),
                of: series_of(&None),
                ..Default::default()
            });
        }
    }
    // User scores need 50 votes; critic scores keep their review count.
    let critic = |s: &Score| matches!(s.source.as_str(), "Rotten Tomatoes" | "Metacritic");
    scores.retain(|s| critic(s) || s.count.is_none_or(|n| n >= 50));
    let empty = Reception::default();
    let r = row.map_or(&empty, |r| &r.reception);
    if scores.len() < 2 && r.wins.is_empty() {
        return None;
    }
    let mut c = card("reception", "How it was received");
    c.scores = scores
        .iter()
        .take(trim.scores)
        .map(|s| {
            let mut note = Vec::new();
            if let Some(n) = s.count {
                let what = if critic(s) { "reviews" } else { "votes" };
                note.push(format!("{} {what}", amount(n.into())));
            }
            if let Some(d) = &s.date {
                note.push(format!("as of {}", month_year(d)));
            }
            DeckScore {
                value: s.value.clone(),
                source: match &s.of {
                    Some(of) => format!("{}, {of}", s.source),
                    None => s.source.clone(),
                },
                note: (!note.is_empty()).then(|| note.join(", ")),
            }
        })
        .collect();
    for a in by_prestige(&r.wins).into_iter().take(trim.wins) {
        let mut line = vec![span("Won the ", false), span(&a.award, true)];
        if let Some(y) = a.year {
            line.push(span(format!(", {y}"), false));
        }
        c.lines.push(line);
    }
    match r.academy_nominations {
        0 => {}
        1 => c.lines.push(plain("1 Academy Award nomination")),
        n => c
            .lines
            .push(plain(format!("{n} Academy Award nominations"))),
    }
    if let Some(usd) = r.budget_usd.filter(|_| trim.extra) {
        c.lines.push(vec![
            span("Budget ", false),
            span(format!("{} US dollars", amount(usd)), true),
            span(", as given on Wikidata", false),
        ]);
    }
    Some(done(c))
}

/// Only when the library holds another watched film by this title's one
/// director; the match ran on the device.
fn history_card(row: Option<&TitleFacts>, local: &Local) -> Option<DeckCard> {
    if local.watched_by_director.is_empty() {
        return None;
    }
    let director = row?
        .crew
        .iter()
        .find(|c| c.role == Role::Director && c.names.len() == 1)?;
    let seen = &local.watched_by_director;
    let mut c = card("history", "Your history");
    c.title = Some(format!(
        "Your {} {} film",
        ordinal(seen.len() + 1),
        director.names[0]
    ));
    let recent: Vec<String> = seen.iter().rev().take(3).rev().cloned().collect();
    c.body = Some(if seen.len() > 3 {
        format!("Most recently you watched {}.", join(&recent))
    } else {
        format!("You have watched {}.", join(&recent))
    });
    Some(done(c))
}

/// Kinds that may not follow each other: the film school lessons count as
/// one, as in the mock.
fn group(kind: &str) -> &str {
    match kind {
        "ratio" | "genre" | "pilot" => "school",
        k => k,
    }
}

/// xorshift64: enough to shuffle a dozen cards, no rand crate needed.
struct Rng(u64);

impl Rng {
    fn new(seed: u64) -> Rng {
        Rng((seed ^ 0x9E37_79B9_7F4A_7C15).max(1))
    }

    fn below(&mut self, n: usize) -> usize {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        (x % n as u64) as usize
    }
}

/// Taking `pool[at]` next still leaves an order with no two of a group in
/// a row: no group holds more than every other place of the rest, and the
/// taken card's own group cannot have the first place.
fn leaves_room(pool: &[DeckCard], at: usize) -> bool {
    let prev = group(&pool[at].kind);
    let rest = pool.len() - 1;
    let mut counts: Vec<(&str, usize)> = Vec::new();
    for (i, c) in pool.iter().enumerate() {
        if i == at {
            continue;
        }
        match counts.iter_mut().find(|(g, _)| *g == group(&c.kind)) {
            Some((_, n)) => *n += 1,
            None => counts.push((group(&c.kind), 1)),
        }
    }
    counts.iter().all(|&(g, n)| {
        n <= if g == prev {
            rest / 2
        } else {
            rest.div_ceil(2)
        }
    })
}

/// The order a start shows `cards` in: shuffled by `seed`, no two of one
/// kind in a row, the episode card first for a series; only the episode
/// card when the start was auto-played.
pub fn order(cards: Vec<DeckCard>, local: &Local, seed: u64) -> Vec<DeckCard> {
    let (mut out, mut pool): (Vec<_>, Vec<_>) =
        cards.into_iter().partition(|c| c.kind == "episode");
    out.truncate(1);
    if local.auto_next {
        return out;
    }
    let mut rng = Rng::new(seed);
    for i in (1..pool.len()).rev() {
        pool.swap(i, rng.below(i + 1));
    }
    while !pool.is_empty() {
        let prev = out.last().map(|c| group(&c.kind).to_owned());
        let differs = |c: &DeckCard| prev.as_deref() != Some(group(&c.kind));
        let at = (0..pool.len())
            .find(|&i| differs(&pool[i]) && leaves_room(&pool, i))
            .or_else(|| (0..pool.len()).find(|&i| differs(&pool[i])))
            .unwrap_or(0);
        out.push(pool.remove(at));
    }
    out
}

/// 1.5 s plus 0.22 s a word of the card's text, 5 to 10 s.
pub fn dwell_ms(words: usize) -> u32 {
    (1500 + 220 * words.min(100) as u32).clamp(5000, 10_000)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::facts::{DirectorBefore, Lead, Release, Spot};

    fn facts(json: &str) -> TitleFacts {
        serde_json::from_str(json).expect("recorded facts")
    }

    #[test]
    fn odd_dates_never_panic() {
        for date in ["abc\u{e9}12x34", "\u{e9}\u{e9}-01-15", "20", ""] {
            long_date(date);
            month_year(date);
        }
        assert_eq!(long_date("1982-06-25"), "25 June 1982");
        assert_eq!(month_year("1982-06"), "June 1982");
    }

    fn blade_runner() -> TitleFacts {
        facts(include_str!("../tests/fixtures/tt0083658/facts.json"))
    }

    fn local(form: DeckForm) -> Local {
        Local {
            form,
            name: "Blade Runner".into(),
            year: Some(1982),
            quality: Some("1080p".into()),
            genres: vec!["Action".into(), "Drama".into(), "Sci-Fi".into()],
            imdb_rating: Some("8.1".into()),
            tmdb: Some((79, 15_844)),
            trakt: Some((80, 29_679)),
            ..Default::default()
        }
    }

    fn kinds(cards: &[DeckCard]) -> Vec<&str> {
        cards.iter().map(|c| c.kind.as_str()).collect()
    }

    fn find<'a>(cards: &'a [DeckCard], kind: &str, eyebrow: &str) -> &'a DeckCard {
        cards
            .iter()
            .find(|c| c.kind == kind && c.eyebrow == eyebrow)
            .unwrap_or_else(|| panic!("no {kind} card {eyebrow:?} in {:?}", kinds(cards)))
    }

    fn text(line: &[DeckSpan]) -> String {
        line.iter().map(|s| s.text.as_str()).collect()
    }

    /// Every string a card shows.
    fn all_text(c: &DeckCard) -> String {
        let mut out = vec![c.eyebrow.clone()];
        out.extend(c.title.clone());
        out.extend(c.body.clone());
        out.extend(c.lines.iter().map(|l| text(l)));
        out.extend(c.chips.clone());
        if let Some(l) = &c.list {
            out.push(l.heading.clone());
            out.extend(l.rows.iter().map(|r| format!("{} {}", r.text, r.value)));
        }
        out.extend(c.facts.iter().map(|f| format!("{} {}", f.label, f.value)));
        out.extend(
            c.scores
                .iter()
                .map(|s| format!("{} {} {:?}", s.value, s.source, s.note)),
        );
        out.join(" ")
    }

    #[test]
    fn blade_runner_reads_as_the_mock() {
        let br = blade_runner();
        let tv = cards(Some(&br), None, &local(DeckForm::Tv));
        assert_eq!(
            kinds(&tv),
            [
                "tech",
                "ratio",
                "genre",
                "crew",
                "crew",
                "crew",
                "crew",
                "music",
                "where",
                "page",
                "career",
                "reception"
            ]
        );
        let tech = find(&tv, "tech", "What you are about to watch");
        assert_eq!(tech.title.as_deref(), Some("This file: 1080p"));
        let ratio = find(&tv, "ratio", "Film school, this film's frame");
        assert!(
            ratio
                .body
                .as_deref()
                .unwrap()
                .starts_with("Blade Runner is framed at 2.35:1")
        );
        assert!(
            ratio
                .body
                .as_deref()
                .unwrap()
                .contains("the projector's lens")
        );
        let genre = find(&tv, "genre", "Film school, this film's genre");
        assert_eq!(genre.title.as_deref(), Some("Neo-noir"));

        let director = find(&tv, "crew", "Director");
        assert_eq!(director.title.as_deref(), Some("Ridley Scott"));
        assert!(director.big);
        assert_eq!(
            director.chips,
            ["Nominated for the Saturn Award for Best Director, 1983"]
        );
        let list = director.list.as_ref().unwrap();
        assert_eq!(list.heading, "Also directed");
        assert_eq!(list.rows.len(), 3);
        assert_eq!(
            (list.rows[1].text.as_str(), list.rows[1].value.as_str()),
            ("Alien", "1979")
        );
        let dp = find(&tv, "crew", "Director of photography");
        assert_eq!(
            dp.chips,
            ["Won the BAFTA Award for Best Cinematography, 1983, for this film"]
        );
        assert_eq!(dp.list.as_ref().unwrap().heading, "Also shot");
        assert_eq!(
            find(&tv, "crew", "Editor").list.as_ref().unwrap().heading,
            "Also cut"
        );

        let music = find(&tv, "music", "Music");
        assert_eq!(
            music.chips,
            [
                "Nominated for the BAFTA Award for Best Original Music",
                "Won the Academy Award for Best Original Score for Chariots of Fire"
            ]
        );
        assert_eq!(music.list.as_ref().unwrap().heading, "Also scored");

        let place = find(&tv, "where", "Made in the United States and Hong Kong");
        let rows = &place.list.as_ref().unwrap().rows;
        assert_eq!(rows.len(), 4);
        assert_eq!(
            (rows[0].text.as_str(), rows[0].value.as_str()),
            ("1. United States", "25 June 1982")
        );
        let map = place.map.as_ref().unwrap();
        assert!(land::json_len(map) <= land::MAX_JSON);
        assert_eq!(map.points.len(), 5);
        assert_eq!(
            map.points[0].label.as_deref(),
            Some("Filmed in Los Angeles")
        );
        assert!(map.points[0].main && map.route);

        let page = find(&tv, "page", "Based on the book");
        assert_eq!(page.layout, DeckLayout::Cover);
        assert_eq!(
            page.body.as_deref(),
            Some("by Philip K. Dick, 1968. Screenplay by Hampton Fancher and David Peoples.")
        );
        assert_eq!(
            text(&page.lines[0]),
            "14 years from the page to the screen."
        );

        let career = find(&tv, "career", "Where they were");
        assert_eq!(
            text(&career.lines[0]),
            "Ridley Scott made it after The Duellists (1977) and Alien (1979)."
        );
        assert_eq!(
            text(&career.lines[1]),
            "Harrison Ford was 39 when it came out, a year after Raiders of the Lost Ark."
        );

        let reception = find(&tv, "reception", "How it was received");
        let scores: Vec<(&str, &str, Option<&str>)> = reception
            .scores
            .iter()
            .map(|s| (s.value.as_str(), s.source.as_str(), s.note.as_deref()))
            .collect();
        assert_eq!(
            scores,
            [
                ("8.1/10", "IMDb", None),
                (
                    "84/100",
                    "Metacritic",
                    Some("15 reviews, as of January 2026")
                ),
                (
                    "89%",
                    "Rotten Tomatoes",
                    Some("132 reviews, as of January 2026")
                ),
                ("79%", "TMDB", Some("16 thousand votes")),
                ("80%", "Trakt", Some("30 thousand votes")),
            ]
        );
        let lines: Vec<String> = reception.lines.iter().map(|l| text(l)).collect();
        assert_eq!(
            lines,
            [
                "Won the BAFTA Award for Best Cinematography, 1983",
                "Won the BAFTA Award for Best Production Design, 1983",
                "2 Academy Award nominations",
                "Budget 28 million US dollars, as given on Wikidata",
            ]
        );
        assert!(reception.lines[0][1].strong);
    }

    #[test]
    fn the_phone_shows_less() {
        let br = blade_runner();
        let phone = cards(Some(&br), None, &local(DeckForm::Phone));
        let desktop = cards(Some(&br), None, &local(DeckForm::Desktop));
        assert_eq!(desktop, cards(Some(&br), None, &local(DeckForm::Tv)));
        assert_eq!(
            find(&phone, "crew", "Director")
                .list
                .as_ref()
                .unwrap()
                .rows
                .len(),
            2
        );
        assert_eq!(
            find(&phone, "music", "Music")
                .list
                .as_ref()
                .unwrap()
                .rows
                .len(),
            2
        );
        let r = find(&phone, "reception", "How it was received");
        assert_eq!(r.scores.len(), 4);
        let lines: Vec<String> = r.lines.iter().map(|l| text(l)).collect();
        assert_eq!(
            lines,
            [
                "Won the BAFTA Award for Best Cinematography, 1983",
                "2 Academy Award nominations"
            ]
        );
        let (p, t) = (
            find(&phone, "crew", "Director").dwell_ms,
            find(&desktop, "crew", "Director").dwell_ms,
        );
        assert!(p < t, "the dwell follows the form's own text: {p} {t}");
    }

    #[test]
    fn a_sequel_says_what_came_first() {
        let f = facts(include_str!("../tests/fixtures/tt1856101/facts.json"));
        let l = Local {
            name: "Blade Runner 2049".into(),
            ..local(DeckForm::Tv)
        };
        let all = cards(Some(&f), None, &l);
        let first = find(&all, "first", "Before this one");
        assert_eq!(
            first.title.as_deref(),
            Some("This follows Blade Runner (1982).")
        );
        assert_eq!(
            first.body.as_deref(),
            Some("It came 35 years earlier. Seen it already? You are ready.")
        );
        let career = find(&all, "career", "Where they were");
        assert_eq!(
            text(&career.lines[0]),
            "Denis Villeneuve made it after Sicario (2015) and Arrival (2016)."
        );
        let mut more = f.clone();
        more.follows.as_mut().unwrap().more_before = true;
        let all = cards(Some(&more), None, &l);
        assert!(
            find(&all, "first", "Before this one")
                .body
                .as_deref()
                .unwrap()
                .ends_with("There are earlier ones too.")
        );
        // Not an earlier release: no card.
        more.follows.as_mut().unwrap().year = 2017;
        assert!(!kinds(&cards(Some(&more), None, &l)).contains(&"first"));
    }

    fn breaking_bad(form: DeckForm) -> (TitleFacts, TitleFacts, Local) {
        let series = facts(include_str!("../tests/fixtures/tt0903747/facts.json"));
        let episode = facts(include_str!("../tests/fixtures/tt0903747-1-1/facts.json"));
        let l = Local {
            form,
            name: "Breaking Bad".into(),
            year: Some(2008),
            series: true,
            quality: Some("720p".into()),
            genres: vec!["Crime".into(), "Drama".into(), "Thriller".into()],
            imdb_rating: Some("9.5".into()),
            trakt: Some((93, 76_703)),
            episode: Some((1, 1, "Pilot".into())),
            ..Default::default()
        };
        (episode, series, l)
    }

    #[test]
    fn a_series_episode_has_its_strip_and_pilot_lesson() {
        let (episode, series, l) = breaking_bad(DeckForm::Tv);
        let all = cards(Some(&episode), Some(&series), &l);
        assert_eq!(
            kinds(&all),
            ["episode", "series", "pilot", "tech", "genre", "reception"]
        );
        let ep = &all[0];
        assert_eq!(ep.eyebrow, "Season 1, episode 1 of 7");
        assert_eq!(ep.title.as_deref(), Some("Pilot"));
        assert_eq!(ep.strip, Some(DeckStrip { index: 0, count: 7 }));
        let kv: Vec<(&str, &str)> = ep
            .facts
            .iter()
            .map(|f| (f.label.as_str(), f.value.as_str()))
            .collect();
        assert_eq!(
            kv,
            [
                ("First aired", "20 January 2008, AMC"),
                ("Written and directed by", "Vince Gilligan"),
                ("Cinematography", "John Toll"),
            ]
        );
        let s = find(&all, "series", "Breaking Bad");
        let lines: Vec<String> = s.lines.iter().map(|l| text(l)).collect();
        assert_eq!(
            lines,
            [
                "Created by Vince Gilligan",
                "Music by Dave Porter",
                "Filmed in Albuquerque"
            ]
        );
        assert!(s.map.is_some());
        assert_eq!(
            find(&all, "pilot", "Film school").title.as_deref(),
            Some("The pilot")
        );
        assert_eq!(
            find(&all, "tech", "What you are about to watch")
                .title
                .as_deref(),
            Some("This file: 720p")
        );
        assert_eq!(
            find(&all, "genre", "Film school, this series's genre")
                .title
                .as_deref(),
            Some("Suspense")
        );
        let r = find(&all, "reception", "How it was received");
        let sources: Vec<&str> = r.scores.iter().map(|s| s.source.as_str()).collect();
        assert_eq!(
            sources,
            ["IMDb, series", "TVmaze, episode", "Trakt, series"]
        );

        // The phone drops the director of photography.
        let (episode, series, l) = breaking_bad(DeckForm::Phone);
        let phone = cards(Some(&episode), Some(&series), &l);
        assert_eq!(phone[0].facts.len(), 2);
    }

    #[test]
    fn an_episode_without_a_count_has_no_strip() {
        let (episode, mut series, l) = breaking_bad(DeckForm::Tv);
        series.series.as_mut().unwrap().season_episodes.clear();
        let all = cards(Some(&episode), Some(&series), &l);
        assert_eq!(all[0].eyebrow, "Season 1, episode 1");
        assert_eq!(all[0].strip, None);
        // No relay at all: the meta addon's episode still makes the card.
        let all = cards(None, None, &l);
        assert_eq!(
            kinds(&all),
            ["episode", "pilot", "tech", "genre", "reception"]
        );
        assert_eq!(all[0].title.as_deref(), Some("Pilot"));
        // Not the first episode: no pilot lesson.
        let l = Local {
            episode: Some((2, 3, "Bit by a Dead Bee".into())),
            ..l
        };
        assert!(!kinds(&cards(None, None, &l)).contains(&"pilot"));
    }

    #[test]
    fn an_obscure_film_gets_the_five_cards_it_has_data_for() {
        let f = facts(include_str!("../tests/fixtures/tt2281299/facts.json"));
        let l = Local {
            name: "Invertigo".into(),
            year: Some(2014),
            quality: Some("1080p".into()),
            genres: vec!["Drama".into()],
            ..Default::default()
        };
        let all = cards(Some(&f), None, &l);
        assert_eq!(kinds(&all), ["tech", "genre", "crew", "crew", "career"]);
        assert_eq!(all[1].title.as_deref(), Some("How horror works"));
        assert_eq!(all[3].eyebrow, "Screenplay");
        assert_eq!(all[3].title.as_deref(), Some("Ehren Kruger"));
        assert!(all[3].list.is_none());
    }

    #[test]
    fn the_screenplay_card_shows_only_beside_fewer_than_three_other_roles() {
        let member = |role, name: &str| CrewMember {
            role,
            names: vec![name.into()],
            ..Default::default()
        };
        let mut f = TitleFacts {
            crew: vec![
                member(Role::Director, "A"),
                member(Role::Screenplay, "B"),
                member(Role::Cinematography, "C"),
            ],
            ..Default::default()
        };
        let l = Local::default();
        let crew = |f: &TitleFacts| -> Vec<String> {
            cards(Some(f), None, &l)
                .into_iter()
                .filter(|c| c.kind == "crew")
                .map(|c| c.eyebrow)
                .collect()
        };
        assert_eq!(
            crew(&f),
            ["Director", "Screenplay", "Director of photography"]
        );
        f.crew.push(member(Role::Editor, "D"));
        f.crew.push(member(Role::ProductionDesign, "E"));
        assert_eq!(
            crew(&f),
            [
                "Director",
                "Director of photography",
                "Editor",
                "Production designer"
            ]
        );
        // Two directors: no director card, and no history card either.
        f.crew[0].names.push("F".into());
        let l = Local {
            watched_by_director: vec!["X".into()],
            ..Default::default()
        };
        let all = cards(Some(&f), None, &l);
        assert!(!all.iter().any(|c| c.eyebrow == "Director"));
        assert!(!kinds(&all).contains(&"history"));
    }

    #[test]
    fn where_needs_two_places_and_shows_four_releases() {
        let release = |c: &str, d: &str| Release {
            date: d.into(),
            country: c.into(),
            lat: 50.0,
            lon: 10.0,
        };
        let mut f = TitleFacts {
            place: Some(Places {
                filming: vec![Spot {
                    name: "New York City".into(),
                    lat: 40.7,
                    lon: -74.0,
                }],
                ..Default::default()
            }),
            year: Some(2014),
            ..Default::default()
        };
        let l = Local::default();
        assert!(!kinds(&cards(Some(&f), None, &l)).contains(&"where"));
        let p = f.place.as_mut().unwrap();
        p.releases = ["France", "Germany", "Italy", "Spain", "Japan"]
            .iter()
            .enumerate()
            .map(|(i, c)| release(c, &format!("2014-0{}-01", i + 1)))
            .collect();
        let all = cards(Some(&f), None, &l);
        let c = find(&all, "where", "2014");
        assert_eq!(c.list.as_ref().unwrap().rows.len(), 4);
        assert_eq!(c.map.as_ref().unwrap().points.len(), 5);
        assert_eq!(c.list.as_ref().unwrap().rows[3].text, "4. Spain");
    }

    #[test]
    fn reception_needs_two_scores_or_an_award() {
        let l = Local {
            imdb_rating: Some("6.0".into()),
            tmdb: Some((70, 49)),
            ..Default::default()
        };
        // 49 votes is not enough: one score left.
        assert!(!kinds(&cards(None, None, &l)).contains(&"reception"));
        let l = Local {
            tmdb: Some((70, 50)),
            ..l
        };
        assert!(kinds(&cards(None, None, &l)).contains(&"reception"));
        // A critic score with few reviews counts; an award alone is enough.
        let mut f = TitleFacts::default();
        f.reception.wins.push(Award {
            award: "Cannes Palme d'Or".into(),
            year: Some(1994),
            who: vec![],
        });
        f.reception.academy_nominations = 1;
        let all = cards(Some(&f), None, &Local::default());
        let r = find(&all, "reception", "How it was received");
        assert!(r.scores.is_empty());
        let lines: Vec<String> = r.lines.iter().map(|l| text(l)).collect();
        assert_eq!(
            lines,
            [
                "Won the Cannes Palme d'Or, 1994",
                "1 Academy Award nomination"
            ]
        );
        f.reception.wins.clear();
        f.reception.scores.push(Score {
            source: "Metacritic".into(),
            value: "70/100".into(),
            count: Some(5),
            date: Some("2026-01".into()),
            of: None,
        });
        let l = Local {
            imdb_rating: Some("6.0".into()),
            ..Default::default()
        };
        let all = cards(Some(&f), None, &l);
        let r = find(&all, "reception", "How it was received");
        assert_eq!(
            r.scores[1].note.as_deref(),
            Some("5 reviews, as of January 2026")
        );
    }

    #[test]
    fn awards_rank_by_prestige() {
        let award = |a: &str| Award {
            award: a.into(),
            year: None,
            who: vec![],
        };
        let list = [
            award("Hugo Award"),
            award("Berlin Silver Bear"),
            award("Golden Globe Award for Best Score"),
            award("Academy Award for Best Picture"),
        ];
        let got: Vec<&str> = by_prestige(&list)
            .iter()
            .map(|a| a.award.as_str())
            .collect();
        assert_eq!(
            got,
            [
                "Academy Award for Best Picture",
                "Golden Globe Award for Best Score",
                "Berlin Silver Bear",
                "Hugo Award"
            ]
        );
    }

    #[test]
    fn history_counts_this_film_after_the_ones_watched() {
        let br = blade_runner();
        let l = Local {
            watched_by_director: vec!["Alien".into(), "Gladiator".into()],
            ..local(DeckForm::Tv)
        };
        let all = cards(Some(&br), None, &l);
        let h = find(&all, "history", "Your history");
        assert_eq!(h.title.as_deref(), Some("Your 3rd Ridley Scott film"));
        assert_eq!(
            h.body.as_deref(),
            Some("You have watched Alien and Gladiator.")
        );
        let l = Local {
            watched_by_director: ["Alien", "Gladiator", "The Martian", "Napoleon"]
                .map(String::from)
                .to_vec(),
            ..l
        };
        let all = cards(Some(&br), None, &l);
        let h = find(&all, "history", "Your history");
        assert_eq!(h.title.as_deref(), Some("Your 5th Ridley Scott film"));
        assert_eq!(
            h.body.as_deref(),
            Some("Most recently you watched Gladiator, The Martian and Napoleon.")
        );
        assert!(!kinds(&cards(Some(&br), None, &local(DeckForm::Tv))).contains(&"history"));
    }

    #[test]
    fn no_card_says_he_or_she() {
        let f = TitleFacts {
            name: "The Hurt Locker".into(),
            year: Some(2008),
            crew: vec![CrewMember {
                role: Role::Director,
                names: vec!["Kathryn Bigelow".into()],
                other: vec![Work {
                    title: "Point Break".into(),
                    year: 1991,
                    sitelinks: 50,
                }],
                won: vec![Award {
                    award: "Academy Award for Best Director".into(),
                    year: Some(2010),
                    who: vec!["Kathryn Bigelow".into()],
                }],
                ..Default::default()
            }],
            career: Some(Career {
                director: Some(DirectorBefore {
                    name: "Kathryn Bigelow".into(),
                    before: vec![Work {
                        title: "Strange Days".into(),
                        year: 1995,
                        sitelinks: 40,
                    }],
                }),
                lead: Some(Lead {
                    name: "Jeremy Renner".into(),
                    age: 37,
                    prev: None,
                }),
            }),
            ..Default::default()
        };
        let l = Local {
            watched_by_director: vec!["Point Break".into()],
            quality: Some("2160p".into()),
            genres: vec!["Thriller".into(), "War".into()],
            ..Default::default()
        };
        let (episode, series, bb) = breaking_bad(DeckForm::Tv);
        let mut all = cards(Some(&f), None, &l);
        all.extend(cards(Some(&blade_runner()), None, &local(DeckForm::Tv)));
        all.extend(cards(Some(&episode), Some(&series), &bb));
        assert!(all.iter().any(|c| c.kind == "history"));
        for c in &all {
            let words: Vec<String> = all_text(c)
                .split(|ch: char| !ch.is_alphabetic())
                .map(str::to_lowercase)
                .collect();
            for pronoun in [
                "he", "she", "him", "her", "his", "hers", "himself", "herself",
            ] {
                assert!(
                    !words.iter().any(|w| w == pronoun),
                    "{pronoun:?} in {}",
                    all_text(c)
                );
            }
        }
    }

    #[test]
    fn local_only_cards_need_no_relay() {
        let l = Local {
            name: "Some Film".into(),
            quality: Some("WEB-DL 2160p HDR".into()),
            genres: vec!["Horror".into()],
            imdb_rating: Some("7.0".into()),
            trakt: Some((70, 400)),
            ..Default::default()
        };
        let all = cards(None, None, &l);
        assert_eq!(kinds(&all), ["tech", "genre", "reception"]);
        assert_eq!(all[0].title.as_deref(), Some("This file: 4K"));
        // An unknown resolution and no genre lesson: no card for either.
        let l = Local {
            quality: Some("CAM".into()),
            genres: vec!["Western".into()],
            imdb_rating: None,
            ..l
        };
        assert!(cards(None, None, &l).is_empty());
    }

    #[test]
    fn dwell_is_clamped_to_5_to_10_seconds() {
        assert_eq!(dwell_ms(0), 5000);
        assert_eq!(dwell_ms(16), 5020);
        assert_eq!(dwell_ms(30), 8100);
        assert_eq!(dwell_ms(39), 10_000);
        assert_eq!(dwell_ms(usize::MAX), 10_000);
        for c in cards(Some(&blade_runner()), None, &local(DeckForm::Tv)) {
            assert_eq!(c.dwell_ms, dwell_ms(words(&c)), "{}", c.kind);
        }
    }

    fn deck(kinds: &[&str]) -> Vec<DeckCard> {
        kinds
            .iter()
            .enumerate()
            .map(|(i, k)| DeckCard {
                kind: (*k).into(),
                title: Some(i.to_string()),
                ..Default::default()
            })
            .collect()
    }

    /// Room for an order with no two of a group in a row.
    fn feasible(cards: &[DeckCard]) -> bool {
        let rest: Vec<&DeckCard> = cards.iter().filter(|c| c.kind != "episode").collect();
        let lead = cards.iter().any(|c| c.kind == "episode");
        let n = rest.len();
        let mut groups: Vec<&str> = rest.iter().map(|c| group(&c.kind)).collect();
        groups.sort();
        groups.dedup();
        groups.iter().all(|g| {
            let k = rest.iter().filter(|c| group(&c.kind) == *g).count();
            let cap = if lead && *g == "episode" {
                n / 2
            } else {
                n.div_ceil(2)
            };
            k <= cap
        })
    }

    #[test]
    fn order_never_repeats_and_never_puts_one_kind_twice_in_a_row() {
        const KINDS: [&str; 13] = [
            "tech",
            "ratio",
            "genre",
            "pilot",
            "crew",
            "music",
            "where",
            "page",
            "career",
            "first",
            "reception",
            "history",
            "series",
        ];
        let mut rng = Rng::new(7);
        let mut checked = 0;
        for _ in 0..400 {
            let mut picked: Vec<&str> = (0..rng.below(14))
                .map(|_| KINDS[rng.below(KINDS.len())])
                .collect();
            if rng.below(2) == 0 {
                picked.push("episode");
            }
            let cards = deck(&picked);
            for seed in 0..25 {
                let out = order(cards.clone(), &Local::default(), seed);
                let mut a: Vec<_> = out.iter().map(|c| c.title.clone()).collect();
                let mut b: Vec<_> = cards.iter().map(|c| c.title.clone()).collect();
                a.sort();
                b.sort();
                assert_eq!(a, b, "every card exactly once");
                if picked.contains(&"episode") {
                    assert_eq!(out[0].kind, "episode");
                }
                if feasible(&cards) {
                    checked += 1;
                    for w in out.windows(2) {
                        assert_ne!(group(&w[0].kind), group(&w[1].kind), "{:?}", kinds(&out));
                    }
                }
            }
        }
        assert!(checked > 5000, "{checked}");
    }

    #[test]
    fn the_order_is_shuffled_by_the_seed() {
        let all = cards(Some(&blade_runner()), None, &local(DeckForm::Tv));
        let l = Local::default();
        assert_eq!(order(all.clone(), &l, 3), order(all.clone(), &l, 3));
        let firsts: std::collections::HashSet<String> = (0..50)
            .map(|s| order(all.clone(), &l, s)[0].eyebrow.clone())
            .collect();
        assert!(firsts.len() > 4, "{firsts:?}");
        // Four crew cards among twelve still never touch.
        for seed in 0..500 {
            let out = order(all.clone(), &l, seed);
            assert!(
                out.windows(2)
                    .all(|w| group(&w[0].kind) != group(&w[1].kind))
            );
        }
    }

    #[test]
    fn an_auto_played_episode_shows_only_its_card() {
        let (episode, series, l) = breaking_bad(DeckForm::Tv);
        let all = cards(Some(&episode), Some(&series), &l);
        let next = Local {
            auto_next: true,
            ..l.clone()
        };
        assert_eq!(kinds(&order(all.clone(), &next, 1)), ["episode"]);
        let by_hand = order(all, &l, 1);
        assert_eq!(by_hand[0].kind, "episode");
        assert_eq!(by_hand.len(), 6);
        assert!(order(deck(&["tech", "genre"]), &next, 1).is_empty());
    }
}
