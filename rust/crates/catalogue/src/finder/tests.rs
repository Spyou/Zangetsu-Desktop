use std::sync::atomic::AtomicUsize;

use base::{
    fake::{Pages, website},
    http::Http,
    models::MediaType,
};
use serde_json::json;

use super::*;
use crate::{Sites, json::episode, order::entry};

/// Every source knows some titles, with a number of episodes each.
#[derive(Default)]
struct Made {
    sources: Vec<(Entry, Vec<(&'static str, usize)>)>,
    /// How long a source takes.
    wait: HashMap<&'static str, u64>,
    searches: AtomicUsize,
    plugin: Mutex<Option<nuvio::Wanted>>,
}

impl Made {
    fn with(mut self, entry: Entry, titles: &[(&'static str, usize)]) -> Self {
        self.sources.push((entry, titles.to_vec()));
        self
    }

    fn titles(&self, source: &str) -> sources::Result<&[(&'static str, usize)]> {
        if let Some(wait) = self.wait.get(source) {
            std::thread::sleep(Duration::from_millis(*wait));
        }
        match source {
            "broken" => Err(sources::Error::Wrong("It broke".into())),
            source => {
                let mut all = self.sources.iter();
                let found = all.find(|(entry, _)| entry.key == source);
                Ok(&found.ok_or(sources::Error::NotInstalled)?.1)
            }
        }
    }
}

impl Ask for Made {
    fn list(&self) -> sources::Result<Vec<Entry>> {
        Ok(self
            .sources
            .iter()
            .map(|(entry, _)| entry.clone())
            .collect())
    }

    fn find(&self, source: &str, words: &str) -> sources::Result<Vec<MediaItem>> {
        self.searches.fetch_add(1, Relaxed);
        let plain = titles::normalize(words);
        let titles = self.titles(source)?.iter();
        let found = titles.filter(|(title, _)| titles::normalize(title).contains(&plain));
        Ok(found
            .map(|(title, _)| MediaItem::new(source, MediaType::Anime, *title, *title))
            .collect())
    }

    fn episodes(&self, source: &str, url: &str, _: bool) -> sources::Result<Vec<Episode>> {
        let titles = self.titles(source)?;
        let count = titles.iter().find(|(title, _)| *title == url).unwrap().1;
        let show = Show::new(Kind::Anime, "x");
        Ok((1..=count as i64)
            .map(|number| Episode {
                url: format!("{source}/{url}/{number}"),
                ..episode(&show, number, format!("Episode {number}"))
            })
            .collect())
    }

    fn videos(
        &self,
        source: &str,
        episode: &str,
        found: &mut dyn FnMut(VideoSource) -> bool,
    ) -> sources::Result<()> {
        if source == "empty" {
            return Ok(());
        }
        for name in ["one", "two"] {
            let video = VideoSource {
                url: format!("{episode}/{name}"),
                ..VideoSource::default()
            };
            if !found(video) {
                break;
            }
        }
        Ok(())
    }

    fn plugin_videos(
        &self,
        _: &str,
        wanted: &nuvio::Wanted,
        _: &AtomicBool,
    ) -> sources::Result<Vec<VideoSource>> {
        *self.plugin.lock().unwrap() = Some(wanted.clone());
        Ok(vec![VideoSource {
            url: "plugin".into(),
            ..VideoSource::default()
        }])
    }
}

/// An anime with 12 episodes, called differently in each language.
fn setup(made: Made) -> (Finder, Arc<Made>, Pages) {
    let (address, pages) = website();
    let media = json!({ "data": { "Media": {
        "id": 9, "idMal": 1, "episodes": 12, "status": "FINISHED",
        "title": { "romaji": "Shingeki", "english": "Attack", "native": "進撃" },
    } } });
    pages.set("/anilist", media.to_string());
    let sites = Sites {
        anilist: format!("{address}/anilist"),
        mal: format!("{address}/mal"),
        tmdb: format!("{address}/tmdb"),
        tmdb_again: format!("{address}/tmdb"),
        anizip: format!("{address}/anizip"),
        simkl: format!("{address}/simkl"),
        ..Sites::default()
    };
    let store = Arc::new(Store::in_memory().unwrap());
    let catalogues = Arc::new(Catalogues::at(store.clone(), Http::new("test"), sites));
    let made = Arc::new(made);
    (Finder::new(store, catalogues, made.clone()), made, pages)
}

fn show() -> Show {
    Show::new(Kind::Anime, "mal:1")
}

fn want(number: i64) -> Want {
    Want {
        show: show(),
        number,
        dubbed: false,
    }
}

fn links(finder: &Finder, want: &Want) -> std::result::Result<Vec<String>, Missing> {
    let mut urls = Vec::new();
    let stop = AtomicBool::new(false);
    let end = finder.links(want, &stop, &mut |link| {
        urls.push(link.video.url);
        true
    });
    end.unwrap().map(|()| urls)
}

fn anime(key: &str) -> Entry {
    entry(key, MediaType::Anime)
}

#[test]
fn finds_a_title_whichever_name_a_source_uses() {
    let made = Made::default()
        .with(anime("a"), &[("Attack (2013)", 12)])
        .with(anime("b"), &[("進撃", 12)])
        .with(anime("broken"), &[])
        .with(
            anime("c"),
            &[("Shingeki Season 9 movie", 12), ("Other", 12)],
        );
    let (finder, made, _) = setup(made);
    let found = links(&finder, &want(3)).unwrap();
    assert_eq!(
        found,
        [
            "a/Attack (2013)/3/one",
            "a/Attack (2013)/3/two",
            "b/進撃/3/one",
            "b/進撃/3/two"
        ]
    );
    // The same one comes back at once, without a new search.
    let before = made.searches.load(Relaxed);
    assert_eq!(links(&finder, &want(3)).unwrap().len(), 2);
    assert_eq!(made.searches.load(Relaxed), before);
    assert_eq!(finder.matches().last(&show()).as_deref(), Some("a"));
}

#[test]
fn stops_when_the_first_link_is_enough() {
    let made = Made::default().with(anime("a"), &[("Attack", 12)]);
    let (finder, ..) = setup(made);
    let mut count = 0;
    let stop = AtomicBool::new(false);
    let end = finder.links(&want(1), &stop, &mut |_| {
        count += 1;
        false
    });
    assert!(end.unwrap().is_ok() && count == 1);
}

#[test]
fn only_the_chosen_source_is_asked() {
    let made = Made::default()
        .with(anime("a"), &[("Attack", 12)])
        .with(anime("b"), &[("Wrong one", 5)])
        .with(anime("c"), &[("Attack", 12)]);
    let (finder, ..) = setup(made);
    // "Wrong title?": the person picked one that has another name.
    let picked = MediaItem::new("b", MediaType::Anime, "Wrong one", "Wrong one");
    finder.pin(&show(), &picked, "Attack").unwrap();
    assert_eq!(links(&finder, &want(2)).unwrap()[0], "b/Wrong one/2/one");
    let missing = links(&finder, &want(9)).unwrap_err();
    assert_eq!(missing.chosen.as_deref(), Some("B"));
    assert!(missing.had_title && missing.to_string() == "B has no link for this episode");
    let all = finder.matches().by_hand();
    assert_eq!(all[0].1.title.as_deref(), Some("Attack"));
    finder.unpin(&show()).unwrap();
    assert_eq!(links(&finder, &want(9)).unwrap().len(), 4);

    // One source for everything.
    let order = finder.order();
    order.set_preferred(Kind::Anime, Some("c")).unwrap();
    assert_eq!(links(&finder, &want(5)).unwrap()[0], "c/Attack/5/one");
    order.set_preferred(Kind::Anime, Some("gone")).unwrap();
    assert_eq!(links(&finder, &want(6)).unwrap().len(), 4);

    let stop = AtomicBool::new(false);
    let pinned = finder.pin_source(&show(), "b", &stop).unwrap();
    assert!(pinned.show_url == "Wrong one");
}

#[test]
fn says_why_there_is_nothing() {
    let made = Made::default()
        .with(anime("broken"), &[])
        .with(anime("empty"), &[("Attack", 12)])
        .with(anime("short"), &[("Attack", 2)])
        .with(anime("other"), &[("Else", 2)]);
    let (finder, ..) = setup(made);
    let missing = links(&finder, &want(7)).unwrap_err();
    assert!(missing.had_title && !missing.no_sources);
    let why = |name: &str| {
        let mut reasons = missing.reasons.iter();
        reasons.find(|(other, _)| other == name).unwrap().1.clone()
    };
    assert_eq!(why("BROKEN"), Reason::Failed("It broke".into()));
    assert_eq!(why("EMPTY"), Reason::NoLinks);
    assert_eq!(why("SHORT"), Reason::NoEpisode);
    assert_eq!(why("OTHER"), Reason::NoTitle);
    assert_eq!(
        missing.to_string(),
        "No source has a link for this episode. BROKEN doesn't work right now"
    );
    let (finder, ..) = setup(Made::default().with(entry("m", MediaType::Manga), &[]));
    assert!(links(&finder, &want(1)).unwrap_err().no_sources);
}

#[test]
fn a_source_with_dead_links_is_left_out_for_that_episode() {
    let made = Made::default()
        .with(anime("a"), &[("Attack", 12)])
        .with(anime("b"), &[("Attack", 12)]);
    let (finder, ..) = setup(made);
    assert!(links(&finder, &want(1)).unwrap()[0].starts_with("a/"));
    finder.is_dead(&want(1), "a");
    assert_eq!(links(&finder, &want(1)).unwrap()[0], "b/Attack/1/one");
    finder.forget(&show());
    assert!(!links(&finder, &want(1)).unwrap().is_empty());
}

#[test]
fn a_page_gets_the_episodes_of_the_source() {
    let made = Made::default().with(anime("a"), &[("Attack", 10)]);
    let (finder, ..) = setup(made);
    let mut page = finder.inner.catalogues.detail(&show()).unwrap().found;
    assert_eq!(page.episodes.len(), 12);
    let stop = AtomicBool::new(false);
    let found = finder.fill(&show(), &mut page, false, &stop).unwrap();
    assert_eq!(found.unwrap().source_id, "a");
    assert_eq!(page.episodes.len(), 12);
    assert_eq!(page.episodes[11].unavailable.as_deref(), Some("Not on A"));
    assert_eq!(page.episodes[0].url, "zm://anime/mal:1/ep/1");
}

#[test]
fn manga_takes_the_chapters_of_the_source() {
    let made = Made::default()
        .with(anime("video"), &[("Attack", 12)])
        .with(entry("book", MediaType::Manga), &[("Attack", 3)]);
    let (finder, ..) = setup(made);
    let show = Show::new(Kind::Manga, "mal:1");
    let keys: Vec<String> = finder
        .sources(&show)
        .unwrap()
        .into_iter()
        .map(|entry| entry.key)
        .collect();
    assert_eq!(keys, ["book"]);
    let mut page = finder.inner.catalogues.detail(&show).unwrap().found;
    let stop = AtomicBool::new(false);
    let found = finder.fill(&show, &mut page, false, &stop).unwrap();
    assert!(found.is_ok());
    assert_eq!((page.source_id.as_str(), page.episodes.len()), ("book", 3));
    let last = finder.order().last_good(Kind::Manga);
    assert_eq!(last.as_deref(), Some("book"));
}

#[test]
fn plugins_get_the_numbers_of_tmdb() {
    let mut plugin = entry("nuvio:1", MediaType::Movie);
    plugin.family = Family::Nuvio;
    let (finder, made, pages) = setup(Made::default().with(plugin, &[]));
    let show = Show::new(Kind::Tv, "tmdb:7");
    let about = json!({ "name": "S", "seasons": [
        { "season_number": 0, "episode_count": 4 },
        { "season_number": 1, "episode_count": 10 },
        { "season_number": 2, "episode_count": 8 },
    ] });
    pages.set("/tmdb/tv/7", about.to_string());
    let want_series = Want {
        show: show.clone(),
        number: 13,
        dubbed: false,
    };
    // Plugins are only asked when the person chose one.
    assert!(links(&finder, &want_series).unwrap_err().no_sources);
    let stop = AtomicBool::new(false);
    finder.pin_source(&show, "nuvio:1", &stop).unwrap();
    assert_eq!(links(&finder, &want_series).unwrap(), ["plugin"]);
    let asked = made.plugin.lock().unwrap().clone().unwrap();
    assert_eq!((asked.tmdb_id, asked.episode), (7, Some((2, 3))));

    let mapping = json!({
        "mappings": { "themoviedb_id": 30, "type": "TV" },
        "episodes": { "5": { "seasonNumber": 4, "episodeNumber": 17 } },
    });
    pages.set("/anizip/mappings", mapping.to_string());
    finder
        .links_from(&want(5), "nuvio:1", &stop, &mut |_| true)
        .unwrap()
        .unwrap();
    let asked = made.plugin.lock().unwrap().clone().unwrap();
    assert_eq!((asked.tmdb_id, asked.episode), (30, Some((4, 17))));
}

#[test]
fn tells_which_sources_have_an_episode() {
    let mut made = Made::default()
        .with(anime("a"), &[("Attack", 12)])
        .with(anime("b"), &[("Attack", 2)])
        .with(anime("c"), &[]);
    made.wait.insert("a", 50);
    let (finder, ..) = setup(made);
    let found = Mutex::new(Vec::new());
    let stop = AtomicBool::new(false);
    finder
        .who_has(&want(5), &stop, &|entry, has| {
            found.lock().unwrap().push((entry.key.clone(), has.is_ok()));
        })
        .unwrap();
    let mut found = found.into_inner().unwrap();
    found.sort();
    assert_eq!(
        found,
        [("a".into(), true), ("b".into(), false), ("c".into(), false)]
    );
}
