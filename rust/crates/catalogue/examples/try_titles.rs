//! Looks for titles of the catalogues on real sources, without the app. Names
//! no repo: the links come from a file, one on each line.
//!
//!     ENGINES=folder cargo run -p catalogue --example try_titles -- links.txt \
//!         "name of a source,another one" zm://manga/mal:13...
//!
//! It asks for episodes or chapters, and never for links.

use std::{
    sync::{Arc, atomic::AtomicBool},
    time::Instant,
};

use account::secrets::SecretFile;
use base::{http::Http, store::Store};
use catalogue::{
    catalogues::Catalogues,
    choices::Language,
    finder::{Finder, Installed},
    ids::Show,
};
use sources::{
    all::{All, Folders},
    extensions::Flavor,
    shelf::MAIN,
};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut arguments = std::env::args().skip(1);
    let links = std::fs::read_to_string(arguments.next().ok_or("name the file with the links")?)?;
    let names = arguments.next().ok_or("name the sources")?.to_lowercase();
    let names: Vec<&str> = names.split(',').collect();
    let wanted = |name: &str| names.contains(&name.to_lowercase().as_str());
    let folder = tempfile::tempdir()?;
    let store = Arc::new(Store::in_memory()?);
    let all = Arc::new(All::new(
        store.clone(),
        Arc::new(SecretFile::new(folder.path().join("secrets"))),
        Folders {
            files: folder.path().join("files"),
            data: folder.path().join("data"),
            programs: std::env::var_os("ENGINES").unwrap_or_default().into(),
        },
        "Mozilla/5.0",
        |_| {},
    )?);
    for link in links.lines().filter(|line| line.contains("://")) {
        if let Err(error) = all.add(MAIN, link) {
            println!("a repo failed: {error}");
        }
    }
    for repo in all.zangetsu.repos(MAIN)? {
        for offer in repo.data.sources.iter().filter(|one| wanted(&one.name)) {
            all.zangetsu.install(MAIN, &repo.url, offer)?;
        }
    }
    for repo in all.mangayomi.repos(MAIN)? {
        for offer in repo.data.iter().filter(|one| wanted(&one.name)) {
            all.mangayomi.install(MAIN, &repo.url, offer)?;
        }
    }
    for repo in all.cloudstream.repos(MAIN)? {
        for plugin in repo.data.plugins.iter().filter(|one| wanted(&one.name)) {
            all.cloudstream.install(MAIN, &repo.url, plugin)?;
        }
    }
    for flavor in [Flavor::Aniyomi, Flavor::Mihon] {
        for repo in all.extensions.repos(MAIN, flavor)? {
            for offer in &repo.data {
                let name = offer.name.split_once(": ");
                if wanted(name.map_or(&*offer.name, |(_, name)| name)) {
                    all.extensions.install(MAIN, flavor, &repo.url, offer)?;
                }
            }
        }
    }
    for setting in ["manga", "aniyomi", "mangayomi", "cloudstream"] {
        let key = format!("{setting}_lang_prefs.enabledLangs");
        base::settings::Settings::new(&store).set(&key, &["en"])?;
    }
    println!("{} sources", all.list(MAIN)?.len());
    let catalogues = Arc::new(Catalogues::new(store.clone(), Http::new("Mozilla/5.0")));
    let profile = MAIN.to_owned();
    let ask = Arc::new(Installed {
        all: all.clone(),
        profile,
    });
    let finder = Finder::new(store, catalogues.clone(), ask);
    let stop = AtomicBool::new(false);
    for url in arguments {
        let show = Show::from_url(&url).ok_or("this isn't an address of a title")?;
        for language in [Language::Romaji, Language::English, Language::Native] {
            catalogues.choices().set_language(language)?;
            catalogues.forget();
            let mut page = catalogues.detail(&show)?.found;
            println!("{:?}, from {:?}", page.title, finder.sources(&show)?.len());
            for entry in finder.sources(&show)? {
                finder.matches().forget(&show, &entry.key)?;
                finder.forget(&show);
                let began = Instant::now();
                let found = finder.pin_source(&show, &entry.key, &stop)?;
                let end = finder.fill(&show, &mut page, false, &stop)?;
                println!(
                    "  {}: {:?}, {} ({:.1}s)",
                    entry.name,
                    found.show_title,
                    match end {
                        Ok(_) => format!("{} episodes or chapters", page.episodes.len()),
                        Err(missing) => format!("{missing} {:?}", missing.reasons),
                    },
                    began.elapsed().as_secs_f32()
                );
                finder.matches().forget(&show, &entry.key)?;
            }
            finder.unpin(&show)?;
            let began = Instant::now();
            let end = finder.fill(&show, &mut page, false, &stop)?;
            let found = end.map(|found| (found.source_id, found.show_title));
            println!("  auto: {found:?} ({:.1}s)", began.elapsed().as_secs_f32());
        }
    }
    all.stop();
    Ok(())
}
