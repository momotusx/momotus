//! The loading deck (plans/loading-deck-build.md): fact cards shown while a
//! title starts.
//!
//! - [`facts`]: what the relay knows about a title, versioned, tolerant of
//!   fields the other side does not know yet (relay and core deploy apart).
//! - [`card`]: the wire shape the apps draw, and [`card::cards`], which turns
//!   facts plus what the device knows into the cards for one form.
//! - `build` (feature `fetch`, the relay only): facts from Wikidata's Action
//!   API, TVmaze and the meta addon.

#[cfg(feature = "fetch")]
pub mod build;
pub mod card;
pub mod facts;
pub mod land;

pub use card::{DeckCard, DeckForm, DeckView};
pub use facts::{DeckId, FACTS_VERSION, TitleFacts};
