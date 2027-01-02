//! What a search in a catalogue can ask for.

use serde::{Deserialize, Serialize};

use crate::ids::Kind;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Season {
    Winter,
    Spring,
    Summer,
    Fall,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Format {
    Tv,
    Movie,
    Ova,
    Special,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Status {
    Releasing,
    Finished,
    NotYetReleased,
    Cancelled,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Sort {
    #[default]
    Popularity,
    Score,
    Trending,
    Newest,
    Title,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Filters {
    pub genres: Vec<String>,
    pub tags: Vec<String>,
    pub year: Option<i64>,
    pub season: Option<Season>,
    pub format: Option<Format>,
    pub status: Option<Status>,
    pub sort: Sort,
    /// Of 100.
    pub min_score: Option<i64>,
    pub adult: bool,
}

impl Filters {
    /// Whether it asks for more than a name.
    pub fn narrow(&self) -> bool {
        *self
            != Self {
                adult: self.adult,
                ..Self::default()
            }
    }
}

/// Only for adults, so it is only offered to them.
pub const ADULT_GENRE: &str = "Hentai";

const ANIME_GENRES: [&str; 18] = [
    "Action",
    "Adventure",
    "Comedy",
    "Drama",
    "Ecchi",
    "Fantasy",
    "Horror",
    "Mahou Shoujo",
    "Mecha",
    "Music",
    "Mystery",
    "Psychological",
    "Romance",
    "Sci-Fi",
    "Slice of Life",
    "Sports",
    "Supernatural",
    "Thriller",
];

/// TMDB's numbers for films and for series. Series have fewer genres.
pub(crate) const FILM_GENRES: [(&str, Option<i64>, Option<i64>); 18] = [
    ("Action", Some(28), Some(10759)),
    ("Adventure", Some(12), Some(10759)),
    ("Animation", Some(16), Some(16)),
    ("Comedy", Some(35), Some(35)),
    ("Crime", Some(80), Some(80)),
    ("Documentary", Some(99), Some(99)),
    ("Drama", Some(18), Some(18)),
    ("Family", Some(10751), Some(10751)),
    ("Fantasy", Some(14), Some(10765)),
    ("History", Some(36), Some(36)),
    ("Horror", Some(27), None),
    ("Music", Some(10402), None),
    ("Mystery", Some(9648), Some(9648)),
    ("Romance", Some(10749), None),
    ("Science Fiction", Some(878), Some(10765)),
    ("Thriller", Some(53), None),
    ("War", Some(10752), Some(10768)),
    ("Western", Some(37), Some(37)),
];

/// `live` is AniList's own list, when it is known.
pub fn genres(kind: Kind, live: &[String], adult: bool) -> Vec<String> {
    if kind.is_film() {
        return FILM_GENRES
            .iter()
            .map(|(name, ..)| (*name).into())
            .collect();
    }
    let mut genres: Vec<String> = if live.is_empty() {
        ANIME_GENRES.iter().map(|name| (*name).into()).collect()
    } else {
        live.to_vec()
    };
    genres.retain(|genre| genre != ADULT_GENRE);
    if adult {
        genres.push(ADULT_GENRE.into());
    }
    genres.sort();
    genres
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn offers_genres() {
        assert!(
            !genres(Kind::Anime, &[ADULT_GENRE.into(), "Action".into()], false)
                .contains(&ADULT_GENRE.to_owned())
        );
        let all = genres(Kind::Manga, &[], true);
        assert!(all.is_sorted() && all.contains(&ADULT_GENRE.to_owned()));
        assert!(!genres(Kind::Tv, &[], true).contains(&ADULT_GENRE.to_owned()));
        let adult = Filters {
            adult: true,
            ..Filters::default()
        };
        assert!(!adult.narrow());
        let sorted = Filters {
            sort: Sort::Score,
            ..Filters::default()
        };
        assert!(sorted.narrow());
    }
}
