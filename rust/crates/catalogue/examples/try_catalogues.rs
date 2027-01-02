//! Asks the real catalogues, without the app:
//!
//!     cargo run -p catalogue --example try_catalogues

use std::{sync::Arc, time::Instant};

use base::{http::Http, store::Store};
use catalogue::{
    Result,
    catalogues::Catalogues,
    choices::Provider,
    filters::{Filters, Sort},
    ids::{Kind, Show},
};

fn say<T>(what: &str, ask: impl FnOnce() -> Result<T>, text: impl FnOnce(&T) -> String) {
    let began = Instant::now();
    let answer = ask();
    let took = began.elapsed().as_secs_f32();
    match answer {
        Ok(answer) => println!("{what}: {} ({took:.1}s)", text(&answer)),
        Err(error) => println!("{what}: FAILED: {error} ({took:.1}s)"),
    }
}

fn main() -> std::result::Result<(), Box<dyn std::error::Error>> {
    let store = Arc::new(Store::in_memory()?);
    let all = Catalogues::new(store, Http::new("Mozilla/5.0"));
    for provider in Provider::ALL {
        all.choices().set_provider(provider)?;
        for kind in Kind::ALL {
            if !provider.is_for(kind) || kind == Kind::Tv {
                continue;
            }
            let name = format!("{} {}", provider.name(), kind.name());
            say(
                &format!("{name} home"),
                || all.home(kind),
                |home| {
                    let rows = home.found.iter();
                    let rows: Vec<String> = rows
                        .map(|row| format!("{} {}", row.title, row.items.len()))
                        .collect();
                    format!("from {}: {}", home.provider.name(), rows.join(", "))
                },
            );
            let words = if kind.is_film() { "dark" } else { "one piece" };
            say(
                &format!("{name} search"),
                || all.search(kind, words, &Filters::default(), 1, None),
                |found| {
                    let first = found.found.first();
                    let first = first.map(|item| (&item.title, &item.url, item.score));
                    format!(
                        "{} from {}: {first:?}",
                        found.found.len(),
                        found.provider.name()
                    )
                },
            );
        }
        let (kind, id) = if provider.is_for(Kind::Tv) {
            (Kind::Tv, "tmdb:1429")
        } else {
            (Kind::Anime, "mal:25777")
        };
        let show = Show::new(kind, id);
        say(
            &format!("{} page", provider.name()),
            || all.detail(&show),
            |page| {
                format!(
                    "from {}: {:?} {:?}, {} episodes, {:?}, {:?}",
                    page.provider.name(),
                    page.found.title,
                    page.found.year,
                    page.found.episodes.len(),
                    page.found.status,
                    page.found.other_titles,
                )
            },
        );
    }
    let filters = Filters {
        genres: vec!["Fantasy".into()],
        sort: Sort::Score,
        year: Some(2023),
        ..Filters::default()
    };
    for kind in [Kind::Anime, Kind::Manga, Kind::Tv] {
        say(
            &format!("{} by genre", kind.name()),
            || all.search(kind, "", &filters, 1, None),
            |found| {
                let titles = found.found.iter().take(3);
                format!("{:?}", titles.map(|item| &item.title).collect::<Vec<_>>())
            },
        );
    }
    let show = Show::new(Kind::Anime, "mal:25777");
    say(
        "seasons",
        || all.seasons(&show),
        |seasons| {
            let seasons = seasons.iter();
            let seasons: Vec<String> = seasons
                .map(|one| format!("{}. {} {}", one.number, one.title, one.url))
                .collect();
            seasons.join(" | ")
        },
    );
    let item = all.search(
        Kind::Tv,
        "attack on titan",
        &Filters::default(),
        1,
        Some(Provider::Tmdb),
    )?;
    if let Some(item) = item.found.first() {
        say(
            "anime of a series",
            || all.find_anime(item),
            |found| format!("{found:?}"),
        );
    }
    let mut page = all.detail(&show)?.found;
    say(
        "episodes",
        || {
            all.describe(&show, &mut page.episodes);
            Ok(())
        },
        |()| String::new(),
    );
    println!("{:?}", page.episodes.first());
    println!("{} genres", all.genres(Kind::Anime).len());
    Ok(())
}
