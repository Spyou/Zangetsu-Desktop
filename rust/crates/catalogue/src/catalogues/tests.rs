use base::fake::{Pages, website};
use serde_json::{Value, json};

use super::*;
use crate::choices::Language;

fn setup() -> (Catalogues, Pages, Arc<Store>) {
    let (address, pages) = website();
    let sites = Sites {
        anilist: format!("{address}/anilist"),
        mal: format!("{address}/mal"),
        tmdb: format!("{address}/tmdb"),
        tmdb_again: format!("{address}/tmdb2"),
        simkl: format!("{address}/simkl"),
        simkl_lists: format!("{address}/lists"),
        anizip: format!("{address}/anizip"),
    };
    let store = Arc::new(Store::in_memory().unwrap());
    let all = Catalogues::at(store.clone(), Http::new("test"), sites);
    (all, pages, store)
}

fn media() -> Value {
    json!({ "id": 9, "idMal": 1, "episodes": 12, "genres": ["Action"], "averageScore": 84,
            "title": { "romaji": "Shingeki", "english": "Attack", "native": "進撃" },
            "synonyms": ["SnK"], "description": "One<br>Two",
            "nextAiringEpisode": { "episode": 4, "airingAt": 1_798_000_000 } })
}

fn mal_list() -> String {
    json!({ "data": [{ "node": {
        "id": 1, "title": "Shingeki", "media_type": "tv", "mean": 8.5,
        "start_date": "2013-04-07", "alternative_titles": { "en": "Attack", "ja": "進撃" },
    } }, { "node": { "id": 2, "title": "Adults", "nsfw": "black" } }] })
    .to_string()
}

#[test]
fn shows_titles_in_the_chosen_language() {
    let (all, pages, _) = setup();
    let page = json!({ "media": [media()] });
    pages.set("/anilist", json!({ "data": { "r0": page } }).to_string());
    let home = all.home(Kind::Anime).unwrap();
    assert!(!home.stand_in && home.provider == Provider::AniList);
    let item = &home.found[0].items[0];
    assert_eq!((&*item.title, &*item.id), ("Shingeki", "mal:1"));
    assert_eq!(item.shown.other_titles, ["Attack", "進撃"]);
    // It is there at once next time, also without a connection.
    let (saved, _) = all.saved_home(Kind::Anime).unwrap();
    assert_eq!(saved[0].items[0].title, "Shingeki");
    all.choices().set_language(Language::Native).unwrap();
    assert!(all.saved_home(Kind::Anime).is_none());
    let home = all.home(Kind::Anime).unwrap();
    let item = &home.found[0].items[0];
    assert_eq!(item.title, "進撃");
    assert_eq!(item.shown.other_titles, ["Shingeki", "Attack"]);
    let asked = pages.asked();
    assert!(asked[0].contains("isAdult:false"), "{asked:?}");
}

#[test]
fn the_other_catalogue_helps_out() {
    let (all, pages, _) = setup();
    for path in ["/mal/anime/ranking", "/mal/anime"] {
        pages.set(path, mal_list());
    }
    let home = all.home(Kind::Anime).unwrap();
    assert!(home.stand_in && home.provider == Provider::Mal);
    assert_eq!(home.found[0].items.len(), 1, "nothing for adults");
    assert!(all.saved_home(Kind::Anime).is_none());
    // Its rows go on where they began.
    let row = home.found[0].more.clone().unwrap();
    assert!(row.starts_with("mal|"), "{row}");
    assert_eq!(all.more(Kind::Anime, &row, 2).unwrap().len(), 1);
    let none = Filters::default();
    let found = all.search(Kind::Anime, "attack", &none, 1, None).unwrap();
    assert_eq!(found.found[0].english_title.as_deref(), Some("Attack"));
    // Only AniList knows genres, so nobody can answer that now.
    let action = Filters {
        genres: vec!["Action".into()],
        ..none
    };
    let prefer = Some(Provider::Mal);
    assert!(all.search(Kind::Anime, "", &action, 1, prefer).is_err());
}

#[test]
fn a_page_knows_every_name() {
    let (all, pages, _) = setup();
    let answer = json!({ "data": { "Media": media() } });
    pages.set("/anilist", answer.to_string());
    let show = Show::new(Kind::Anime, "mal:1");
    let page = all.detail(&show).unwrap().found;
    assert_eq!(page.description.as_deref(), Some("One\n\nTwo"));
    assert_eq!((page.episodes.len(), page.next_episode), (3, Some(4)));
    let known = all.about(&show).unwrap();
    for name in ["Attack", "進撃", "SnK"] {
        assert!(known.other_titles.contains(&name.to_owned()), "{known:?}");
    }
}

#[test]
fn films_come_from_tmdb() {
    let (all, pages, _) = setup();
    let list = json!({ "results": [
        { "id": 5, "media_type": "tv", "name": "S", "genre_ids": [16], "vote_average": 7.25 },
        { "id": 6, "media_type": "person", "name": "P" },
        { "id": 7, "media_type": "movie", "title": "F", "original_title": "G" },
    ] });
    // The first address is blocked here.
    pages.set("/tmdb/search/multi", list.to_string());
    let found = all
        .search(Kind::Movie, "s", &Filters::default(), 1, None)
        .unwrap();
    let urls: Vec<&str> = found.found.iter().map(|item| &*item.url).collect();
    assert_eq!(urls, ["zm://tv/tmdb:5", "zm://movie/tmdb:7"]);
    assert_eq!(found.found[0].genres, ["Animation"]);
    assert_eq!(found.found[0].score, Some(73));
    assert!(pages.asked()[0].contains("query=s"));

    let about = json!({ "name": "S", "first_air_date": "2020-01-02", "seasons": [
        { "season_number": 2, "episode_count": 1 }, { "season_number": 0, "episode_count": 5 },
        { "season_number": 1, "episode_count": 2 } ],
        "external_ids": { "imdb_id": "tt1" } });
    pages.set("/tmdb/tv/5", about.to_string());
    let season =
        json!({ "episodes": [{ "episode_number": 1, "name": "Last", "still_path": "/p" }] });
    pages.set("/tmdb/tv/5/season/2", season.to_string());
    let show = Show::new(Kind::Tv, "tmdb:5");
    let mut page = all.detail(&show).unwrap().found;
    let names: Vec<&str> = page.episodes.iter().map(|one| &*one.title).collect();
    assert_eq!(names, ["S1 · E1", "S1 · E2", "S2 · E1"]);
    assert_eq!(all.about(&show).unwrap().seasons, [(1, 2), (2, 1)]);
    all.describe(&show, &mut page.episodes);
    assert_eq!(page.episodes[2].meta_title.as_deref(), Some("Last"));
    assert!(page.episodes[2].thumbnail.as_ref().unwrap().ends_with("/p"));
}

#[test]
fn simkl_stands_in_for_films() {
    let (all, pages, _) = setup();
    let list = json!([{ "title": "F", "ids": { "tmdb": "7" }, "poster": "1/2" }]);
    pages.set("/lists/movies/week_100.json", list.to_string());
    let home = all.home(Kind::Tv).unwrap();
    assert!(home.stand_in && home.found.len() == 1);
    assert_eq!(home.found[0].items[0].url, "zm://movie/tmdb:7");
    let id = json!([{ "ids": { "simkl": 99 } }]);
    pages.set("/simkl/search/id", id.to_string());
    pages.set(
        "/simkl/tv/99",
        json!({ "title": "S", "total_episodes": 3 }).to_string(),
    );
    let page = all.detail(&Show::new(Kind::Tv, "tmdb:8")).unwrap().found;
    assert_eq!((&*page.title, page.episodes.len()), ("S", 3));
}

#[test]
fn an_anime_of_tmdb_is_saved_as_the_anime() {
    let (all, pages, store) = setup();
    let about = json!({ "name": "Attack", "original_name": "進撃", "first_air_date": "2013-04-07",
                        "genres": [{ "id": 16 }], "origin_country": ["JP"],
                        "number_of_seasons": 4 });
    pages.set("/tmdb/tv/1429", about.to_string());
    let mapping = json!({ "titles": { "en": "Attack" }, "episodeCount": 25,
        "mappings": { "themoviedb_id": "1429", "type": "TV", "mal_id": 1, "anilist_id": 9 } });
    pages.set("/anizip/mappings", mapping.to_string());
    pages.set(
        "/anilist",
        json!({ "data": { "Media": media() } }).to_string(),
    );
    let show = Show::new(Kind::Tv, "tmdb:1429");
    let mut item = MediaItem::new(SOURCE, MediaType::Movie, show.url(), "Attack");
    item.tmdb_id = Some(1429);
    assert_eq!(anime_links::to_save(&store, &item), item);
    let found = all.find_anime(&item).unwrap().unwrap();
    assert_eq!(found.url(), "zm://anime/mal:1");
    let saved = anime_links::to_save(&store, &item);
    assert_eq!((&*saved.title, saved.kind), ("Shingeki", MediaType::Anime));
    assert_eq!((saved.mal_id, saved.tmdb_id), (Some(1), Some(1429)));
    // Episode 13 would be in another season there.
    let at = |number| anime_links::episode_to_save(&store, &show, number);
    assert_eq!((at(12), at(13)), (Some((found, 12)), None));
    // It isn't asked again.
    pages.asked();
    all.find_anime(&item).unwrap();
    assert!(pages.asked().is_empty());
    // One that isn't from Japan stays.
    let cartoon = json!({ "name": "C", "genres": [{ "id": 16 }], "origin_country": ["US"] });
    pages.set("/tmdb/tv/3", cartoon.to_string());
    let item = MediaItem::new(SOURCE, MediaType::Movie, "zm://tv/tmdb:3", "C");
    assert_eq!(all.find_anime(&item).unwrap(), None);
}

#[test]
fn lists_the_seasons_of_an_anime() {
    let (all, pages, _) = setup();
    let entry = |id: i64, title: &str| {
        json!({ "id": id, "idMal": id * 10, "format": "TV",
                                               "title": { "romaji": title } })
    };
    let edge = |how: &str, node: Value| json!({ "relationType": how, "node": node });
    let with = |mut entry: Value, edges: Vec<Value>| {
        entry["relations"] = json!({ "edges": edges });
        entry
    };
    let mut film = entry(8, "Film");
    film["format"] = "MOVIE".into();
    let third = with(entry(3, "Three"), vec![edge("PREQUEL", entry(2, "Two"))]);
    let first = with(entry(1, "One"), vec![edge("SEQUEL", entry(2, "Two"))]);
    let this = with(
        entry(2, "Two"),
        vec![
            edge("SEQUEL", film),
            edge("SEQUEL", third),
            edge("PREQUEL", first),
        ],
    );
    pages.set("/anilist", json!({ "data": { "Media": this } }).to_string());
    let show = Show::new(Kind::Anime, "mal:20");
    let seasons = all.seasons(&show).unwrap();
    let names: Vec<_> = seasons
        .iter()
        .map(|one| (one.number, &*one.title, one.is_this))
        .collect();
    assert_eq!(
        names,
        [(1, "One", false), (2, "Two", true), (3, "Three", false)]
    );
    assert_eq!(seasons[2].url, "zm://anime/mal:30");
    // One question was enough for all, and the others know it now.
    let asked = pages.asked();
    let asked = asked.iter().filter(|one| one.starts_with("/anilist"));
    assert_eq!(asked.count(), 1);
    let other = all.seasons(&Show::new(Kind::Anime, "mal:30")).unwrap();
    assert!(other[2].is_this && other.len() == 3);
}

#[test]
fn finds_the_catalogue_title_of_a_source() {
    let (all, pages, _) = setup();
    let page = json!({ "data": { "Page": { "media": [media()] } } });
    pages.set("/anilist", page.to_string());
    let item = |title: &str| MediaItem::new("cs:A", MediaType::Anime, "/x", title);
    let found = all.of_source(&item("進撃")).unwrap().unwrap();
    assert_eq!(found.id, "mal:1");
    assert_eq!(all.of_source(&item("Attack Season 2")).unwrap(), None);
}
