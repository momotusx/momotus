//! What the relay knows about one title (plans/loading-deck-build.md 3).
//!
//! Every struct takes `#[serde(default)]` and ignores fields it does not
//! know: the relay and the core deploy at different times, so either side may
//! be a version ahead. A field that is missing means "no data", and the card
//! that needs it is skipped.

use serde::{Deserialize, Serialize};

/// Bumped when a build would give different facts for the same title (a new
/// field filled, a rule changed): the relay rebuilds rows of an older
/// version.
pub const FACTS_VERSION: u32 = 1;

/// A title the deck is asked for: a film or series (`tt0083658`) or one
/// episode (`tt0903747:1:1`).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct DeckId {
    pub imdb: String,
    pub episode: Option<(u32, u32)>,
}

impl DeckId {
    /// `tt` and 7 to 9 digits, optionally `:season:episode` (1 to 3 and 1 to
    /// 4 digits); anything else is refused.
    pub fn parse(id: &str) -> Option<DeckId> {
        let mut parts = id.split(':');
        let imdb = parts.next()?;
        let digits = imdb.strip_prefix("tt")?;
        if !(7..=9).contains(&digits.len()) || !digits.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        let num = |s: Option<&str>, max: usize| -> Option<u32> {
            let s = s?;
            (!s.is_empty() && s.len() <= max && s.bytes().all(|b| b.is_ascii_digit()))
                .then(|| s.parse().ok())
                .flatten()
        };
        let episode = match (parts.next(), parts.next(), parts.next()) {
            (None, _, _) => None,
            (Some(s), Some(e), None) => Some((num(Some(s), 3)?, num(Some(e), 4)?)),
            _ => return None,
        };
        Some(DeckId {
            imdb: imdb.to_owned(),
            episode,
        })
    }

    /// The series' own id for an episode, else itself.
    pub fn series(&self) -> DeckId {
        DeckId {
            imdb: self.imdb.clone(),
            episode: None,
        }
    }
}

impl std::fmt::Display for DeckId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.episode {
            Some((s, e)) => write!(f, "{}:{s}:{e}", self.imdb),
            None => f.write_str(&self.imdb),
        }
    }
}

/// One title's facts. For an episode id only `episode` (and its `reception`)
/// is filled; the series facts come from the series' own row.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TitleFacts {
    pub version: u32,
    /// False when a lookup failed part way (a run of 429s, a size cap): the
    /// cards that needed it are missing, and the relay keeps the row a day.
    pub complete: bool,
    /// The title's name and first release year (the meta addon).
    pub name: String,
    pub year: Option<i32>,
    /// Aspect ratio as Wikidata labels it ("2.35:1").
    pub ratio: Option<String>,
    /// Wikidata genre labels ("neo-noir", "cyberpunk").
    pub genres: Vec<String>,
    pub crew: Vec<CrewMember>,
    pub music: Option<Composer>,
    pub place: Option<Places>,
    pub page: Option<Source>,
    pub career: Option<Career>,
    pub follows: Option<Follows>,
    pub reception: Reception,
    pub series: Option<SeriesFacts>,
    pub episode: Option<EpisodeFacts>,
}

/// A film or series by name and year, ranked by Wikipedia sitelinks (a free
/// stand-in for how well known it is).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Work {
    pub title: String,
    pub year: i32,
    pub sitelinks: u32,
}

/// An award or nomination: its label ("BAFTA Award for Best
/// Cinematography"), year, and the people it names.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Award {
    pub award: String,
    pub year: Option<i32>,
    pub who: Vec<String>,
}

/// The award a person is best known for, for a work that may not be this one.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TopAward {
    pub award: String,
    pub year: Option<i32>,
    pub work: String,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Role {
    #[default]
    Director,
    Screenplay,
    Cinematography,
    Editor,
    ProductionDesign,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CrewMember {
    pub role: Role,
    /// All the people in the role, joined by the card ("Hampton Fancher and
    /// David Peoples").
    pub names: Vec<String>,
    /// Their best-known other films in the role, released, not shorts, not in
    /// this title's series; three at most.
    pub other: Vec<Work>,
    /// Awards and nominations for this title naming them.
    pub won: Vec<Award>,
    pub nominated: Vec<Award>,
    /// Director only: every released feature they directed, as IMDb ids, for
    /// the device's own history match (nothing about the library leaves it).
    pub filmography: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Composer {
    pub name: String,
    pub other: Vec<Work>,
    pub won: Vec<Award>,
    pub nominated: Vec<Award>,
    pub top: Option<TopAward>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Spot {
    pub name: String,
    pub lat: f64,
    pub lon: f64,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Release {
    /// A full date, `YYYY-MM-DD`.
    pub date: String,
    pub country: String,
    pub lat: f64,
    pub lon: f64,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Places {
    pub filming: Vec<Spot>,
    /// Countries of origin.
    pub countries: Vec<String>,
    /// Releases with full dates, one per country, in date order.
    pub releases: Vec<Release>,
}

/// What the title is based on, when that is a written work.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Source {
    pub title: String,
    pub author: Option<String>,
    pub year: Option<i32>,
    /// Its kind as Wikidata labels it ("novel", "short story").
    pub kind: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Career {
    /// The one director's name and two earlier well-known films (no count).
    pub director: Option<DirectorBefore>,
    pub lead: Option<Lead>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DirectorBefore {
    pub name: String,
    pub before: Vec<Work>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Lead {
    pub name: String,
    /// Age at the first full-date release.
    pub age: u32,
    /// Their latest film before this one, at most four years before.
    pub prev: Option<Work>,
}

/// The title this one follows, released in an earlier year.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Follows {
    pub title: String,
    pub year: i32,
    /// It has a predecessor of its own.
    pub more_before: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Score {
    /// "Rotten Tomatoes", "Metacritic", "TVmaze".
    pub source: String,
    /// As the source writes it: "89%", "84/100", "8.2/10".
    pub value: String,
    /// Reviews or votes behind it.
    pub count: Option<u32>,
    /// The date Wikidata gives for it, `YYYY-MM-DD` or `YYYY-MM`.
    pub date: Option<String>,
    /// What it rates when that is not the title itself: "series", "episode".
    pub of: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Reception {
    /// Critic and open scores only (Rotten Tomatoes and Metacritic from
    /// Wikidata, TVmaze); TMDB, Trakt and IMDb come from the device.
    pub scores: Vec<Score>,
    pub wins: Vec<Award>,
    /// Academy Award nominations only (Wikidata's lists are partial, so no
    /// total is ever shown).
    pub academy_nominations: u32,
    /// Budget in US dollars.
    pub budget_usd: Option<u64>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SeriesFacts {
    pub creators: Vec<String>,
    pub composers: Vec<String>,
    pub filming: Vec<Spot>,
    /// Episodes per season, from TVmaze's episode list (index 0 is season 1).
    pub season_episodes: Vec<u32>,
    /// The first and last air dates of the episodes, `YYYY-MM-DD`.
    pub first_aired: Option<String>,
    pub last_aired: Option<String>,
    pub network: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct EpisodeFacts {
    pub season: u32,
    pub number: u32,
    pub title: String,
    /// `YYYY-MM-DD`.
    pub aired: Option<String>,
    pub network: Option<String>,
    pub directors: Vec<String>,
    pub writers: Vec<String>,
    pub cinematographers: Vec<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_parse_strictly() {
        assert_eq!(DeckId::parse("tt0083658").unwrap().to_string(), "tt0083658");
        assert_eq!(
            DeckId::parse("tt0903747:1:1").unwrap().episode,
            Some((1, 1))
        );
        assert_eq!(
            DeckId::parse("tt0903747:1:1").unwrap().series().to_string(),
            "tt0903747"
        );
        for bad in [
            "",
            "tt12",
            "tt1234567890",
            "nm0000148",
            "tt0903747:1",
            "tt0903747:1:1:1",
            "tt0903747:a:1",
            "tt0903747:1234:1",
            "tt0903747::1",
        ] {
            assert!(DeckId::parse(bad).is_none(), "{bad}");
        }
    }

    #[test]
    fn unknown_and_missing_fields_are_fine() {
        let f: TitleFacts = serde_json::from_str(r#"{"version":9,"name":"X","future":{"a":1},"reception":{"scores":[{"source":"Y","value":"1/10","extra":true}]}}"#).unwrap();
        assert_eq!(f.name, "X");
        assert!(f.crew.is_empty() && f.ratio.is_none());
        assert_eq!(f.reception.scores[0].source, "Y");
    }
}
