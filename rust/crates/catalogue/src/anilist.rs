//! Anime, manga and novels from AniList.

use base::{http, models::MediaDetail};
use serde_json::{Map, Value, json};
use sources::Row;

use crate::{
    Error, Found, Result, Web,
    choices::Language,
    filters::{Filters, Format, Season, Sort, Status},
    ids::{Kind, Show},
    json::{capital, date, detail, each, item, number, text, texts, whole, without_tags},
};

const LIST: &str = "id idMal title{romaji english native} coverImage{large} bannerImage \
                    averageScore genres isAdult";
const ALL: &str = "id idMal title{romaji english native} coverImage{large extraLarge} \
    bannerImage episodes chapters status genres description(asHtml:false) seasonYear \
    studios(isMain:true){nodes{name}} nextAiringEpisode{episode airingAt} averageScore \
    popularity favourites format duration source countryOfOrigin isAdult synonyms \
    startDate{year month day} endDate{year month day} tags{name rank isMediaSpoiler}";

/// The title to show, and every other one.
pub(crate) fn names(titles: &Value, language: Language) -> (String, Vec<String>) {
    let at = |name: &str| text(&titles[name]);
    let wanted = match language {
        Language::Romaji => "romaji",
        Language::English => "english",
        Language::Native => "native",
    };
    let shown = [wanted, "romaji", "english", "native"]
        .into_iter()
        .find_map(at)
        .unwrap_or_default();
    let mut others: Vec<String> = ["romaji", "english", "native"]
        .into_iter()
        .filter_map(at)
        .filter(|title| *title != shown)
        .collect();
    others.dedup();
    (shown, others)
}

pub(crate) fn ask(web: &Web<'_>, query: &str, variables: &Value) -> Result<Value> {
    let headers = [
        ("Accept", "application/json"),
        ("Referer", "https://anilist.co/"),
    ];
    let body = json!({ "query": query, "variables": variables });
    web.anilist_may_be_asked()?;
    let send = || {
        web.http
            .post_json::<Value>(&web.sites.anilist, &headers, &body)
    };
    // It only reads, so it may be asked twice.
    let answer = match send() {
        Err(http::Error::Offline(_)) => send(),
        answer => answer,
    };
    match answer {
        Ok(mut answer) if answer["data"].is_object() => Ok(answer["data"].take()),
        Ok(_) => Err(Error::Nothing),
        Err(http::Error::Status(429, _)) => Err(web.anilist_is_tired()),
        Err(http::Error::Status(404, _)) => Err(Error::Nothing),
        Err(error) => Err(error.into()),
    }
}

fn of_kind(kind: Kind) -> &'static str {
    match kind {
        Kind::Manga => "type:MANGA,format_not_in:[NOVEL]",
        Kind::Novel => "type:MANGA,format_in:[NOVEL]",
        _ => "type:ANIME",
    }
}

fn show(media: &Value, kind: Kind) -> Option<Show> {
    let id = match whole(&media["idMal"]) {
        Some(mal) => format!("mal:{mal}"),
        None => format!("al:{}", whole(&media["id"])?),
    };
    Some(Show::new(kind, id))
}

fn items(web: &Web<'_>, page: &Value, kind: Kind) -> Found {
    each(&page["media"], |media| {
        let (title, others) = names(&media["title"], web.language);
        let mut item = item(&show(media, kind)?, title);
        item.english_title = others.first().cloned();
        item.shown.other_titles = others;
        item.cover = text(&media["coverImage"]["large"]);
        item.banner = text(&media["bannerImage"]);
        item.mal_id = whole(&media["idMal"]);
        item.anilist_id = whole(&media["id"]);
        item.genres = texts(&media["genres"]);
        item.score = whole(&media["averageScore"]);
        item.is_adult = media["isAdult"] == true;
        Some(item)
    })
}

fn rows(kind: Kind) -> Vec<(&'static str, String)> {
    let today = jiff::ZonedDateTime::now().date();
    let (year, month) = (i64::from(today.year()), i64::from(today.month()));
    let day = year * 10_000 + month * 100 + i64::from(today.day());
    let recent = |popular: u32| {
        format!(
            "sort:START_DATE_DESC,status_in:[RELEASING,FINISHED],\
             popularity_greater:{popular},startDate_lesser:{day}"
        )
    };
    let mut rows = match kind {
        Kind::Anime => {
            let seasons = ["WINTER", "SPRING", "SUMMER", "FALL"];
            let now = usize::try_from((month - 1) / 3).unwrap_or_default();
            let next = (now + 1) % 4;
            let next_year = year + i64::from(next == 0);
            vec![
                ("Recently released", recent(2000)),
                ("Trending", "sort:TRENDING_DESC".into()),
                (
                    "Popular this season",
                    format!(
                        "sort:POPULARITY_DESC,season:{},seasonYear:{year}",
                        seasons[now]
                    ),
                ),
                (
                    "Upcoming next season",
                    format!(
                        "sort:POPULARITY_DESC,season:{},seasonYear:{next_year},\
                         status:NOT_YET_RELEASED",
                        seasons[next]
                    ),
                ),
                ("All-time popular", "sort:POPULARITY_DESC".into()),
            ]
        }
        kind => vec![
            (
                "Recently released",
                recent(if kind == Kind::Novel { 50 } else { 1000 }),
            ),
            ("Trending", "sort:TRENDING_DESC".into()),
            ("Popular", "sort:POPULARITY_DESC".into()),
        ],
    };
    rows.push(("Top rated", "sort:SCORE_DESC".into()));
    for genre in ["Action", "Romance"] {
        rows.push((
            genre,
            format!("genre_in:[\"{genre}\"],sort:POPULARITY_DESC"),
        ));
    }
    rows
}

fn no_adults(web: &Web<'_>) -> &'static str {
    if web.adult { "" } else { ",isAdult:false" }
}

pub(crate) fn home(web: &Web<'_>, kind: Kind) -> Result<Vec<Row>> {
    let rows = rows(kind);
    let (of_kind, no_adults) = (of_kind(kind), no_adults(web));
    let mut query = String::from("query{");
    for (place, (_, wanted)) in rows.iter().enumerate() {
        query += &format!(
            " r{place}:Page(perPage:30){{media({of_kind}{no_adults},{wanted}){{{LIST}}}}}"
        );
    }
    query.push('}');
    let answer = ask(web, &query, &json!({}))?;
    let rows = rows.into_iter().enumerate();
    Ok(rows
        .map(|(place, (title, wanted))| Row {
            title: title.into(),
            items: items(web, &answer[format!("r{place}")], kind),
            more: Some(wanted),
        })
        .filter(|row| !row.items.is_empty())
        .collect())
}

pub(crate) fn more(web: &Web<'_>, kind: Kind, row: &str, page: u32) -> Result<Found> {
    let (of_kind, no_adults) = (of_kind(kind), no_adults(web));
    let query = format!(
        "query{{Page(page:{page},perPage:30){{media({of_kind}{no_adults},{row}){{{LIST}}}}}}}"
    );
    Ok(items(web, &ask(web, &query, &json!({}))?["Page"], kind))
}

pub(crate) fn search(
    web: &Web<'_>,
    kind: Kind,
    words: &str,
    filters: &Filters,
    page: u32,
) -> Result<Found> {
    let mut wanted = vec![of_kind(kind).to_owned()];
    let mut declared = vec!["$page:Int"];
    let mut variables = Map::from_iter([("page".to_owned(), json!(page))]);
    let mut add = |name: &str, kind: &'static str, filter: &str, value: Value| {
        declared.push(kind);
        wanted.push(format!("{filter}:${name}"));
        variables.insert(name.into(), value);
    };
    if !words.trim().is_empty() {
        add("words", "$words:String", "search", words.trim().into());
    }
    if !filters.genres.is_empty() {
        add(
            "genres",
            "$genres:[String]",
            "genre_in",
            json!(filters.genres),
        );
    }
    if !filters.tags.is_empty() {
        add("tags", "$tags:[String]", "tag_in", json!(filters.tags));
    }
    if let Some(year) = filters.year {
        if kind == Kind::Anime {
            wanted.push(format!("seasonYear:{year}"));
        } else {
            // Only anime have a season.
            wanted.push(format!(
                "startDate_greater:{},startDate_lesser:{}",
                year * 10_000,
                (year + 1) * 10_000
            ));
        }
    }
    if let Some(season) = filters.season.filter(|_| kind == Kind::Anime) {
        let name = match season {
            Season::Winter => "WINTER",
            Season::Spring => "SPRING",
            Season::Summer => "SUMMER",
            Season::Fall => "FALL",
        };
        wanted.push(format!("season:{name}"));
    }
    if let Some(format) = filters.format.filter(|_| kind == Kind::Anime) {
        let name = match format {
            Format::Tv => "TV",
            Format::Movie => "MOVIE",
            Format::Ova => "OVA",
            Format::Special => "SPECIAL",
        };
        wanted.push(format!("format:{name}"));
    }
    if let Some(status) = filters.status {
        let name = match status {
            Status::Releasing => "RELEASING",
            Status::Finished => "FINISHED",
            Status::NotYetReleased => "NOT_YET_RELEASED",
            Status::Cancelled => "CANCELLED",
        };
        wanted.push(format!("status:{name}"));
    }
    if let Some(score) = filters.min_score {
        wanted.push(format!("averageScore_greater:{}", score - 1));
    }
    if !(filters.adult && web.adult) {
        wanted.push("isAdult:false".into());
    }
    if words.trim().is_empty() || filters.narrow() {
        let sort = match filters.sort {
            Sort::Popularity => "POPULARITY_DESC",
            Sort::Score => "SCORE_DESC",
            Sort::Trending => "TRENDING_DESC",
            Sort::Newest => "START_DATE_DESC",
            Sort::Title => "TITLE_ROMAJI",
        };
        wanted.push(format!("sort:{sort}"));
    }
    let query = format!(
        "query({}){{Page(page:$page,perPage:30){{media({}){{{LIST}}}}}}}",
        declared.join(","),
        wanted.join(",")
    );
    Ok(items(
        web,
        &ask(web, &query, &variables.into())?["Page"],
        kind,
    ))
}

fn one(web: &Web<'_>, show: &Show, fields: &str) -> Result<Value> {
    let (name, id) = show
        .number("mal")
        .map(|id| ("idMal", id))
        .or_else(|| Some(("id", show.number("al")?)))
        .ok_or(Error::Nothing)?;
    let kind = if show.kind == Kind::Anime {
        "ANIME"
    } else {
        "MANGA"
    };
    let query = format!("query($id:Int){{Media({name}:$id,type:{kind}){{{fields}}}}}");
    let media = ask(web, &query, &json!({ "id": id }))?["Media"].take();
    media.is_object().then_some(media).ok_or(Error::Nothing)
}

pub(crate) fn page(web: &Web<'_>, show: &Show) -> Result<MediaDetail> {
    let media = one(web, show, ALL)?;
    let (title, others) = names(&media["title"], web.language);
    let mut page = detail(show, &title)?;
    page.english_title = others.first().cloned();
    page.other_titles = others;
    page.cover =
        text(&media["coverImage"]["extraLarge"]).or_else(|| text(&media["coverImage"]["large"]));
    page.banner = text(&media["bannerImage"]);
    page.description = text(&media["description"]).map(|text| without_tags(&text));
    page.status = match media["status"].as_str() {
        Some("RELEASING") => base::models::MediaStatus::Ongoing,
        Some("FINISHED") => base::models::MediaStatus::Completed,
        Some("HIATUS") => base::models::MediaStatus::Hiatus,
        Some("CANCELLED") => base::models::MediaStatus::Cancelled,
        _ => base::models::MediaStatus::Unknown,
    };
    page.genres = texts(&media["genres"]);
    page.studios = each(&media["studios"]["nodes"], |studio| text(&studio["name"]));
    let year = whole(&media["seasonYear"]).or_else(|| whole(&media["startDate"]["year"]));
    page.year = year.map(|year| year.to_string());
    page.mal_id = whole(&media["idMal"]);
    page.score = whole(&media["averageScore"]);
    page.format = text(&media["format"]).map(|name| capital(&name));
    page.duration_mins = whole(&media["duration"]);
    let next = &media["nextAiringEpisode"];
    page.next_episode = whole(&next["episode"]);
    page.airing_at = whole(&next["airingAt"])
        .and_then(|at| jiff::Timestamp::from_second(at).ok())
        .map(|at| at.to_string());
    let mut tags: Vec<base::models::Tag> = each(&media["tags"], |tag| {
        Some(base::models::Tag {
            name: text(&tag["name"])?,
            rank: Some(whole(&tag["rank"]).filter(|rank| *rank >= 50)?),
            is_spoiler: tag["isMediaSpoiler"] == true,
        })
    });
    tags.sort_by_key(|tag| std::cmp::Reverse(tag.rank));
    tags.truncate(20);
    page.tags = tags;
    page.start_date = date(&media["startDate"]);
    page.end_date = date(&media["endDate"]);
    page.source_material = text(&media["source"]).map(|name| capital(&name));
    page.country = text(&media["countryOfOrigin"]);
    page.popularity = whole(&media["popularity"]);
    page.favourites = whole(&media["favourites"]);
    page.native_title = text(&media["title"]["native"]);
    page.synonyms = texts(&media["synonyms"]);
    page.is_adult = media["isAdult"] == true;
    let count = match (show.kind, page.next_episode) {
        // Those that are out.
        (Kind::Anime, Some(next)) => Some(next - 1),
        (Kind::Anime, None) => whole(&media["episodes"]),
        _ => whole(&media["chapters"]),
    };
    page.episodes = number(show, count.unwrap_or(0));
    Ok(page)
}

pub(crate) fn genres(web: &Web<'_>) -> Result<Vec<String>> {
    Ok(texts(
        &ask(web, "{GenreCollection}", &json!({}))?["GenreCollection"],
    ))
}
