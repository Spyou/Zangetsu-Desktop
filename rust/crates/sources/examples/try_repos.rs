//! Tries real repos with the real engines, without the app. Names no repo: the
//! links come from a file, one on each line.
//!
//!     ENGINES=folder cargo run -p sources --example try_repos -- links.txt [name of a source]...
//!
//! It adds every repo. Of the sources with one of the names it installs each
//! and asks it for its page, a title and, with `LINKS=1`, that title's links.

use std::{sync::Arc, time::Instant};

use account::secrets::SecretFile;
use base::{
    models::{MediaDetail, MediaItem},
    store::Store,
};
use sources::{
    Result, Row,
    all::{All, Folders},
    extensions::Flavor,
    shelf::MAIN,
    zangetsu::Audio,
};

type Anyhow = std::result::Result<(), Box<dyn std::error::Error>>;

fn report(name: &str, what: &str, began: Instant, result: &Result<String>) {
    let took = began.elapsed().as_secs_f32();
    match result {
        Ok(text) => println!("  {name}: {what}: {text} ({took:.1}s)"),
        Err(error) => println!("  {name}: {what}: FAILED: {error} ({took:.1}s)"),
    }
}

/// Page, title and links of one source.
fn walk(
    name: &str,
    home: impl Fn() -> Result<Vec<Row>>,
    detail: impl Fn(&MediaItem) -> Result<MediaDetail>,
    open: impl Fn(&str) -> Result<usize>,
) {
    let began = Instant::now();
    let rows = home();
    let count = |rows: &Vec<Row>| rows.iter().map(|row| row.items.len()).sum::<usize>();
    let text = rows
        .as_ref()
        .map(|rows| format!("{} rows, {} titles", rows.len(), count(rows)));
    let first = rows
        .as_ref()
        .ok()
        .and_then(|rows| rows.first()?.items.first().cloned());
    report(name, "page", began, &text.map_err(wrong));
    let Some(item) = first else { return };
    let began = Instant::now();
    let found = detail(&item);
    let text = found
        .as_ref()
        .map(|found| format!("{:?} with {} episodes", found.title, found.episodes.len()));
    report(name, "title", began, &text.map_err(wrong));
    let Some(episode) = found
        .ok()
        .and_then(|found| found.episodes.into_iter().next())
    else {
        return;
    };
    let began = Instant::now();
    let found = open(&episode.url).map(|count| format!("{count} links or pages"));
    report(name, "links", began, &found);
}

fn wrong(error: &sources::Error) -> sources::Error {
    sources::Error::Wrong(error.to_string())
}

fn main() -> Anyhow {
    let mut arguments = std::env::args().skip(1);
    let links = std::fs::read_to_string(arguments.next().ok_or("name the file with the links")?)?;
    let names: Vec<String> = arguments.map(|name| name.to_lowercase()).collect();
    let wanted = |name: &str| names.contains(&name.to_lowercase());
    let folder = tempfile::tempdir()?;
    let all = All::new(
        Arc::new(Store::in_memory()?),
        Arc::new(SecretFile::new(folder.path().join("secrets"))),
        Folders {
            files: folder.path().join("files"),
            data: folder.path().join("data"),
            programs: std::env::var_os("ENGINES").unwrap_or_default().into(),
        },
        "Mozilla/5.0",
        |event| println!("  event: {event:?}"),
    )?;
    for link in links.lines().filter(|line| line.contains("://")) {
        let began = Instant::now();
        let kind = all.add(MAIN, link).map(|kind| format!("{kind:?}"));
        // Only the site: a link can hold a private code.
        let site = link.split('/').nth(2).unwrap_or_default();
        report(site, "repo", began, &kind);
    }
    for repo in all.zangetsu.repos(MAIN)? {
        println!("Zangetsu: {} sources", repo.data.sources.len());
        for offer in repo.data.sources.iter().filter(|offer| wanted(&offer.name)) {
            let began = Instant::now();
            let done = all.zangetsu.install(MAIN, &repo.url, offer);
            report(&offer.name, "install", began, &done.map(|()| "done".into()));
            let Ok(source) = all.zangetsu.open(&repo.url, &offer.id) else {
                continue;
            };
            walk(
                &offer.name,
                || Ok(source.home(Audio::Sub)?.unwrap_or_default()),
                |item| source.detail(&item.url, Audio::Sub),
                |url| Ok(source.videos(url, false)?.len()),
            );
        }
    }
    for repo in all.mangayomi.repos(MAIN)? {
        println!("Mangayomi: {} sources", repo.data.len());
        for offer in repo.data.iter().filter(|offer| wanted(&offer.name)) {
            let began = Instant::now();
            let done = all.mangayomi.install(MAIN, &repo.url, offer);
            report(&offer.name, "install", began, &done.map(|()| "done".into()));
            let Ok(source) = all.mangayomi.open(&repo.url, &offer.key(&repo.url)) else {
                continue;
            };
            walk(
                &offer.name,
                || source.home(),
                |item| source.detail(&item.url),
                |url| match offer.item_type {
                    0 => Ok(source.pages(url)?.len()),
                    1 => Ok(source.videos(url)?.len()),
                    _ => Ok(source.text("", url)?.len()),
                },
            );
        }
    }
    for repo in all.cloudstream.repos(MAIN)? {
        println!("CloudStream: {} extensions", repo.data.plugins.len());
        for plugin in repo
            .data
            .plugins
            .iter()
            .filter(|plugin| wanted(&plugin.name))
        {
            let began = Instant::now();
            let done = all.cloudstream.install(MAIN, &repo.url, plugin);
            report(
                &plugin.name,
                "install",
                began,
                &done.map(|()| "done".into()),
            );
        }
    }
    for source in all.cloudstream.sources()? {
        walk(
            &source.key,
            || source.home(),
            |item| Ok(source.detail(&item.url, false)?.0),
            |url| Ok(source.videos(url, |_| true)?.len()),
        );
    }
    for flavor in [Flavor::Aniyomi, Flavor::Mihon] {
        for repo in all.extensions.repos(MAIN, flavor)? {
            println!("{flavor:?}: {} extensions", repo.data.len());
            for offer in &repo.data {
                let name = offer
                    .name
                    .split_once(": ")
                    .map_or(&*offer.name, |(_, name)| name);
                if !wanted(name) {
                    continue;
                }
                let began = Instant::now();
                let done = all.extensions.install(MAIN, flavor, &repo.url, offer);
                report(name, "install", began, &done.map(|()| "done".into()));
            }
        }
        for package in all.extensions.installed(MAIN, flavor)? {
            // One language is enough.
            let Some(first) = package.data.loaded.first() else {
                continue;
            };
            let source = all.extensions.open(flavor, first.id)?;
            walk(
                &source.about.name,
                || source.home(),
                |item| source.detail(&item.url),
                |url| match flavor {
                    Flavor::Aniyomi => Ok(source.videos(url)?.len()),
                    Flavor::Mihon => {
                        let pages = source.pages(url)?;
                        let first = pages
                            .first()
                            .map(|page| source.image(&page.url))
                            .transpose()?;
                        println!("  first page: {} bytes", first.unwrap_or_default().len());
                        Ok(pages.len())
                    }
                },
            );
        }
    }
    Ok(())
}
