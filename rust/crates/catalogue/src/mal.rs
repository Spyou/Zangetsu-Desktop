//! Anime, manga and novels from MyAnimeList.

use base::models::{MediaDetail, MediaStatus, MediaType};
use jiff::civil::Date;
use serde_json::{Value, json};
use sources::Row;

use crate::{
    Error, Found, Result, Web,
    ids::{Kind, Show},
    json::{capital, day, detail, each, item, names, number, score, text, texts, whole},
};

/// The same one as in the other apps. It isn't a secret.
const CLIENT: &str = "ac006943589381143c4c4e54eac93a89";
const LIST: &str = "id,title,main_picture,alternative_titles,num_episodes,status,genres,start_season,\
     start_date,mean,media_type,nsfw";
const ALL: &str = "synopsis,studios,num_chapters,num_list_users,average_episode_duration,source,\
                   end_date";
const RECENT: &str = "season_recent";
const SEASON: &str = "season_popular";
const PER_PAGE: u32 = 30;

fn get(web: &Web<'_>, path: &str, ask: &[(&str, &str)]) -> Result<Value> {
    web.get(&web.sites.mal, path, ask, &[("X-MAL-CLIENT-ID", CLIENT)])
}

fn path(kind: Kind) -> &'static str {
    if kind == Kind::Anime {
        "/anime"
    } else {
        "/manga"
    }
}

fn rows(kind: Kind) -> &'static [(&'static str, &'static str)] {
    if kind == Kind::Anime {
        &[
            ("Recently released", RECENT),
            ("Trending", "airing"),
            ("Popular this season", SEASON),
            ("Upcoming next season", "upcoming"),
            ("All-time popular", "bypopularity"),
            ("Top rated", "all"),
            ("Most favorited", "favorite"),
        ]
    } else if kind == Kind::Novel {
        &[
            ("Popular", "bypopularity"),
            ("Top rated", "novels"),
            ("Most favorited", "favorite"),
        ]
    } else {
        &[
            ("Popular", "bypopularity"),
            ("Top rated", "manga"),
            ("Most favorited", "favorite"),
        ]
    }
}

fn items(web: &Web<'_>, list: &Value, kind: Kind) -> Found {
    each(list, |row| {
        let node = &row["node"];
        // Manga and novels come together.
        let media = match text(&node["media_type"]).as_deref() {
            Some("novel" | "light_novel") => MediaType::Novel,
            _ if kind.is_reading() => MediaType::Manga,
            _ => MediaType::Anime,
        };
        let is_adult = text(&node["nsfw"]).is_some_and(|nsfw| nsfw != "white");
        let is_black = text(&node["nsfw"]).is_some_and(|nsfw| nsfw == "black");
        if media != kind.media() || (is_black && !web.adult) {
            return None;
        }
        let id = whole(&node["id"])?;
        let (title, others) = titles(web, node);
        let mut item = item(&Show::new(kind, format!("mal:{id}")), title);
        item.english_title = others.first().cloned();
        item.shown.other_titles = others;
        item.cover = picture(node);
        item.mal_id = Some(id);
        item.genres = names(&node["genres"]);
        item.score = score(&node["mean"]);
        item.is_adult = is_adult;
        Some(item)
    })
}

fn picture(node: &Value) -> Option<String> {
    let picture = &node["main_picture"];
    text(&picture["large"]).or_else(|| text(&picture["medium"]))
}

/// As AniList's: its main title is the Romaji one.
fn titles(web: &Web<'_>, node: &Value) -> (String, Vec<String>) {
    let others = &node["alternative_titles"];
    let titles = json!({
        "romaji": node["title"], "english": others["en"], "native": others["ja"],
    });
    crate::anilist::names(&titles, web.language)
}

/// This season's titles, for two rows at once.
fn season(web: &Web<'_>) -> Result<Vec<Value>> {
    let today = jiff::ZonedDateTime::now().date();
    let name =
        ["winter", "spring", "summer", "fall"][usize::from(today.month().unsigned_abs() - 1) / 3];
    let path = format!("/anime/season/{}/{name}", today.year());
    let ask = [
        ("sort", "anime_num_list_users"),
        ("limit", "100"),
        ("fields", LIST),
    ];
    let answer = get(web, &path, &ask)?;
    Ok(answer["data"].as_array().cloned().unwrap_or_default())
}

fn cut(season: &[Value], row: &str, today: Date) -> Value {
    let start = |row: &Value| day(&row["node"]["start_date"]);
    let mut rows: Vec<Value> = season.to_vec();
    if row == SEASON {
        // The list has older ones that still go on.
        let first = (today.month() - 1) / 3 * 3 + 1;
        let first = Date::new(today.year(), first, 1).unwrap_or(today);
        rows.retain(|row| start(row).is_some_and(|start| start >= first));
    } else {
        rows.retain(|row| start(row).is_some_and(|start| start <= today));
        rows.sort_by_key(|row| std::cmp::Reverse(start(row)));
    }
    rows.into()
}

fn ranking(web: &Web<'_>, kind: Kind, row: &str, page: u32) -> Result<Found> {
    // Half of them are of the other kind.
    let size = if kind.is_reading() { 100 } else { PER_PAGE };
    let skip = (page.max(1) - 1) * size;
    let ask = [
        ("ranking_type", row),
        ("limit", &size.to_string()),
        ("offset", &skip.to_string()),
        ("fields", LIST),
    ];
    let answer = get(web, &format!("{}/ranking", path(kind)), &ask)?;
    Ok(items(web, &answer["data"], kind))
}

pub(crate) fn home(web: &Web<'_>, kind: Kind) -> Result<Vec<Row>> {
    let today = jiff::ZonedDateTime::now().date();
    let found: Vec<Result<Found>> = std::thread::scope(|scope| {
        let of_season = (kind == Kind::Anime).then(|| scope.spawn(|| season(web)));
        let rows: Vec<_> = rows(kind)
            .iter()
            .map(|(_, row)| {
                let is_season = matches!(*row, RECENT | SEASON);
                (!is_season).then(|| scope.spawn(move || ranking(web, kind, row, 1)))
            })
            .collect();
        let gone = || Err(Error::Nothing);
        let of_season = of_season.map(|season| season.join().unwrap_or_else(|_| gone()));
        rows.into_iter()
            .zip(rows_names(kind))
            .map(|(found, row)| match (found, &of_season) {
                (Some(found), _) => found.join().unwrap_or_else(|_| Err(Error::Nothing)),
                (None, Some(Ok(season))) => Ok(items(web, &cut(season, row, today), kind)),
                _ => gone().map(|_: Vec<Value>| Vec::new()),
            })
            .collect()
    });
    crate::rows_of(rows(kind).iter().copied().zip(found))
}

fn rows_names(kind: Kind) -> impl Iterator<Item = &'static str> {
    rows(kind).iter().map(|(_, row)| *row)
}

pub(crate) fn more(web: &Web<'_>, kind: Kind, row: &str, page: u32) -> Result<Found> {
    if !matches!(row, RECENT | SEASON) {
        return ranking(web, kind, row, page);
    }
    let today = jiff::ZonedDateTime::now().date();
    let found = items(web, &cut(&season(web)?, row, today), kind);
    let skip = (page.max(1) - 1) * PER_PAGE;
    Ok(found
        .into_iter()
        .skip(skip as usize)
        .take(PER_PAGE as usize)
        .collect())
}

pub(crate) fn search(web: &Web<'_>, kind: Kind, words: &str, page: u32) -> Result<Found> {
    let words = words.trim();
    // It refuses anything shorter.
    if words.chars().count() < 3 {
        return Ok(Vec::new());
    }
    let skip = (page.max(1) - 1) * PER_PAGE;
    let words: String = words.chars().take(64).collect();
    let ask = [
        ("q", words.as_str()),
        ("limit", &PER_PAGE.to_string()),
        ("offset", &skip.to_string()),
        ("fields", LIST),
        ("nsfw", if web.adult { "true" } else { "false" }),
    ];
    Ok(items(web, &get(web, path(kind), &ask)?["data"], kind))
}

/// It only says when a show began, so one episode each week is assumed.
fn next_episode(node: &Value, today: Date) -> Option<i64> {
    if node["status"] != "currently_airing" {
        return None;
    }
    let total = whole(&node["num_episodes"]).filter(|total| *total > 0)?;
    let start = day(&node["start_date"])?;
    let days = i64::from((today - start).get_days());
    if days < 0 {
        return Some(1);
    }
    let aired = days / 7 + 1;
    (aired < total).then_some(aired + 1)
}

pub(crate) fn page(web: &Web<'_>, show: &Show) -> Result<MediaDetail> {
    let id = show.number("mal").ok_or(Error::Nothing)?;
    let fields = format!("{LIST},{ALL}");
    let node = get(
        web,
        &format!("{}/{id}", path(show.kind)),
        &[("fields", &fields)],
    )?;
    let (title, others) = titles(web, &node);
    let mut page = detail(show, &title)?;
    page.english_title = others.first().cloned();
    page.other_titles = others;
    page.cover = picture(&node);
    page.description = text(&node["synopsis"]);
    page.status = match node["status"].as_str() {
        Some("currently_airing" | "currently_publishing") => MediaStatus::Ongoing,
        Some("finished_airing" | "finished") => MediaStatus::Completed,
        Some("on_hiatus") => MediaStatus::Hiatus,
        Some("discontinued") => MediaStatus::Cancelled,
        _ => MediaStatus::Unknown,
    };
    page.genres = names(&node["genres"]);
    page.studios = names(&node["studios"]);
    let start = day(&node["start_date"]);
    let year = whole(&node["start_season"]["year"]);
    page.year = year
        .or_else(|| Some(i64::from(start?.year())))
        .map(|year| year.to_string());
    page.mal_id = Some(id);
    page.score = score(&node["mean"]);
    page.format = text(&node["media_type"]).map(|name| capital(&name));
    page.duration_mins = whole(&node["average_episode_duration"])
        .filter(|seconds| *seconds > 0)
        .map(|seconds| (seconds + 30) / 60);
    page.source_material = text(&node["source"]).map(|name| capital(&name));
    page.next_episode = next_episode(&node, jiff::ZonedDateTime::now().date());
    page.start_date = start.map(|day| day.to_string());
    page.end_date = day(&node["end_date"]).map(|day| day.to_string());
    page.popularity = whole(&node["num_list_users"]);
    page.native_title = text(&node["alternative_titles"]["ja"]);
    page.synonyms = texts(&node["alternative_titles"]["synonyms"]);
    page.is_adult = text(&node["nsfw"]).is_some_and(|nsfw| nsfw != "white");
    let count = match (show.kind, page.next_episode) {
        (Kind::Anime, Some(next)) => Some(next - 1),
        (Kind::Anime, None) => whole(&node["num_episodes"]),
        _ => whole(&node["num_chapters"]),
    };
    page.episodes = number(show, count.unwrap_or(0));
    Ok(page)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn guesses_the_next_episode() {
        let today = Date::constant(2027, 1, 16);
        let airing = |start: &str| json!({ "status": "currently_airing", "num_episodes": 12, "start_date": start });
        assert_eq!(next_episode(&airing("2027-01-02"), today), Some(4));
        assert_eq!(next_episode(&airing("2027-02-02"), today), Some(1));
        assert_eq!(next_episode(&airing("2026-01-02"), today), None);
        let ended = json!({ "status": "finished_airing", "num_episodes": 12 });
        assert_eq!(next_episode(&ended, today), None);
    }

    #[test]
    fn cuts_the_season_for_both_rows() {
        let row = |id: i64, start: &str| json!({ "node": { "id": id, "start_date": start } });
        let season = [
            row(1, "2026-10-04"),
            row(2, "2027-01-05"),
            row(3, "2027-01-09"),
            row(4, "2027-02-20"),
            row(5, "2027-01-08"),
        ];
        let today = Date::constant(2027, 1, 16);
        let ids = |row: &str| each(&cut(&season, row, today), |row| whole(&row["node"]["id"]));
        assert_eq!(ids(RECENT), [3, 5, 2, 1]);
        assert_eq!(ids(SEASON), [2, 3, 4, 5]);
    }
}
