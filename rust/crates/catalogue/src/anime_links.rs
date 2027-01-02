//! TMDB has anime among its films and series. What people save from there goes
//! to the anime entry, so that one show isn't in My List twice. The rules are
//! those of the Flutter app for desktops.

use std::time::Duration;

use base::{
    models::{MediaItem, MediaType},
    settings::Settings,
    store::Store,
    titles,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{
    Error, Result, Web, anilist,
    ids::{Kind, SOURCE, Show},
    json::{each, item, text, texts, whole},
    tmdb,
};

/// Links are added later, so "there is none" doesn't count for ever.
const ASK_AGAIN: Duration = Duration::from_secs(7 * 24 * 60 * 60);

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Link {
    /// Such as `mal:5`. `None` when it isn't an anime.
    pub anime: Option<String>,
    pub mal_id: Option<i64>,
    pub anilist_id: Option<i64>,
    pub title: Option<String>,
    pub english_title: Option<String>,
    pub cover: Option<String>,
    pub episodes: Option<i64>,
    pub tmdb_seasons: Option<i64>,
    /// Milliseconds since 1970.
    pub at: i64,
}

fn key(show: &Show) -> String {
    format!("tmdb_anime_links.{}", show.key())
}

fn saved(store: &Store, show: &Show) -> Option<Link> {
    Settings::new(store).get(&key(show))
}

fn film(url: &str) -> Option<Show> {
    let show = Show::from_url(url)?;
    (show.kind.is_film() && show.number("tmdb").is_some()).then_some(show)
}

/// The anime that a film or series of TMDB is, when that is known already.
pub fn known(store: &Store, show: &Show) -> Option<Show> {
    let anime = saved(store, show)?.anime?;
    Some(Show::new(Kind::Anime, anime))
}

/// What to put into My List or history for `item`.
pub fn to_save(store: &Store, item: &MediaItem) -> MediaItem {
    let link = (item.source_id == SOURCE)
        .then(|| film(&item.url))
        .flatten()
        .and_then(|show| saved(store, &show));
    let Some((link, anime)) = link.and_then(|link| {
        let anime = link.anime.clone()?;
        Some((link, anime))
    }) else {
        return item.clone();
    };
    let title = link.title.unwrap_or_else(|| item.title.clone());
    let mut anime = self::item(&Show::new(Kind::Anime, anime), title);
    anime.english_title = link.english_title;
    // The anime's own cover fits beside the others.
    anime.cover = link.cover.or_else(|| item.cover.clone());
    anime.mal_id = link.mal_id;
    anime.anilist_id = link.anilist_id;
    anime.tmdb_id = item.tmdb_id;
    anime.tmdb_is_tv = item.tmdb_is_tv;
    anime.saved_at_ms = item.saved_at_ms;
    anime
}

/// Where the progress of an episode belongs. TMDB counts through all seasons,
/// and the anime entry only its own, so it must be sure that both fit.
pub fn episode_to_save(store: &Store, show: &Show, number: i64) -> Option<(Show, i64)> {
    let link = saved(store, show)?;
    let anime = Show::new(Kind::Anime, link.anime?);
    let fits = match (show.kind, link.episodes) {
        (Kind::Movie, _) => number == 1,
        (_, Some(episodes)) => number <= episodes,
        (_, None) => link.tmdb_seasons == Some(1),
    };
    (fits && number > 0).then_some((anime, number))
}

struct Candidate {
    mal: Option<i64>,
    anilist: Option<i64>,
    titles: Vec<String>,
    year: Option<i64>,
    episodes: Option<i64>,
    is_film: Option<bool>,
    cover: Option<String>,
}

const FIELDS: &str = "id idMal title{romaji english native} synonyms seasonYear startDate{year} \
                      episodes format coverImage{large}";

fn read(media: &Value) -> Option<Candidate> {
    let title = &media["title"];
    let mut titles: Vec<String> = ["romaji", "english", "native"]
        .into_iter()
        .filter_map(|name| text(&title[name]))
        .collect();
    titles.extend(texts(&media["synonyms"]));
    Some(Candidate {
        mal: whole(&media["idMal"]),
        anilist: Some(whole(&media["id"])?),
        titles,
        year: whole(&media["seasonYear"]).or_else(|| whole(&media["startDate"]["year"])),
        episodes: whole(&media["episodes"]),
        is_film: text(&media["format"]).map(|format| format == "MOVIE"),
        cover: text(&media["coverImage"]["large"]),
    })
}

/// From Japan, and animated.
fn is_anime(about: &Value) -> bool {
    let animated = each(&about["genres"], |genre| whole(&genre["id"])).contains(&16);
    let japan = texts(&about["origin_country"])
        .iter()
        .any(|land| land == "JP");
    animated && (japan || about["original_language"] == "ja")
}

fn same_name(names: &[String], about: &Value) -> bool {
    let fields = ["name", "original_name", "title", "original_title"];
    let wanted: Vec<String> = fields
        .into_iter()
        .filter_map(|name| text(&about[name]))
        .collect();
    names.iter().any(|name| {
        let probe = MediaItem::new("", MediaType::Anime, "", name.as_str());
        wanted
            .iter()
            .any(|title| titles::is_same(&probe, title, None))
    })
}

fn by_number(web: &Web<'_>, show: &Show, about: &Value) -> Option<Candidate> {
    let id = show.number("tmdb")?;
    let ask = [("themoviedb_id", id.to_string())];
    let ask = [(ask[0].0, ask[0].1.as_str())];
    let answer = web.get(&web.sites.anizip, "/mappings", &ask, &[]).ok()?;
    let mappings = &answer["mappings"];
    // A film and a series can have the same number.
    let is_film = text(&mappings["type"])?.eq_ignore_ascii_case("movie");
    if whole(&mappings["themoviedb_id"]) != Some(id) || is_film != (show.kind == Kind::Movie) {
        return None;
    }
    let names = answer["titles"].as_object().into_iter().flatten();
    let names: Vec<String> = names.filter_map(|(_, name)| text(name)).collect();
    if !names.is_empty() && !same_name(&names, about) {
        return None;
    }
    let (mal, anilist) = (whole(&mappings["mal_id"]), whole(&mappings["anilist_id"]));
    let (name, number) = match (mal, anilist) {
        (Some(mal), _) => ("idMal", mal),
        (None, Some(id)) => ("id", id),
        _ => return None,
    };
    let query = format!("query($id:Int){{Media({name}:$id,type:ANIME){{{FIELDS}}}}}");
    let full = anilist::ask(web, &query, &json!({ "id": number })).ok();
    let full = full.and_then(|full| read(&full["Media"]));
    Some(full.unwrap_or(Candidate {
        mal,
        anilist,
        titles: names,
        year: None,
        episodes: whole(&answer["episodeCount"]),
        is_film: Some(is_film),
        cover: None,
    }))
}

/// Only when exactly one has the same name and year.
fn by_name(web: &Web<'_>, show: &Show, about: &Value) -> Result<Option<Candidate>> {
    let (name, date) = if show.kind == Kind::Movie {
        ("title", "release_date")
    } else {
        ("name", "first_air_date")
    };
    let year: Option<i64> = text(&about[date]).and_then(|date| date.get(..4)?.parse().ok());
    let (Some(name), Some(year)) = (text(&about[name]), year) else {
        return Ok(None);
    };
    let query =
        format!("query($s:String){{Page(perPage:10){{media(search:$s,type:ANIME){{{FIELDS}}}}}}}");
    let found = anilist::ask(web, &query, &json!({ "s": name }))?;
    let mut fits = each(&found["Page"]["media"], read);
    fits.retain(|one| {
        one.year == Some(year)
            && one
                .is_film
                .is_none_or(|film| film == (show.kind == Kind::Movie))
            && same_name(&one.titles, about)
    });
    Ok(if fits.len() == 1 { fits.pop() } else { None })
}

/// Looks for the anime. Asks nobody when it is known, or can't be one.
pub(crate) fn find(web: &Web<'_>, store: &Store, item: &MediaItem) -> Result<Option<Show>> {
    let Some(show) = film(&item.url) else {
        return Ok(None);
    };
    let now = jiff::Timestamp::now().as_millisecond();
    if let Some(link) = saved(store, &show) {
        let age = u64::try_from(now - link.at).map(Duration::from_millis);
        if link.anime.is_some() || age.is_ok_and(|age| age < ASK_AGAIN) {
            return Ok(link.anime.map(|anime| Show::new(Kind::Anime, anime)));
        }
    }
    if !item.genres.is_empty() && !item.genres.iter().any(|genre| genre == "Animation") {
        return Ok(None);
    }
    let about = tmdb::about(web, &show)?;
    let found = if is_anime(&about) {
        match by_number(web, &show, &about) {
            None => by_name(web, &show, &about)?,
            found => found,
        }
    } else {
        None
    };
    let mut link = Link {
        at: now,
        ..Link::default()
    };
    if let Some(found) = found {
        link.anime = match (found.mal, found.anilist) {
            (Some(mal), _) => Some(format!("mal:{mal}")),
            (None, id) => id.map(|id| format!("al:{id}")),
        };
        let mut titles = found.titles.into_iter();
        link = Link {
            mal_id: found.mal,
            anilist_id: found.anilist,
            title: titles.next(),
            english_title: titles.next(),
            cover: found.cover,
            episodes: found.episodes,
            tmdb_seasons: if show.kind == Kind::Movie {
                Some(1)
            } else {
                whole(&about["number_of_seasons"])
            },
            ..link
        };
    }
    Settings::new(store)
        .set(&key(&show), &link)
        .map_err(Error::Store)?;
    Ok(link.anime.map(|anime| Show::new(Kind::Anime, anime)))
}
