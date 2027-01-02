//! Nuvio plugins: each gives links for a movie or an episode of TMDB. They come
//! in repos, and a repo is installed as a whole.

use std::{
    collections::HashMap,
    sync::{
        Arc, Mutex, PoisonError,
        atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed},
    },
    time::{Duration, Instant},
};

use base::{
    http::Http,
    models::{AudioKind, Container, Headers, Subtitle, VideoSource},
    settings::Settings,
};
use md5::{Digest, Md5};
use scripts::{
    nuvio::{LONGEST, Plugin, run},
    web::Web,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use url::Url;

use crate::{
    Error, Result,
    shelf::{Installed, Kind, Repo, Shelf, hash},
    web_link,
};

const KIND: Kind = Kind::Nuvio;
const MOST_BYTES: usize = 2 << 20;
const DOWNLOADS: usize = 5;
/// The plugins are written for this one, and we run them the same way.
const PLATFORM: &str = "android";
/// A plugin that gave links a moment ago is asked first.
const RECENT: Duration = Duration::from_secs(600);

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct About {
    pub name: String,
    pub version: String,
    pub description: Option<String>,
    /// Plugins that couldn't be downloaded.
    #[serde(default)]
    pub failed: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Scraper {
    pub id: String,
    pub name: String,
    pub version: String,
    pub filename: String,
    pub description: Option<String>,
    #[serde(default = "both")]
    pub supported_types: Vec<String>,
    /// The repo can switch a plugin off for everybody.
    #[serde(default = "yes")]
    pub enabled: bool,
    #[serde(default)]
    pub has_settings: bool,
    pub logo: Option<String>,
    #[serde(default)]
    pub content_language: Vec<String>,
    pub supported_platforms: Option<Vec<String>>,
    pub disabled_platforms: Option<Vec<String>>,
}

fn both() -> Vec<String> {
    vec!["movie".into(), "tv".into()]
}

fn yes() -> bool {
    true
}

/// "movie" or "tv", for all the words that repos use.
fn plain_type(name: &str) -> Option<&'static str> {
    match name.trim().to_lowercase().as_str() {
        "movie" | "movies" | "film" => Some("movie"),
        "series" | "show" | "shows" | "tv" => Some("tv"),
        _ => None,
    }
}

impl Scraper {
    fn runs_here(&self) -> bool {
        let has = |list: &Option<Vec<String>>| {
            let list = list.as_ref()?;
            Some(list.iter().any(|name| name.eq_ignore_ascii_case(PLATFORM)))
        };
        has(&self.supported_platforms).unwrap_or(true)
            && !has(&self.disabled_platforms).unwrap_or(false)
    }

    fn gives(&self, kind: &str) -> bool {
        self.supported_types
            .iter()
            .any(|name| plain_type(name) == Some(kind))
    }
}

/// What to look for, by TMDB's numbers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Wanted {
    pub tmdb_id: i64,
    /// Season and episode. `None` is a movie.
    pub episode: Option<(i64, i64)>,
}

impl Wanted {
    fn kind(&self) -> &'static str {
        if self.episode.is_some() {
            "tv"
        } else {
            "movie"
        }
    }
}

/// What one plugin gave.
pub struct Found {
    pub repo: String,
    pub plugin: String,
    pub links: Result<Vec<VideoSource>>,
}

fn manifest_link(link: &str) -> Result<Url> {
    let link = link.trim();
    let mut url = if link.contains("://") {
        web_link(link)?
    } else {
        web_link(&format!("https://{link}"))?
    };
    url.set_fragment(None);
    let path = url.path().trim_end_matches('/').to_owned();
    if !path.ends_with("/manifest.json") {
        url.set_path(&format!("{path}/manifest.json"));
    }
    Ok(url)
}

fn read_manifest(text: &[u8]) -> Result<(About, Vec<Scraper>)> {
    let wrong = || Error::Wrong("This link isn't a Nuvio repo".into());
    let value: Value = serde_json::from_slice(text).map_err(|_| wrong())?;
    let about: About = serde_json::from_value(value.clone()).map_err(|_| wrong())?;
    let scrapers: Vec<Scraper> = value["scrapers"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|scraper| serde_json::from_value(scraper.clone()).ok())
        .filter(Scraper::runs_here)
        .collect();
    if scrapers.is_empty() {
        return Err(Error::Wrong("This repo has no plugins for this app".into()));
    }
    Ok((about, scrapers))
}

/// The name of a plugin in the source picker and in backups, as on the phones.
pub fn source_id(repo: &str, id: &str) -> String {
    let hash = Md5::digest(format!("{}:{id}", repo.to_lowercase()));
    let hash: String = hash.iter().map(|byte| format!("{byte:02x}")).collect();
    format!("nuvio:{hash}")
}

pub struct Nuvio {
    shelf: Shelf,
    http: Http,
    web: Arc<Web>,
    /// How long a plugin took when it last gave links.
    recent: Mutex<HashMap<(String, String), (Instant, Duration)>>,
}

impl Nuvio {
    pub fn new(shelf: Shelf, http: Http, web: Arc<Web>) -> Self {
        Self {
            shelf,
            http,
            web,
            recent: Mutex::default(),
        }
    }

    fn download(&self, url: &str) -> Result<Vec<u8>> {
        let bytes = self.http.get(url, &[("Cache-Control", "no-cache")])?;
        if bytes.len() > MOST_BYTES {
            return Err(Error::Wrong("The file is too large".into()));
        }
        Ok(bytes)
    }

    pub fn add_repo(&self, profile: &str, link: &str) -> Result<About> {
        self.shelf.check_own(profile)?;
        let url = manifest_link(link)?;
        let known = self.repos(profile)?;
        if known.iter().any(|repo| repo.url == url.as_str()) {
            return Err(Error::Known);
        }
        self.install(&url, Some(profile))
    }

    /// Reads the repo and downloads its plugins. `profile` gets all of them.
    /// Without one, whoever has the repo gets the new ones.
    fn install(&self, url: &Url, profile: Option<&str>) -> Result<About> {
        let (mut about, scrapers) = read_manifest(&self.download(url.as_str())?)?;
        let next = AtomicUsize::new(0);
        let codes: Vec<Mutex<Option<String>>> = scrapers.iter().map(|_| Mutex::new(None)).collect();
        std::thread::scope(|scope| {
            for _ in 0..DOWNLOADS.min(scrapers.len()) {
                scope.spawn(|| {
                    while let Some(index) =
                        Some(next.fetch_add(1, Relaxed)).filter(|index| *index < scrapers.len())
                    {
                        let code = url
                            .join(&scrapers[index].filename)
                            .ok()
                            .and_then(|url| web_link(url.as_str()).ok())
                            .and_then(|url| self.download(url.as_str()).ok())
                            .and_then(|code| String::from_utf8(code).ok())
                            .filter(|code| !code.trim().is_empty());
                        *codes[index].lock().unwrap_or_else(PoisonError::into_inner) = code;
                    }
                });
            }
        });
        let repo = url.as_str();
        let known: Vec<Installed<Scraper>> = self.shelf.all_sources(KIND)?;
        let known = |id: &str| known.iter().any(|old| old.repo == repo && old.id == id);
        about.failed = Vec::new();
        let mut good = Vec::new();
        for (scraper, code) in scrapers.iter().zip(codes) {
            match code.into_inner().unwrap_or_else(PoisonError::into_inner) {
                Some(code) => good.push((scraper, code)),
                None => about.failed.push(scraper.name.clone()),
            }
        }
        if good.is_empty() {
            return Err(Error::Wrong(
                "No plugin of this repo could be downloaded".into(),
            ));
        }
        let users = match profile {
            Some(profile) => {
                self.shelf.put_repo(profile, KIND, repo, &about)?;
                vec![profile.to_owned()]
            }
            None => {
                self.shelf.refresh_repo(KIND, repo, &about)?;
                self.shelf.users(KIND, repo)?
            }
        };
        for (scraper, code) in good {
            self.shelf.write_code(KIND, repo, &scraper.id, &code)?;
            if profile.is_none() && known(&scraper.id) {
                self.shelf.update_source(KIND, repo, &scraper.id, scraper)?;
                continue;
            }
            for user in &users {
                self.shelf
                    .put_source(user, KIND, repo, &scraper.id, scraper)?;
            }
        }
        for old in self.shelf.all_sources::<Scraper>(KIND)? {
            if old.repo == repo && !scrapers.iter().any(|scraper| scraper.id == old.id) {
                self.shelf.drop_source(KIND, repo, &old.id)?;
            }
        }
        Ok(about)
    }

    pub fn repos(&self, profile: &str) -> Result<Vec<Repo<About>>> {
        self.shelf.repos(profile, KIND)
    }

    /// Reads a repo again. What can't be downloaded keeps its old version.
    pub fn refresh_repo(&self, url: &str) -> Result<About> {
        self.install(&web_link(url)?, None)
    }

    pub fn remove_repo(&self, profile: &str, url: &str) -> Result<()> {
        for plugin in self.plugins(profile)? {
            if plugin.repo == url {
                self.shelf.remove_source(profile, KIND, url, &plugin.id)?;
            }
        }
        self.shelf.remove_repo(profile, KIND, url)
    }

    pub fn plugins(&self, profile: &str) -> Result<Vec<Installed<Scraper>>> {
        self.shelf.sources(profile, KIND)
    }

    pub fn set_on(&self, profile: &str, repo: &str, id: &str, on: bool) -> Result<()> {
        self.shelf.set_on(profile, KIND, repo, id, on)
    }

    fn settings_key(repo: &str, id: &str) -> String {
        format!("nuvio.settings.{}", hash(&format!("{repo}\n{id}")))
    }

    /// May hold passwords, so these never go into a backup as they are.
    pub fn settings(&self, repo: &str, id: &str) -> Value {
        Settings::new(self.shelf.store())
            .get(&Self::settings_key(repo, id))
            .unwrap_or_else(|| json!({}))
    }

    pub fn save_settings(&self, repo: &str, id: &str, settings: &Value) -> Result<()> {
        Ok(Settings::new(self.shelf.store()).set(&Self::settings_key(repo, id), settings)?)
    }

    /// The fields of the plugin's own settings.
    pub fn settings_fields(&self, repo: &str, id: &str) -> Result<Vec<Value>> {
        let (settings, code) = (
            self.settings(repo, id),
            self.shelf.read_code(KIND, repo, id)?,
        );
        let plugin = Plugin {
            id,
            code: &code,
            settings: &settings,
            tmdb_key: None,
        };
        let stop = AtomicBool::new(false);
        let fields = run(&plugin, "onSettings", &json!([]), &self.web, LONGEST, &stop)?;
        let Value::Array(mut fields) = fields else {
            return Ok(Vec::new());
        };
        fields.retain(Value::is_object);
        Ok(fields)
    }

    /// Asks the plugins, `at_once` of them at the same time, and tells `found`
    /// about each as it answers. `stop` ends it early. `only` asks one of them.
    #[allow(clippy::too_many_arguments)]
    pub fn links(
        &self,
        profile: &str,
        wanted: &Wanted,
        only: Option<(&str, &str)>,
        tmdb_key: Option<&str>,
        at_once: usize,
        stop: &AtomicBool,
        found: impl Fn(Found) + Sync,
    ) -> Result<()> {
        let mut plugins = self.plugins(profile)?;
        plugins.retain(|plugin| {
            let asked = only.is_none_or(|(repo, id)| plugin.repo == repo && plugin.id == id);
            asked && plugin.on && plugin.data.enabled && plugin.data.gives(wanted.kind())
        });
        self.fastest_first(&mut plugins);
        let next = AtomicUsize::new(0);
        std::thread::scope(|scope| {
            for _ in 0..at_once.clamp(1, 10).min(plugins.len()) {
                scope.spawn(|| {
                    while let Some(plugin) = plugins.get(next.fetch_add(1, Relaxed))
                        && !stop.load(Relaxed)
                    {
                        found(Found {
                            repo: plugin.repo.clone(),
                            plugin: plugin.data.name.clone(),
                            links: self.ask(plugin, wanted, tmdb_key, stop),
                        });
                    }
                });
            }
        });
        Ok(())
    }

    fn fastest_first(&self, plugins: &mut [Installed<Scraper>]) {
        let mut recent = self.recent.lock().unwrap_or_else(PoisonError::into_inner);
        recent.retain(|_, (when, _)| when.elapsed() < RECENT);
        plugins.sort_by_key(|plugin| {
            let took = recent.get(&(plugin.repo.clone(), plugin.id.clone()));
            took.map_or(Duration::MAX, |(_, took)| *took)
        });
    }

    fn ask(
        &self,
        plugin: &Installed<Scraper>,
        wanted: &Wanted,
        tmdb_key: Option<&str>,
        stop: &AtomicBool,
    ) -> Result<Vec<VideoSource>> {
        let code = self.shelf.read_code(KIND, &plugin.repo, &plugin.id)?;
        // Some plugins only know the other word for it.
        let series = plugin
            .data
            .supported_types
            .iter()
            .any(|name| name.eq_ignore_ascii_case("series"));
        let kind = match wanted.kind() {
            "tv" if series => "series",
            kind => kind,
        };
        let (season, episode) = wanted.episode.unzip();
        let arguments = json!([wanted.tmdb_id.to_string(), kind, season, episode]);
        let uid = format!("{}:{}", plugin.repo.to_lowercase(), plugin.id);
        let settings = self.settings(&plugin.repo, &plugin.id);
        let script = Plugin {
            id: &uid,
            code: &code,
            settings: &settings,
            tmdb_key,
        };
        let began = Instant::now();
        let answer = run(&script, "getStreams", &arguments, &self.web, LONGEST, stop)?;
        let links = read_links(&answer, &plugin.data.name);
        if !links.is_empty() {
            self.recent
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .insert(
                    (plugin.repo.clone(), plugin.id.clone()),
                    (Instant::now(), began.elapsed()),
                );
        }
        Ok(links)
    }
}

/// Plugins put odd things where a text should be.
fn clean(value: &Value) -> Option<String> {
    let text = value.as_str()?.trim();
    (!text.is_empty() && !text.contains("[object")).then(|| text.to_owned())
}

fn read_links(answer: &Value, plugin: &str) -> Vec<VideoSource> {
    let link = |value: &Value| {
        let text = clean(value)?;
        web_link(&text).ok().map(|_| text)
    };
    answer
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|stream| {
            let url = if stream["url"].is_object() {
                &stream["url"]["url"]
            } else {
                &stream["url"]
            };
            let url = link(url)?;
            let path = Url::parse(&url).ok()?.path().to_lowercase();
            let headers: Headers = stream["headers"]
                .as_object()
                .into_iter()
                .flatten()
                // The player asks for its own parts of the file.
                .filter(|(name, _)| !name.eq_ignore_ascii_case("range"))
                .filter_map(|(name, value)| Some((name.trim().to_owned(), clean(value)?)))
                .collect();
            let subtitles = stream["subtitles"].as_array().into_iter().flatten();
            let about = ["quality", "size", "language"];
            let about = about.iter().filter_map(|name| clean(&stream[*name]));
            let label: Vec<String> = std::iter::once(plugin.to_owned()).chain(about).collect();
            Some(VideoSource {
                quality: clean(&stream["quality"]),
                label: Some(label.join(" • ")),
                container: if path.ends_with(".m3u8") {
                    Container::Hls
                } else if path.ends_with(".mp4") {
                    Container::Mp4
                } else {
                    Container::Unknown
                },
                headers: (!headers.is_empty()).then_some(headers),
                kind: AudioKind::default(),
                subtitles: subtitles
                    .filter_map(|subtitle| {
                        Some(Subtitle {
                            url: link(&subtitle["url"])?,
                            lang: clean(&subtitle["language"]).unwrap_or_default(),
                            label: clean(&subtitle["name"]),
                            provider_name: Some(plugin.to_owned()),
                            ..Default::default()
                        })
                    })
                    .collect(),
                url,
                ..Default::default()
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        fake::website,
        shelf::{MAIN, test_shelf},
    };

    fn plugin(body: &str) -> String {
        format!("module.exports.getStreams = async (id, type, season, episode) => {{ {body} }}")
    }

    #[test]
    fn links_find_the_manifest() {
        for (link, expected) in [
            ("a.b/c", "https://a.b/c/manifest.json"),
            (
                " http://a.b/c/manifest.json#x ",
                "http://a.b/c/manifest.json",
            ),
            ("https://a.b/c/?k=1", "https://a.b/c/manifest.json?k=1"),
        ] {
            assert_eq!(manifest_link(link).unwrap().as_str(), expected);
        }
        for wrong in ["", "ftp://a.b", "https://me:secret@a.b", "file:///etc"] {
            assert!(manifest_link(wrong).is_err(), "{wrong}");
        }
    }

    #[test]
    fn a_repo_brings_its_plugins_and_they_give_links() {
        let (site, pages) = website();
        let (shelf, _folder) = test_shelf();
        let nuvio = Nuvio::new(shelf, Http::new("test"), Arc::default());
        let scraper = |id: &str, more: Value| {
            let mut scraper = json!({ "id": id, "name": id.to_uppercase(), "version": "1", "filename": format!("{id}.js") });
            scraper
                .as_object_mut()
                .unwrap()
                .extend(more.as_object().unwrap().clone());
            scraper
        };
        let manifest = |scrapers: Value| {
            json!({ "name": "R", "version": "1", "scrapers": scrapers }).to_string()
        };
        pages.set(
            "/r/manifest.json",
            manifest(json!([
                scraper("a", json!({ "supportedTypes": ["series"] })),
                scraper("b", json!({})),
                scraper("slow", json!({})),
                scraper("gone", json!({})),
                scraper("ios", json!({ "supportedPlatforms": ["ios"] })),
                { "id": "broken" },
            ])),
        );
        pages.set("/r/a.js", plugin(
            "return [{ url: { url: 'https://v/' + [id, type, season, episode].join('-') + '.m3u8' },
                quality: '1080p', size: '[object Object]', headers: { Range: 'x', Referer: 'r', n: 5 },
                subtitles: [{ url: 'https://s/1', language: 'en' }, { url: 'nope' }] },
              { url: 'javascript:1' }, null]",
        ));
        pages.set("/r/b.js", plugin("throw new Error('x')"));
        pages.set("/r/slow.js", plugin("return new Promise(() => {})"));
        let link = format!("{site}/r");
        let about = nuvio.add_repo(MAIN, &link).unwrap();
        assert_eq!(about.failed, ["GONE"]);
        assert!(matches!(nuvio.add_repo(MAIN, &link), Err(Error::Known)));
        let repo = nuvio.repos(MAIN).unwrap().remove(0).url;
        assert_eq!(nuvio.plugins(MAIN).unwrap().len(), 3);
        nuvio.set_on(MAIN, &repo, "slow", false).unwrap();

        let wanted = Wanted {
            tmdb_id: 7,
            episode: Some((1, 2)),
        };
        let ask = |wanted: &Wanted| {
            let answers = Mutex::new(Vec::new());
            let keep = |found: Found| answers.lock().unwrap().push(found);
            let stop = AtomicBool::new(false);
            nuvio
                .links(MAIN, wanted, None, None, 3, &stop, keep)
                .unwrap();
            let mut answers = answers.into_inner().unwrap();
            answers.sort_by(|left, right| left.plugin.cmp(&right.plugin));
            answers
        };
        let answers = ask(&wanted);
        assert_eq!(answers.len(), 2);
        assert!(
            answers[1].links.is_err(),
            "one failure doesn't hide the other links"
        );
        let links = answers[0].links.as_ref().unwrap();
        assert_eq!(links.len(), 1);
        assert_eq!(links[0].url, "https://v/7-series-1-2.m3u8");
        assert_eq!(links[0].label.as_deref(), Some("A • 1080p"));
        assert_eq!(links[0].headers.as_ref().unwrap().len(), 1);
        assert_eq!(
            (links[0].container, links[0].subtitles.len()),
            (Container::Hls, 1)
        );
        assert_eq!(
            ask(&Wanted {
                tmdb_id: 7,
                episode: None
            })
            .len(),
            1
        );

        // The repo changed: one is gone, one is new, and one can't be read.
        pages.set(
            "/r/manifest.json",
            manifest(json!([
                scraper("a", json!({ "version": "2" })),
                scraper("slow", json!({ "version": "2" })),
                scraper("new", json!({})),
            ])),
        );
        pages.set("/r/new.js", plugin("return []"));
        pages.remove("/r/a.js");
        assert_eq!(nuvio.refresh_repo(&repo).unwrap().failed, ["A"]);
        let plugins = nuvio.plugins(MAIN).unwrap();
        let state: Vec<_> = plugins
            .iter()
            .map(|plugin| (plugin.id.as_str(), plugin.data.version.as_str(), plugin.on))
            .collect();
        assert_eq!(
            state,
            [("a", "1", true), ("new", "1", true), ("slow", "2", false)]
        );
        nuvio.remove_repo(MAIN, &repo).unwrap();
        assert!(nuvio.plugins(MAIN).unwrap().is_empty());
    }
}
