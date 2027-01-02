//! A title of a catalogue has an address of its own, whatever source plays it.
//! These are the phones' addresses, so lists and history fit together.

use base::models::MediaType;
use serde::{Deserialize, Serialize};

/// The source that My List and history name for titles of a catalogue.
pub const SOURCE: &str = "zm";
const START: &str = "zm://";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Anime,
    Movie,
    Tv,
    Manga,
    Novel,
}

impl Kind {
    pub const ALL: [Self; 5] = [Self::Anime, Self::Movie, Self::Tv, Self::Manga, Self::Novel];

    pub fn name(self) -> &'static str {
        match self {
            Self::Anime => "anime",
            Self::Movie => "movie",
            Self::Tv => "tv",
            Self::Manga => "manga",
            Self::Novel => "novel",
        }
    }

    /// The source list that is for it: films, series and anime share one.
    pub fn bucket(self) -> &'static str {
        match self {
            Self::Manga => "manga",
            Self::Novel => "novel",
            _ => "video",
        }
    }

    pub fn media(self) -> MediaType {
        match self {
            Self::Anime => MediaType::Anime,
            Self::Movie | Self::Tv => MediaType::Movie,
            Self::Manga => MediaType::Manga,
            Self::Novel => MediaType::Novel,
        }
    }

    pub fn is_reading(self) -> bool {
        matches!(self, Self::Manga | Self::Novel)
    }

    /// From TMDB or Simkl, and not from AniList or MyAnimeList.
    pub fn is_film(self) -> bool {
        matches!(self, Self::Movie | Self::Tv)
    }
}

/// A title, such as `mal:5`, `al:5` or `tmdb:5`.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Show {
    pub kind: Kind,
    pub id: String,
}

impl Show {
    pub fn new(kind: Kind, id: impl Into<String>) -> Self {
        Self {
            kind,
            id: id.into(),
        }
    }

    pub fn key(&self) -> String {
        format!("{}:{}", self.kind.name(), self.id)
    }

    pub fn url(&self) -> String {
        format!("{START}{}/{}", self.kind.name(), self.id)
    }

    pub fn episode_url(&self, number: i64) -> String {
        format!("{}/ep/{number}", self.url())
    }

    /// The number of the title on a website: "mal", "al" or "tmdb".
    pub fn number(&self, website: &str) -> Option<i64> {
        let rest = self.id.strip_prefix(website)?.strip_prefix(':')?;
        rest.parse().ok().filter(|number| *number > 0)
    }

    /// Also from the address of an episode.
    pub fn from_url(url: &str) -> Option<Self> {
        let mut parts = url.strip_prefix(START)?.split('/');
        let kind = parts.next()?;
        let kind = Kind::ALL.into_iter().find(|one| one.name() == kind)?;
        let id = parts.next().filter(|id| !id.is_empty())?;
        Some(Self::new(kind, id))
    }

    /// From [`Self::key`].
    pub fn from_key(key: &str) -> Option<Self> {
        let (kind, id) = key.split_once(':')?;
        let kind = Kind::ALL.into_iter().find(|one| one.name() == kind)?;
        (!id.is_empty()).then(|| Self::new(kind, id))
    }

    pub fn from_episode_url(url: &str) -> Option<(Self, i64)> {
        let show = Self::from_url(url)?;
        let number = url.strip_prefix(&show.url())?.strip_prefix("/ep/")?;
        Some((show, number.parse().ok()?))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses_go_both_ways() {
        let show = Show::new(Kind::Anime, "mal:5");
        assert_eq!(show.url(), "zm://anime/mal:5");
        assert_eq!(show.key(), "anime:mal:5");
        assert_eq!(Show::from_url(&show.url()), Some(show.clone()));
        assert_eq!(Show::from_key(&show.key()), Some(show.clone()));
        let episode = show.episode_url(12);
        assert_eq!(Show::from_url(&episode), Some(show.clone()));
        assert_eq!(Show::from_episode_url(&episode), Some((show.clone(), 12)));
        assert_eq!(Show::from_episode_url(&show.url()), None);
        assert_eq!(Show::from_url("https://a.test/anime/5"), None);
        assert_eq!(Show::from_url("zm://other/5"), None);
        assert_eq!((show.number("mal"), show.number("al")), (Some(5), None));
    }
}
