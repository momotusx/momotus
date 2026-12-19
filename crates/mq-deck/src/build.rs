//! A title's facts from Wikidata's Action API, TVmaze and the meta addon
//! (plans/loading-deck-build.md 3): the relay's side, the port of
//! design/loading-ideas/fetch.py.

use mq_http::HttpClient;
use url::Url;

use crate::facts::{DeckId, TitleFacts};

/// Where the build asks. Tests point these at a local fake and set
/// `private_ok`.
#[derive(Debug, Clone)]
pub struct Sources {
    pub wikidata: Url,
    pub tvmaze: Url,
    pub cinemeta: Url,
    pub private_ok: bool,
}

impl Default for Sources {
    fn default() -> Self {
        Self {
            wikidata: Url::parse("https://www.wikidata.org/w/api.php").expect("static url"),
            tvmaze: Url::parse("https://api.tvmaze.com/").expect("static url"),
            cinemeta: Url::parse("https://v3-cinemeta.strem.io/").expect("static url"),
            private_ok: false,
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

/// `id`'s facts. Never fails: a lookup that failed leaves its fields empty
/// and `complete` false.
pub async fn build(http: &HttpClient, sources: &Sources, id: &DeckId) -> TitleFacts {
    let _ = (http, sources, id);
    TitleFacts {
        version: crate::facts::FACTS_VERSION,
        ..Default::default()
    }
}
