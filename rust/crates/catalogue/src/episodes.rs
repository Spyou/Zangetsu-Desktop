//! Names, pictures and dates of episodes, and which TMDB season an anime is.

use std::{collections::BTreeMap, time::Duration};

use base::{answers::Answers, models::Episode};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{
    Result, Web,
    ids::{Kind, Show},
    json::{each, text, whole},
    tmdb,
};

/// New episodes get their names late.
const FRESH: Duration = Duration::from_secs(20 * 60 * 60);

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct About {
    pub title: Option<String>,
    pub overview: Option<String>,
    pub image: Option<String>,
    pub rating: Option<f64>,
    pub minutes: Option<i64>,
    pub date: Option<String>,
    /// Where TMDB has it.
    pub season: Option<i64>,
    pub number: Option<i64>,
}

/// What AniZip knows about an anime.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Anime {
    pub tmdb: Option<i64>,
    pub is_film: bool,
    /// By their number inside this entry.
    pub episodes: BTreeMap<i64, About>,
}

impl Anime {
    /// The first season that one of its episodes is in.
    pub fn season(&self) -> Option<i64> {
        let seasons = self.episodes.values().filter_map(|one| one.season);
        seasons.filter(|season| *season > 0).min()
    }
}

fn number(value: &Value) -> Option<f64> {
    let number = value.as_f64().or_else(|| value.as_str()?.parse().ok());
    number.filter(|number| *number > 0.)
}

fn read_anime(answer: &Value) -> Anime {
    let mappings = &answer["mappings"];
    let kind = text(&mappings["type"]).or_else(|| text(&answer["type"]));
    let episodes = answer["episodes"].as_object().into_iter().flatten();
    Anime {
        tmdb: whole(&mappings["themoviedb_id"]).filter(|id| *id > 0),
        is_film: kind.is_some_and(|kind| kind.eq_ignore_ascii_case("movie")),
        // Extras are called `S1` and so on.
        episodes: episodes
            .filter_map(|(key, one)| {
                let title = &one["title"];
                let names = [&title["en"], &title["x-jat"], &title["ja"], title];
                let about = About {
                    title: names.into_iter().find_map(text),
                    overview: text(&one["overview"]).or_else(|| text(&one["summary"])),
                    image: text(&one["image"]),
                    rating: number(&one["rating"]),
                    minutes: whole(&one["runtime"]).or_else(|| whole(&one["length"])),
                    date: text(&one["airDate"]).or_else(|| text(&one["airdate"])),
                    season: whole(&one["seasonNumber"]),
                    number: whole(&one["episodeNumber"]),
                };
                Some((key.parse().ok()?, about))
            })
            .collect(),
    }
}

/// From the last day, or asked now. An old answer is better than none.
fn kept<T: Serialize + serde::de::DeserializeOwned>(
    answers: Answers<'_>,
    key: &str,
    ask: impl FnOnce() -> Result<T>,
) -> Result<T> {
    let old = answers.get::<T>(key);
    if let Some((old, age)) = old {
        if age < FRESH {
            return Ok(old);
        }
        return Ok(match ask() {
            Ok(new) => {
                answers.put(key, &new)?;
                new
            }
            Err(_) => old,
        });
    }
    let new = ask()?;
    answers.put(key, &new)?;
    Ok(new)
}

/// By the number of MyAnimeList, or else of AniList.
pub(crate) fn anime(web: &Web<'_>, answers: Answers<'_>, show: &Show) -> Result<Anime> {
    let (name, id) = match (show.number("mal"), show.number("al")) {
        (Some(id), _) => ("mal_id", id),
        (None, Some(id)) => ("anilist_id", id),
        _ => return Err(crate::Error::Nothing),
    };
    kept(answers, &format!("episodes.{}", show.id), || {
        let answer = web.get(
            &web.sites.anizip,
            "/mappings",
            &[(name, &id.to_string())],
            &[],
        )?;
        Ok(read_anime(&answer))
    })
}

/// One season from TMDB, by the number inside the season.
pub(crate) fn season(
    web: &Web<'_>,
    answers: Answers<'_>,
    id: i64,
    season: i64,
) -> Result<BTreeMap<i64, About>> {
    kept(answers, &format!("episodes.tmdb:{id}:{season}"), || {
        let answer = tmdb::get(web, &format!("/tv/{id}/season/{season}"), &[])?;
        let episodes = each(&answer["episodes"], |one| {
            let place = whole(&one["episode_number"])?;
            let about = About {
                title: text(&one["name"]),
                overview: text(&one["overview"]),
                image: tmdb::picture(&one["still_path"], "w300"),
                rating: number(&one["vote_average"]),
                minutes: whole(&one["runtime"]).filter(|minutes| *minutes > 0),
                date: text(&one["air_date"]),
                season: Some(season),
                number: Some(place),
            };
            Some((place, about))
        });
        Ok(episodes.into_iter().collect())
    })
}

/// What a source says itself stays.
fn fill(episode: &mut Episode, about: &About) {
    let take = |old: &mut Option<String>, new: &Option<String>| {
        if old.as_deref().is_none_or(str::is_empty) {
            old.clone_from(new);
        }
    };
    take(&mut episode.description, &about.overview);
    take(&mut episode.meta_title, &about.title);
    take(&mut episode.thumbnail, &about.image);
    take(&mut episode.date, &about.date);
    episode.rating = episode.rating.or(about.rating);
    episode.runtime_minutes = episode.runtime_minutes.or(about.minutes);
}

/// Fills in what a list of episodes lacks. They need their catalogue numbers.
pub(crate) fn describe(web: &Web<'_>, answers: Answers<'_>, show: &Show, list: &mut [Episode]) {
    let whole = |episode: &Episode| {
        let number = episode.number.filter(|number| number.fract() == 0.)?;
        Some(number as i64)
    };
    match show.kind {
        Kind::Anime => {
            let Ok(mut known) = anime(web, answers, show) else {
                return;
            };
            add_pictures(web, answers, &mut known);
            for episode in list {
                if let Some(about) = whole(episode).and_then(|one| known.episodes.get(&one)) {
                    fill(episode, about);
                }
            }
        }
        Kind::Tv => {
            let Some(id) = show.number("tmdb") else {
                return;
            };
            let mut before = 0;
            let mut seasons: Vec<i64> = list.iter().filter_map(|one| one.season).collect();
            seasons.dedup();
            let found: Vec<_> = std::thread::scope(|scope| {
                let asked: Vec<_> = seasons
                    .iter()
                    .map(|number| scope.spawn(move || season(web, answers, id, *number)))
                    .collect();
                let asked = asked.into_iter().map(|one| one.join().ok()?.ok());
                asked.collect()
            });
            for (number, found) in seasons.into_iter().zip(found) {
                let of_season = list.iter_mut().filter(|one| one.season == Some(number));
                let mut last = before;
                for episode in of_season {
                    let Some(flat) = whole(episode) else { continue };
                    last = last.max(flat);
                    let found = found.as_ref().and_then(|found| found.get(&(flat - before)));
                    if let Some(about) = found {
                        fill(episode, about);
                    }
                }
                before = last;
            }
        }
        _ => {}
    }
}

/// TMDB has pictures of many episodes that have none here.
fn add_pictures(web: &Web<'_>, answers: Answers<'_>, anime: &mut Anime) {
    let Some(id) = anime.tmdb.filter(|_| !anime.is_film) else {
        return;
    };
    let mut seasons: BTreeMap<i64, Option<BTreeMap<i64, About>>> = BTreeMap::new();
    for about in anime.episodes.values_mut() {
        let (None, Some(number), Some(place)) = (&about.image, about.season, about.number) else {
            continue;
        };
        let known = seasons
            .entry(number)
            .or_insert_with(|| season(web, answers, id, number).ok());
        let found = known.as_ref().and_then(|season| season.get(&place));
        about.image = found.and_then(|found| found.image.clone());
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn reads_an_anime() {
        let anime = read_anime(&json!({
            "mappings": { "themoviedb_id": "37854", "type": "TV" },
            "episodes": {
                "1": { "title": { "ja": "J", "en": "E" }, "seasonNumber": 2, "episodeNumber": 5,
                       "rating": "7.5", "runtime": 24, "airdate": "2020-01-01" },
                "S1": { "title": { "en": "Extra" } },
            },
        }));
        assert_eq!((anime.tmdb, anime.season()), (Some(37854), Some(2)));
        assert_eq!(anime.episodes.len(), 1);
        let one = &anime.episodes[&1];
        assert_eq!(one.title.as_deref(), Some("E"));
        assert_eq!((one.rating, one.minutes), (Some(7.5), Some(24)));
        assert_eq!(read_anime(&json!("broken")), Anime::default());
    }
}
