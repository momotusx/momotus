//! The loading deck's device side (plans/loading-deck-build.md 5): the
//! relay's facts for a title, kept a day; what the device knows that the
//! relay does not; and the rotation's order. The playback view's task
//! drives it (`views/playback.rs`, `deck`).
//!
//! The relay is asked only when a title starts, at the address the app gave
//! in `reportContext`; never with the setting off or for a kids profile.
//! What the library holds never leaves the device: the director's films are
//! matched here.

use crate::Core;
use crate::trakt::lookups::{Got, Held, Kept};
use crate::views::playback::PlayTarget;
use mq_deck::card::Local;
use mq_deck::facts::Role;
use mq_deck::{DeckCard, DeckId, DeckView, TitleFacts};
use mq_http::{HttpError, RequestOptions};
use mq_rt::Instant;
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// Cards in place of [`mq_deck::card::cards`] (tests).
pub type DeckCards =
    Arc<dyn Fn(Option<&TitleFacts>, Option<&TitleFacts>, &Local) -> Vec<DeckCard> + Send + Sync>;

/// The facts asked of the relay, by deck id: kept a day, a failure rests
/// the title a minute (as the title page's lookups).
#[derive(Default)]
pub(crate) struct Deck {
    facts: Mutex<Kept<Arc<TitleFacts>>>,
    cards: Mutex<Option<DeckCards>>,
}

/// The longest a 503 or 429 from the relay is waited out before asking
/// again (the relay says 5 or 10 s, a budget 60).
const RETRY_AT_MOST: Duration = Duration::from_secs(60);

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

impl Core {
    /// Tests: compose the deck's cards with `cards` (`None`: the real ones).
    #[doc(hidden)]
    pub fn set_deck_cards(&self, cards: Option<DeckCards>) {
        *lock(&self.deck().cards) = cards;
    }

    pub(crate) fn deck_cards(
        &self,
        facts: Option<&TitleFacts>,
        series: Option<&TitleFacts>,
        local: &Local,
    ) -> Vec<DeckCard> {
        let cards = lock(&self.deck().cards).clone();
        match cards {
            Some(cards) => cards(facts, series, local),
            None => mq_deck::card::cards(facts, series, local),
        }
    }

    /// Whether this profile gets a deck: the setting on, not a kids profile.
    pub(crate) fn deck_on(&self) -> bool {
        !self.policy().kids() && self.prefs().deck_while_loading
    }

    /// The relay's facts for `id`. `None` in Incognito, with no relay named, after a
    /// failure (the title rests a minute) or while it rests. A 503 or 429 is
    /// asked again after its `Retry-After`, for as long as the caller waits:
    /// the playback's deck drops this future when the start ends.
    pub(crate) async fn deck_facts(&self, id: &DeckId) -> Option<Arc<TitleFacts>> {
        // Incognito asks no one about what it plays, as its reports send nothing.
        if self.incognito() {
            return None;
        }
        let server = crate::reports::relay_address()?;
        let key = id.to_string();
        match lock(&self.deck().facts).held(&key, Instant::now()) {
            Held::Answer(facts) => return Some(facts),
            Held::Resting => return None,
            Held::Nothing => {}
        }
        let url = format!("{}/v1/deck/{key}", server.trim_end_matches('/'));
        let allow_private = url::Url::parse(&server)
            .ok()
            .and_then(|u| u.host_str().map(mq_http::is_private_host))
            .unwrap_or(false);
        let options = RequestOptions {
            timeout: Duration::from_secs(30),
            max_bytes: 256 * 1024,
            allow_private,
            ..Default::default()
        };
        loop {
            let got = match self.http().get_json::<TitleFacts>(&url, &options).await {
                Ok(facts) => Got::Answer(Arc::new(facts)),
                Err(HttpError::Status {
                    status: 503 | 429,
                    retry_after,
                    ..
                }) => {
                    let wait = retry_after.unwrap_or(Duration::from_secs(10));
                    mq_rt::sleep(wait.min(RETRY_AT_MOST)).await;
                    continue;
                }
                Err(_) => Got::Rest,
            };
            let facts = match &got {
                Got::Answer(facts) => Some(facts.clone()),
                Got::Rest => None,
            };
            lock(&self.deck().facts).put(key, got, Instant::now());
            return facts;
        }
    }

    /// What the device knows of `target` for its cards: the name, year and
    /// kind, the meta addon's genres, IMDb rating and episode, and the title
    /// page's TMDB and Trakt scores when it already has them. The view adds
    /// its form, the stream's quality and the director's films.
    pub(crate) async fn deck_local(&self, target: &PlayTarget) -> Local {
        let series = target.season.is_some() || target.kind == "series";
        let mut local = Local {
            name: target.name.clone().unwrap_or_default(),
            series,
            ..Local::default()
        };
        if let Ok((meta, _)) = self.fetch_meta(&target.kind, &target.item_id).await {
            let p = &meta.preview;
            if local.name.is_empty() {
                local.name = p.name.clone();
            }
            local.year = p
                .release_info
                .as_deref()
                .and_then(|r| r.get(..4)?.parse().ok());
            local.genres = p
                .links
                .iter()
                .filter(|l| l.category.eq_ignore_ascii_case("Genres"))
                .map(|l| l.name.clone())
                .collect();
            local.imdb_rating = crate::views::home::imdb_rating(p);
            local.episode = target.season.zip(target.episode).map(|(s, e)| {
                let title = meta
                    .videos
                    .iter()
                    .find(|v| v.id == target.video_id)
                    .map(|v| v.title.clone())
                    .unwrap_or_default();
                (s, e, title)
            });
        }
        let percent = |(score, votes): (f64, u64)| {
            (
                (score * 10.0).round() as u32,
                votes.min(u64::from(u32::MAX)) as u32,
            )
        };
        let (tmdb, trakt) = self.scores_held(&target.kind, &target.item_id);
        local.tmdb = tmdb.map(percent);
        local.trakt = trakt.map(percent);
        local
    }

    /// The names of the library's watched films by this title's director,
    /// in the order the facts list the director's films: the match runs
    /// here, on the device.
    pub(crate) fn watched_by_director(
        &self,
        facts: &[Option<Arc<TitleFacts>>],
        this: &str,
    ) -> Vec<String> {
        let Some(films) = facts.iter().flatten().find_map(|f| {
            f.crew
                .iter()
                .find(|c| c.role == Role::Director && !c.filmography.is_empty())
                .map(|c| &c.filmography)
        }) else {
            return Vec::new();
        };
        let ids: Vec<&str> = films
            .iter()
            .map(String::as_str)
            .filter(|id| *id != this)
            .collect();
        let library = self.library();
        let watched = library
            .watched_among(self.profile(), &ids)
            .unwrap_or_default();
        let ids: Vec<&str> = ids.into_iter().filter(|id| watched.contains(*id)).collect();
        let names = library.item_names(self.profile(), &ids).unwrap_or_default();
        ids.iter()
            .filter_map(|id| names.get(*id).cloned())
            .collect()
    }
}

/// The deck rows a start asks for: the title's own (a film, or the
/// episode), and the series' for an episode. Only IMDb ids have facts.
pub(crate) fn deck_ids(target: &PlayTarget) -> Vec<DeckId> {
    let own = match (target.season, target.episode) {
        (Some(s), Some(e)) => format!("{}:{s}:{e}", target.item_id),
        _ => target.item_id.clone(),
    };
    let series = (own != target.item_id).then(|| target.item_id.clone());
    [Some(own), series]
        .into_iter()
        .flatten()
        .filter_map(|id| DeckId::parse(&id))
        .collect()
}

/// The release name's resolution ("1080p"), when it says one.
pub(crate) fn quality(stream: &mq_streams::ParsedStream) -> Option<String> {
    let value = serde_json::to_value(stream.release.resolution).ok()?;
    value
        .as_str()
        .filter(|q| q.ends_with('p'))
        .map(str::to_owned)
}

/// Which cards a start has shown, in order (plans/loading-deck-build.md 1):
/// each card once, in the order given; when every one has been shown a film
/// keeps its last card and a series goes back to its episode card, held
/// (no time bar). Cards are known by kind and eyebrow, so a card composed
/// again with more facts is still the one shown.
// ponytail: matched by (kind, eyebrow); give cards an id if two of one
// kind ever share an eyebrow.
#[derive(Default)]
pub(crate) struct Rotation {
    shown: Vec<(String, String)>,
}

fn key(card: &DeckCard) -> (String, String) {
    // The episode card's eyebrow gains "of 7" when the series' facts come: still the one card.
    let eyebrow = if card.kind == "episode" {
        ""
    } else {
        &card.eyebrow
    };
    (card.kind.clone(), eyebrow.to_owned())
}

impl Rotation {
    /// The card to show next of `cards` (this start's order).
    pub(crate) fn next(&mut self, cards: &[DeckCard], series: bool) -> Option<DeckView> {
        let count = cards.len().max(self.shown.len()) as u32;
        let episode = cards.iter().find(|c| c.kind == "episode");
        let pending: Vec<&DeckCard> = cards
            .iter()
            .filter(|c| !self.shown.contains(&key(c)))
            .collect();
        if let Some(card) = pending.first() {
            let index = self.shown.len() as u32;
            self.shown.push(key(card));
            let back = series && card.kind != "episode" && episode.is_some();
            return Some(DeckView {
                card: (*card).clone(),
                index,
                count: count.max(index + 1),
                hold: pending.len() == 1 && !back,
            });
        }
        let held = match episode.filter(|_| series) {
            Some(episode) => episode,
            None => {
                let last = self.shown.last()?;
                cards.iter().find(|c| key(c) == *last).or(cards.last())?
            }
        };
        let index = self.shown.iter().position(|k| *k == key(held)).unwrap_or(0) as u32;
        Some(DeckView {
            card: held.clone(),
            index,
            count,
            hold: true,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn card(kind: &str) -> DeckCard {
        DeckCard {
            kind: kind.into(),
            eyebrow: kind.into(),
            dwell_ms: 5000,
            ..DeckCard::default()
        }
    }

    fn shown(
        r: &mut Rotation,
        cards: &[DeckCard],
        series: bool,
        n: usize,
    ) -> Vec<(String, u32, bool)> {
        (0..n)
            .map(|_| {
                let v = r.next(cards, series).unwrap();
                (v.card.kind, v.index, v.hold)
            })
            .collect()
    }

    #[test]
    fn a_film_keeps_its_last_card_held() {
        let cards = [card("tech"), card("crew"), card("where")];
        let views = shown(&mut Rotation::default(), &cards, false, 5);
        let want = [
            ("tech", 0, false),
            ("crew", 1, false),
            ("where", 2, true),
            ("where", 2, true),
            ("where", 2, true),
        ];
        assert_eq!(views, want.map(|(k, i, h)| (k.to_owned(), i, h)));
    }

    #[test]
    fn a_series_goes_back_to_its_episode_card() {
        let cards = [card("episode"), card("crew"), card("series")];
        let views = shown(&mut Rotation::default(), &cards, true, 5);
        let want = [
            ("episode", 0, false),
            ("crew", 1, false),
            ("series", 2, false),
            ("episode", 0, true),
            ("episode", 0, true),
        ];
        assert_eq!(views, want.map(|(k, i, h)| (k.to_owned(), i, h)));
    }

    #[test]
    fn the_episode_card_alone_is_held_at_once() {
        let views = shown(&mut Rotation::default(), &[card("episode")], true, 2);
        assert_eq!(
            views,
            [
                ("episode".to_owned(), 0, true),
                ("episode".to_owned(), 0, true)
            ]
        );
    }

    #[test]
    fn the_episode_card_with_its_count_is_still_the_one_shown() {
        let mut r = Rotation::default();
        let mut episode = card("episode");
        episode.eyebrow = "Season 1, episode 1".into();
        assert_eq!(
            shown(&mut r, &[episode.clone(), card("crew")], true, 1),
            [("episode".to_owned(), 0, false)]
        );
        // The series' facts came: the eyebrow gains the season's count.
        episode.eyebrow = "Season 1, episode 1 of 7".into();
        let views = shown(&mut r, &[episode, card("crew")], true, 2);
        let want = [("crew", 1, false), ("episode", 0, true)];
        assert_eq!(views, want.map(|(k, i, h)| (k.to_owned(), i, h)));
    }

    #[test]
    fn cards_that_come_later_join_without_repeats() {
        let mut r = Rotation::default();
        let first = [card("tech")];
        assert_eq!(
            shown(&mut r, &first, false, 1),
            [("tech".to_owned(), 0, true)]
        );
        // Facts came: the deck composed again, in a new order.
        let more = [card("crew"), card("tech"), card("where")];
        let views = shown(&mut r, &more, false, 3);
        let want = [("crew", 1, false), ("where", 2, true), ("where", 2, true)];
        assert_eq!(views, want.map(|(k, i, h)| (k.to_owned(), i, h)));
    }

    #[test]
    fn rows_asked_for_a_film_and_an_episode() {
        let film = PlayTarget {
            kind: "movie".into(),
            item_id: "tt0083658".into(),
            video_id: "tt0083658".into(),
            ..PlayTarget::default()
        };
        assert_eq!(deck_ids(&film), [DeckId::parse("tt0083658").unwrap()]);
        let episode = PlayTarget {
            kind: "series".into(),
            item_id: "tt0903747".into(),
            video_id: "tt0903747:1:1".into(),
            season: Some(1),
            episode: Some(1),
            ..PlayTarget::default()
        };
        let ids: Vec<String> = deck_ids(&episode).iter().map(ToString::to_string).collect();
        assert_eq!(ids, ["tt0903747:1:1", "tt0903747"]);
        let other = PlayTarget {
            item_id: "kitsu:1".into(),
            ..film
        };
        assert!(deck_ids(&other).is_empty());
    }
}
