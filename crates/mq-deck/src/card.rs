//! The cards the apps draw (plans/loading-deck-build.md 2): one generic
//! struct, so each app has one renderer. The core composes them per form,
//! orders them and drives the rotation; apps draw the sections present, in
//! the order declared here.

use serde::Serialize;

use crate::facts::TitleFacts;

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

/// Every card with data for this title on this form, before ordering.
/// `facts` is the title's (or the episode's) row, `series` the series' row
/// for an episode.
pub fn cards(
    facts: Option<&TitleFacts>,
    series: Option<&TitleFacts>,
    local: &Local,
) -> Vec<DeckCard> {
    let _ = (facts, series, local);
    Vec::new()
}

/// The order a start shows `cards` in: shuffled by `seed`, no two of one
/// kind in a row, the episode card first for a series; only the episode
/// card when the start was auto-played.
pub fn order(cards: Vec<DeckCard>, local: &Local, seed: u64) -> Vec<DeckCard> {
    let _ = (local, seed);
    cards
}

/// 1.5 s plus 0.22 s a word of the card's text, 5 to 10 s.
pub fn dwell_ms(words: usize) -> u32 {
    (1500 + 220 * words as u32).clamp(5000, 10_000)
}
