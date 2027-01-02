//! Films and series from TMDB.

use std::fmt::Write as _;

use base::{
    http,
    models::{MediaDetail, MediaStatus},
};
use serde_json::Value;
use sources::Row;

use crate::{
    Error, Found, Result, Web,
    filters::{FILM_GENRES, Filters, Format, Sort},
    ids::{Kind, Show},
    json::{day, detail, each, episode, item, names, score, text, whole},
};

/// The same one as in the other apps. It isn't a secret.
pub const KEY: &str = "fab792d6c5936a7332045ca4565c7353";
/// Score sorting is only useful with enough votes.
const VOTES: &str = "200";

const ROWS: [(&str, &str); 7] = [
    ("Now playing", "/movie/now_playing"),
    ("Airing now", "/tv/on_the_air"),
    ("Trending", "/trending/all/week"),
    ("Popular movies", "/movie/popular"),
    ("Popular series", "/tv/popular"),
    ("Top rated", "/movie/top_rated"),
    ("Upcoming", "/movie/upcoming"),
];

pub(crate) fn get(web: &Web<'_>, path: &str, ask: &[(&str, &str)]) -> Result<Value> {
    let mut ask = ask.to_vec();
    ask.push(("api_key", KEY));
    match web.get(&web.sites.tmdb, path, &ask, &[]) {
        // Some providers block the first address, but not the second.
        Err(Error::Web(http::Error::Offline(_) | http::Error::Timeout)) => {
            web.get(&web.sites.tmdb_again, path, &ask, &[])
        }
        answer => answer,
    }
}

pub(crate) fn picture(path: &Value, size: &str) -> Option<String> {
    Some(format!("https://image.tmdb.org/t/p/{size}{}", text(path)?))
}

fn is_tv(path: &str) -> Option<bool> {
    match path {
        path if path.starts_with("/tv/") => Some(true),
        path if path.starts_with("/movie/") => Some(false),
        _ => None,
    }
}

/// `tv` is `None` when each says itself what it is.
fn items(answer: &Value, tv: Option<bool>) -> Found {
    each(&answer["results"], |one| {
        let tv = match (tv, one["media_type"].as_str()) {
            (Some(tv), _) => tv,
            (None, Some("tv")) => true,
            (None, Some("movie")) => false,
            _ => return None,
        };
        let id = whole(&one["id"])?;
        let kind = if tv { Kind::Tv } else { Kind::Movie };
        let (name, original) = if tv {
            (&one["name"], &one["original_name"])
        } else {
            (&one["title"], &one["original_title"])
        };
        let mut item = item(&Show::new(kind, format!("tmdb:{id}")), text(name)?);
        item.shown.other_titles = text(original)
            .into_iter()
            .filter(|title| *title != item.title)
            .collect();
        item.cover = picture(&one["poster_path"], "w500");
        item.banner = picture(&one["backdrop_path"], "w1280");
        item.tmdb_id = Some(id);
        item.tmdb_is_tv = tv;
        let genres: Vec<i64> = each(&one["genre_ids"], whole);
        item.genres = FILM_GENRES
            .iter()
            .filter(|(_, film, series)| {
                let id = if tv { series } else { film };
                id.is_some_and(|id| genres.contains(&id))
            })
            .map(|(name, ..)| (*name).into())
            .collect();
        item.score = score(&one["vote_average"]);
        item.is_adult = one["adult"] == true;
        item.shown.description = text(&one["overview"]);
        Some(item)
    })
}

pub(crate) fn home(web: &Web<'_>) -> Result<Vec<Row>> {
    let found: Vec<Result<Found>> = std::thread::scope(|scope| {
        let asked = ROWS.map(|(_, path)| scope.spawn(move || more(web, path, 1)));
        asked
            .into_iter()
            .map(|one| one.join().unwrap_or(Err(Error::Nothing)))
            .collect()
    });
    crate::rows_of(ROWS.into_iter().zip(found))
}

pub(crate) fn more(web: &Web<'_>, row: &str, page: u32) -> Result<Found> {
    let answer = get(web, row, &[("page", &page.to_string())])?;
    Ok(items(&answer, is_tv(row)))
}

pub(crate) fn search(
    web: &Web<'_>,
    kind: Kind,
    words: &str,
    filters: &Filters,
    page: u32,
) -> Result<Found> {
    let page = page.to_string();
    let adult = if filters.adult && web.adult {
        "true"
    } else {
        "false"
    };
    let words = words.trim();
    if !words.is_empty() && !filters.narrow() {
        let ask = [("query", words), ("page", &page), ("include_adult", adult)];
        return Ok(items(&get(web, "/search/multi", &ask)?, None));
    }
    let tv = match filters.format {
        Some(Format::Tv) => true,
        Some(Format::Movie) => false,
        _ => kind == Kind::Tv,
    };
    if !words.is_empty() {
        // The list with filters can't look for a name, so the search is sorted
        // out here.
        let path = if tv { "/search/tv" } else { "/search/movie" };
        let ask = [("query", words), ("page", &page), ("include_adult", adult)];
        let mut answer = get(web, path, &ask)?;
        if let Some(list) = answer["results"].as_array_mut() {
            list.retain(|one| fits(one, filters, tv));
            sort(list, filters.sort);
        }
        return Ok(items(&answer, Some(tv)));
    }
    let mut genres = String::new();
    for genre in &filters.genres {
        let Some(id) = genre_id(genre, tv) else {
            return Ok(Vec::new());
        };
        let comma = if genres.is_empty() { "" } else { "," };
        let _ = write!(genres, "{comma}{id}");
    }
    let sort = match (filters.sort, tv) {
        (Sort::Score, _) => "vote_average.desc",
        (Sort::Newest, true) => "first_air_date.desc",
        (Sort::Newest, false) => "primary_release_date.desc",
        (Sort::Title, true) => "name.asc",
        (Sort::Title, false) => "title.asc",
        _ => "popularity.desc",
    };
    let mut ask = vec![("page", page), ("sort_by", sort.into())];
    ask.push(("include_adult", adult.into()));
    if !genres.is_empty() {
        ask.push(("with_genres", genres));
    }
    if let Some(year) = filters.year {
        let name = if tv {
            "first_air_date_year"
        } else {
            "primary_release_year"
        };
        ask.push((name, year.to_string()));
    }
    if filters.sort == Sort::Score || filters.min_score.is_some() {
        ask.push(("vote_count.gte", VOTES.into()));
    }
    if let Some(score) = filters.min_score {
        ask.push(("vote_average.gte", (score as f64 / 10.).to_string()));
    }
    let path = if tv {
        "/discover/tv"
    } else {
        "/discover/movie"
    };
    let ask: Vec<(&str, &str)> = ask
        .iter()
        .map(|(name, value)| (*name, value.as_str()))
        .collect();
    Ok(items(&get(web, path, &ask)?, Some(tv)))
}

fn genre_id(genre: &str, tv: bool) -> Option<i64> {
    let (_, film, series) = FILM_GENRES.iter().find(|(name, ..)| *name == genre)?;
    if tv { *series } else { *film }
}

fn released(one: &Value) -> Option<String> {
    text(&one["first_air_date"]).or_else(|| text(&one["release_date"]))
}

fn fits(one: &Value, filters: &Filters, tv: bool) -> bool {
    let genres: Vec<i64> = each(&one["genre_ids"], whole);
    let has_genre = |genre: &String| genre_id(genre, tv).is_some_and(|id| genres.contains(&id));
    let year = released(one).and_then(|date| date.get(..4)?.parse::<i64>().ok());
    filters.genres.iter().all(has_genre)
        && filters.year.is_none_or(|wanted| year == Some(wanted))
        && filters
            .min_score
            .is_none_or(|wanted| score(&one["vote_average"]).is_some_and(|score| score >= wanted))
}

fn sort(list: &mut [Value], sort: Sort) {
    let number = |one: &Value, name: &str| one[name].as_f64().unwrap_or(0.);
    match sort {
        Sort::Score => list.sort_by(|left, right| {
            number(right, "vote_average").total_cmp(&number(left, "vote_average"))
        }),
        Sort::Newest => list.sort_by_key(|one| std::cmp::Reverse(released(one))),
        Sort::Title => list.sort_by_key(|one| {
            let name = text(&one["name"]).or_else(|| text(&one["title"]));
            name.map(|name| name.to_lowercase())
        }),
        Sort::Popularity | Sort::Trending => {}
    }
}

/// Everything TMDB says about a title.
pub(crate) fn about(web: &Web<'_>, show: &Show) -> Result<Value> {
    let id = show.number("tmdb").ok_or(Error::Nothing)?;
    let kind = if show.kind == Kind::Tv { "tv" } else { "movie" };
    get(
        web,
        &format!("/{kind}/{id}"),
        &[("append_to_response", "external_ids,alternative_titles")],
    )
}

/// The seasons in order, with how many episodes each has. Without the extras.
pub(crate) fn seasons(about: &Value) -> Vec<(i64, i64)> {
    let mut seasons = each(&about["seasons"], |season| {
        let number = whole(&season["season_number"]).filter(|number| *number > 0)?;
        let count = whole(&season["episode_count"]).filter(|count| *count > 0)?;
        Some((number, count.min(5000)))
    });
    seasons.sort_unstable();
    seasons
}

pub(crate) fn page(web: &Web<'_>, show: &Show) -> Result<MediaDetail> {
    let about = about(web, show)?;
    let tv = show.kind == Kind::Tv;
    let (name, original, date) = if tv {
        ("name", "original_name", "first_air_date")
    } else {
        ("title", "original_title", "release_date")
    };
    let title = text(&about[name]).ok_or(Error::Nothing)?;
    let mut page = detail(show, &title)?;
    page.native_title = text(&about[original]).filter(|original| *original != title);
    page.other_titles.extend(page.native_title.clone());
    let others = &about["alternative_titles"];
    let others = if tv {
        &others["results"]
    } else {
        &others["titles"]
    };
    page.synonyms = each(others, |other| text(&other["title"]));
    page.cover = picture(&about["poster_path"], "w500");
    page.banner = picture(&about["backdrop_path"], "w1280");
    page.description = text(&about["overview"]);
    page.status = match about["status"].as_str() {
        Some("Returning Series" | "In Production") => MediaStatus::Ongoing,
        Some("Ended" | "Released") => MediaStatus::Completed,
        Some("Canceled") => MediaStatus::Cancelled,
        _ => MediaStatus::Unknown,
    };
    page.genres = names(&about["genres"]);
    page.studios = names(&about["production_companies"]);
    page.studios.truncate(3);
    let start = day(&about[date]);
    page.year = start.map(|day| day.year().to_string());
    page.start_date = start.map(|day| day.to_string());
    page.end_date = day(&about["last_air_date"]).map(|day| day.to_string());
    page.tmdb_id = show.number("tmdb");
    page.tmdb_is_tv = tv;
    page.imdb_id = text(&about["external_ids"]["imdb_id"]).or_else(|| text(&about["imdb_id"]));
    page.score = score(&about["vote_average"]);
    page.popularity = whole(&about["vote_count"]);
    let minutes = if tv {
        &about["episode_run_time"][0]
    } else {
        &about["runtime"]
    };
    page.duration_mins = whole(minutes).filter(|minutes| *minutes > 0);
    page.country = text(&about["production_countries"][0]["iso_3166_1"]);
    page.is_adult = about["adult"] == true;
    if tv {
        let mut number = 0;
        for (season, count) in seasons(&about) {
            for place in 1..=count {
                number += 1;
                let mut one = episode(show, number, format!("S{season} · E{place}"));
                one.season = Some(season);
                page.episodes.push(one);
            }
        }
        // Later ones are announced, but not out.
        let next = &about["next_episode_to_air"];
        let next_place = (
            whole(&next["season_number"]),
            whole(&next["episode_number"]),
        );
        if let (Some(season), Some(place)) = next_place {
            let before = seasons(&about);
            let before = before.iter().filter(|(number, _)| *number < season);
            page.next_episode = Some(before.map(|(_, count)| count).sum::<i64>() + place);
            page.airing_at = text(&next["air_date"]);
        }
    } else {
        page.episodes.push(episode(show, 1, title));
    }
    Ok(page)
}
