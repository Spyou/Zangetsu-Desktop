//! What titles are there, and which source has them (task 16b): the catalogues
//! AniList, MyAnimeList, TMDB and Simkl, and Auto Resolve. Everything here can
//! take a while, so call it from a background thread.

use std::{
    sync::{Mutex, PoisonError},
    time::{Duration, Instant},
};

use base::{http, models::MediaItem, store};
use serde_json::Value;
use sources::Row;

mod anilist;
pub mod anime_links;
pub mod catalogues;
pub mod choices;
pub mod episodes;
pub mod filters;
pub mod finder;
pub mod ids;
mod json;
mod mal;
pub mod matches;
pub mod order;
pub mod place;
mod race;
mod seasons;
mod simkl;
mod tmdb;

pub use seasons::Season;
pub use tmdb::KEY as TMDB_KEY;

/// How long AniList rests after it got too many questions.
const REST: Duration = Duration::from_secs(60);

#[derive(Debug)]
pub enum Error {
    /// The catalogue doesn't have it.
    Nothing,
    /// Asked too often. It works again after this.
    Tired(Duration),
    Wrong(String),
    Web(http::Error),
    Source(sources::Error),
    Store(store::Error),
}

pub type Result<T> = std::result::Result<T, Error>;
pub(crate) type Found = Vec<MediaItem>;

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Nothing => f.write_str("The catalogue doesn't have this title"),
            Self::Tired(rest) => write!(
                f,
                "The catalogue got too many questions. Try again in {} seconds",
                rest.as_secs().max(1)
            ),
            Self::Wrong(reason) => f.write_str(reason),
            Self::Web(error) => error.fmt(f),
            Self::Source(error) => error.fmt(f),
            Self::Store(error) => error.fmt(f),
        }
    }
}

impl std::error::Error for Error {}

impl From<http::Error> for Error {
    fn from(error: http::Error) -> Self {
        Self::Web(error)
    }
}

impl From<sources::Error> for Error {
    fn from(error: sources::Error) -> Self {
        Self::Source(error)
    }
}

impl From<store::Error> for Error {
    fn from(error: store::Error) -> Self {
        Self::Store(error)
    }
}

/// Where the catalogues are. Tests use a made-up website.
#[derive(Clone, Debug)]
pub struct Sites {
    pub anilist: String,
    pub mal: String,
    pub tmdb: String,
    pub tmdb_again: String,
    pub simkl: String,
    pub simkl_lists: String,
    pub anizip: String,
}

impl Default for Sites {
    fn default() -> Self {
        Self {
            anilist: "https://graphql.anilist.co".into(),
            mal: "https://api.myanimelist.net/v2".into(),
            tmdb: "https://api.themoviedb.org/3".into(),
            tmdb_again: "https://api.tmdb.org/3".into(),
            simkl: "https://api.simkl.com".into(),
            simkl_lists: "https://data.simkl.in/discover/trending".into(),
            anizip: "https://api.ani.zip".into(),
        }
    }
}

/// What a catalogue needs for one question.
pub(crate) struct Web<'a> {
    pub http: &'a http::Http,
    pub sites: &'a Sites,
    pub language: choices::Language,
    pub adult: bool,
    pub rest: &'a Mutex<Option<Instant>>,
}

impl Web<'_> {
    pub(crate) fn get(
        &self,
        site: &str,
        path: &str,
        ask: &[(&str, &str)],
        headers: &[(&str, &str)],
    ) -> Result<Value> {
        let mut link = format!("{site}{path}");
        if !ask.is_empty() {
            let ask = url::form_urlencoded::Serializer::new(String::new())
                .extend_pairs(ask)
                .finish();
            link = format!("{link}?{ask}");
        }
        match self.http.get_json(&link, headers) {
            Err(http::Error::Status(404, _)) => Err(Error::Nothing),
            Err(http::Error::Status(429, _)) => Err(Error::Tired(REST)),
            answer => Ok(answer?),
        }
    }

    fn rest(&self) -> std::sync::MutexGuard<'_, Option<Instant>> {
        self.rest.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// More questions while it rests only make it longer.
    pub(crate) fn anilist_may_be_asked(&self) -> Result<()> {
        let since = self.rest().map(|since| since.elapsed());
        match since.and_then(|since| REST.checked_sub(since)) {
            Some(left) if !left.is_zero() => Err(Error::Tired(left)),
            _ => Ok(()),
        }
    }

    pub(crate) fn anilist_is_tired(&self) -> Error {
        *self.rest() = Some(Instant::now());
        Error::Tired(REST)
    }
}

/// The rows that have something. An error only when none of them answered.
pub(crate) fn rows_of<'r>(
    found: impl Iterator<Item = ((&'r str, &'r str), Result<Found>)>,
) -> Result<Vec<Row>> {
    let (mut rows, mut problem) = (Vec::new(), None);
    for ((title, more), found) in found {
        match found {
            Ok(items) if items.is_empty() => {}
            Ok(items) => rows.push(Row {
                title: title.into(),
                items,
                more: Some(more.into()),
            }),
            Err(error) => problem = problem.or(Some(error)),
        }
    }
    match problem {
        Some(problem) if rows.is_empty() => Err(problem),
        _ => Ok(rows),
    }
}
