//! Films and series from Simkl. The app knows them by TMDB's numbers.

use base::models::{MediaDetail, MediaStatus};
use serde_json::Value;
use sources::Row;

use crate::{
    Error, Found, Result, Web,
    ids::{Kind, Show},
    json::{day, detail, each, episode, item, number, score, text, texts, whole},
};

/// The same one as in the other apps. It isn't a secret.
const CLIENT: &str = "8b847b09206ccdb0b3de4cc1293d6dd7d355821f5c179c57315da8ba9030eb53";
const ROWS: [(&str, &str); 4] = [
    ("Trending movies", "movies/week_100"),
    ("Trending series", "tv/week_100"),
    ("Popular movies", "movies/month_100"),
    ("Popular series", "tv/month_100"),
];
const PER_PAGE: usize = 30;

fn get(web: &Web<'_>, path: &str, ask: &[(&str, &str)]) -> Result<Value> {
    let mut ask = ask.to_vec();
    ask.push(("client_id", CLIENT));
    web.get(&web.sites.simkl, path, &ask, &[("simkl-api-key", CLIENT)])
}

fn picture(path: &Value, folder: &str, size: &str) -> Option<String> {
    Some(format!(
        "https://simkl.in/{folder}/{}_{size}.jpg",
        text(path)?
    ))
}

fn items(list: &Value, tv: bool) -> Found {
    let mut seen = Vec::new();
    each(list, |one| {
        let id = whole(&one["ids"]["tmdb"])?;
        if seen.contains(&id) {
            return None;
        }
        seen.push(id);
        let kind = if tv { Kind::Tv } else { Kind::Movie };
        let mut item = item(&Show::new(kind, format!("tmdb:{id}")), text(&one["title"])?);
        item.cover = picture(&one["poster"], "posters", "m");
        item.banner = picture(&one["fanart"], "fanart", "medium");
        item.tmdb_id = Some(id);
        item.tmdb_is_tv = tv;
        item.score = score(&one["ratings"]["simkl"]["rating"]);
        item.genres = texts(&one["genres"]);
        item.shown.description = text(&one["overview"]);
        Some(item)
    })
}

/// Ready lists, which Simkl makes every hour.
fn trending(web: &Web<'_>, row: &str) -> Result<Found> {
    let list = web.get(&web.sites.simkl_lists, &format!("/{row}.json"), &[], &[])?;
    Ok(items(&list, row.starts_with("tv/")))
}

pub(crate) fn home(web: &Web<'_>) -> Result<Vec<Row>> {
    let found: Vec<Result<Found>> = std::thread::scope(|scope| {
        let asked = ROWS.map(|(_, row)| scope.spawn(move || trending(web, row)));
        asked
            .into_iter()
            .map(|one| {
                let mut found = one.join().unwrap_or(Err(Error::Nothing))?;
                found.truncate(PER_PAGE);
                Ok(found)
            })
            .collect()
    });
    crate::rows_of(ROWS.into_iter().zip(found))
}

pub(crate) fn more(web: &Web<'_>, row: &str, page: u32) -> Result<Found> {
    // There is a longer one of each.
    let found = trending(web, &row.replace("_100", "_500"))?;
    let skip = (page.max(1) - 1) as usize * PER_PAGE;
    Ok(found.into_iter().skip(skip).take(PER_PAGE).collect())
}

pub(crate) fn search(web: &Web<'_>, words: &str, page: u32) -> Result<Found> {
    if words.trim().is_empty() {
        return Ok(Vec::new());
    }
    let page = page.to_string();
    let one = |path: &str, tv: bool| {
        let ask = [
            ("q", words.trim()),
            ("extended", "full"),
            ("limit", "20"),
            ("page", &page),
        ];
        Ok(items(&get(web, path, &ask)?, tv))
    };
    let (films, series): (Result<Found>, Result<Found>) = std::thread::scope(|scope| {
        let series = scope.spawn(|| one("/search/tv", true));
        let films = one("/search/movie", false);
        (films, series.join().unwrap_or(Err(Error::Nothing)))
    });
    match (films, series) {
        (Err(error), Err(_)) => Err(error),
        (films, series) => {
            let mut found = films.unwrap_or_default();
            found.extend(series.unwrap_or_default());
            Ok(found)
        }
    }
}

pub(crate) fn page(web: &Web<'_>, show: &Show) -> Result<MediaDetail> {
    let tmdb = show.number("tmdb").ok_or(Error::Nothing)?;
    let tv = show.kind == Kind::Tv;
    let (kind, folder) = if tv {
        ("show", "tv")
    } else {
        ("movie", "movies")
    };
    let found = get(
        web,
        "/search/id",
        &[("tmdb", &tmdb.to_string()), ("type", kind)],
    )?;
    let id = whole(&found[0]["ids"]["simkl"]).ok_or(Error::Nothing)?;
    let about = get(web, &format!("/{folder}/{id}"), &[("extended", "full")])?;
    let title = text(&about["title"]).ok_or(Error::Nothing)?;
    let mut page = detail(show, &title)?;
    page.cover = picture(&about["poster"], "posters", "m");
    page.banner = picture(&about["fanart"], "fanart", "medium");
    page.description = text(&about["overview"]);
    page.status = match about["status"].as_str() {
        Some("airing") => MediaStatus::Ongoing,
        Some("ended") => MediaStatus::Completed,
        _ if !tv => MediaStatus::Completed,
        _ => MediaStatus::Unknown,
    };
    page.genres = texts(&about["genres"]);
    page.studios = text(&about["director"]).into_iter().collect();
    page.year = whole(&about["year"]).map(|year| year.to_string());
    page.tmdb_id = Some(tmdb);
    page.tmdb_is_tv = tv;
    page.imdb_id = text(&about["ids"]["imdb"]);
    page.score = score(&about["ratings"]["simkl"]["rating"]);
    page.popularity = whole(&about["ratings"]["simkl"]["votes"]);
    page.duration_mins = whole(&about["runtime"]);
    page.country = text(&about["country"]);
    page.start_date = day(&about["first_aired"]).map(|day| day.to_string());
    page.end_date = day(&about["last_aired"]).map(|day| day.to_string());
    page.synonyms = each(&about["alt_titles"], |other| {
        text(other).or_else(|| text(&other["name"]))
    });
    page.episodes = if tv {
        number(show, whole(&about["total_episodes"]).unwrap_or(0))
    } else {
        vec![episode(show, 1, title)]
    };
    Ok(page)
}
