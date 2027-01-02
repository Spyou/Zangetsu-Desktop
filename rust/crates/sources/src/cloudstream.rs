//! CloudStream extensions. They run in their own engine, which starts when it
//! is needed.

use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
        mpsc::{self, Receiver, Sender},
    },
    time::Duration,
};

use base::models::{
    Container, Episode, MediaDetail, MediaItem, MediaStatus, MediaType, Subtitle, VideoSource,
};
use engines::{CloudStream as Engine, Needs};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use url::Url;

use crate::{
    Error, Ground, Result, Row,
    extensions::container,
    index,
    mangayomi::{date, headers, text, texts},
    passes::Passes,
    shelf::{Installed, Kind, Repo, write_whole},
    slot::{Slot, lock},
    web_link,
};

const KIND: Kind = Kind::CloudStream;
const IDLE: Duration = Duration::from_secs(20 * 60);
/// The engine has its own, shorter limits for each extension.
const WAIT: Duration = Duration::from_secs(90);
const LOAD: Duration = Duration::from_secs(150);
const LINKS: Duration = Duration::from_secs(60);
const QUICK: Duration = Duration::from_secs(10);

/// An extension as its repo describes it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Plugin {
    /// Its id inside the repo.
    pub internal_name: String,
    pub name: String,
    pub url: String,
    pub version: i64,
    pub description: Option<String>,
    pub language: Option<String>,
    pub icon_url: Option<String>,
    #[serde(default)]
    pub authors: Vec<String>,
    /// Such as `Anime`, `TvSeries` and `NSFW`.
    #[serde(default)]
    pub tv_types: Vec<String>,
    /// 0 is broken, 1 is fine, 2 is slow and 3 is a beta.
    pub status: Option<i64>,
}

impl Plugin {
    pub fn is_adult(&self) -> bool {
        self.tv_types.iter().any(|kind| kind == "NSFW")
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Plugins {
    pub name: String,
    pub plugins: Vec<Plugin>,
}

/// A source inside an extension. Some have many.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Provider {
    pub name: String,
    #[serde(default)]
    pub main_url: String,
    #[serde(default)]
    pub lang: String,
    #[serde(default)]
    pub types: Vec<String>,
    /// The rows of its page.
    #[serde(default)]
    pub sections: Vec<String>,
}

/// An extension that is on this PC.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Package {
    #[serde(flatten)]
    pub about: Plugin,
    pub providers: Vec<Provider>,
    pub has_settings: bool,
}

/// What an extension wants from the screens.
#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    /// A site wants to see a person first. Nothing opens by itself.
    Check {
        url: String,
    },
    /// An extension's own window changed. The windows are as the engine
    /// describes them; answer with [`CloudStream::press`].
    Window {
        session: i64,
        windows: Value,
    },
    WindowClosed {
        session: i64,
    },
    /// An extension offers another repo. The person decides.
    Repo {
        url: String,
    },
    Message {
        text: String,
    },
    Copy {
        text: String,
    },
    Link {
        url: String,
    },
}

type Links = Mutex<HashMap<String, Sender<Value>>>;

pub struct CloudStream {
    ground: Ground,
    engine: Slot<Engine>,
    changing: Mutex<()>,
    broken: Arc<Mutex<Vec<String>>>,
    /// Who waits for the links of a call, by its name.
    links: Arc<Links>,
    last: AtomicU64,
    /// Extensions whose settings the person opened.
    shown: Arc<Mutex<Vec<PathBuf>>>,
    event: Arc<dyn Fn(Event) + Send + Sync>,
}

/// Android's number for a text, which the phones write in hexadecimal.
pub(crate) fn tag(repo: &str) -> String {
    let hash = repo
        .to_lowercase()
        .encode_utf16()
        .fold(0_u32, |hash, letter| {
            hash.wrapping_mul(31).wrapping_add(letter.into())
        });
    format!("{hash:x}")
}

/// A joined link may not leave the web either.
fn join(base: &Url, link: &str) -> Result<Url> {
    let wrong = |_| Error::Wrong("This repo has a broken link".into());
    web_link(base.join(link.trim()).map_err(wrong)?.as_str())
}

impl CloudStream {
    /// `event` is called from another thread.
    pub fn new(ground: Ground, event: impl Fn(Event) + Send + Sync + 'static) -> Self {
        Self {
            ground,
            engine: Slot::new(Engine::is_running),
            changing: Mutex::default(),
            broken: Arc::default(),
            links: Arc::default(),
            last: AtomicU64::new(0),
            shown: Arc::default(),
            event: Arc::new(event),
        }
    }

    fn start(&self) -> Result<Arc<Engine>> {
        let ground = &self.ground;
        let needs = Needs {
            proxy: ground.lane.port()?,
            ..Needs::cloudstream()
        };
        let (engine, events) = Engine::start(
            &ground.programs.java()?,
            &ground.programs.cloudstream(),
            &ground.data.join("cloudstream"),
            needs,
        )?;
        let engine = Arc::new(engine);
        self.listen(&engine, events);
        engine.call("setClearances", ground.passes.clearances(), QUICK)?;
        let installed = ground.shelf.all_sources::<Package>(KIND)?;
        let repos: Vec<_> = installed
            .iter()
            .map(|package| json!({ "url": package.repo }))
            .collect();
        engine.call("setRepositories", json!({ "repositories": repos }), QUICK)?;
        let mut broken = Vec::new();
        for package in installed {
            let path = ground.shelf.path(KIND, &package.repo, &package.id);
            // The app ended in the middle of an update.
            let old = path.with_extension("old");
            if old.is_file() {
                std::fs::rename(old, &path)?;
            }
            // One that fails must not take the others with it.
            let ask = json!({ "path": path, "url": package.data.about.url });
            if engine.call("loadPlugin", ask, LOAD).is_err() {
                broken.push(package.data.about.name);
            }
        }
        *lock(&self.broken) = broken;
        Ok(engine)
    }

    fn listen(&self, engine: &Arc<Engine>, events: Receiver<Value>) {
        let engine = Arc::downgrade(engine);
        let links = self.links.clone();
        let (shown, tell) = (self.shown.clone(), self.event.clone());
        let passes = self.ground.passes.clone();
        std::thread::spawn(move || {
            for event in events {
                let name = event["event"].as_str().unwrap_or_default();
                if matches!(name, "link" | "subtitle" | "linksDone") {
                    let tag = event["tag"].as_str().unwrap_or_default();
                    if let Some(waiting) = lock(&links).get(tag) {
                        let _ = waiting.send(event);
                    }
                    continue;
                }
                let Some(engine) = engine.upgrade() else {
                    break;
                };
                // An error here only means that the engine ended.
                let _ = answer(&engine, &event, name, &passes, &shown, &*tell);
            }
        });
    }

    fn call(&self, method: &str, ask: &Value, limit: Duration) -> Result<Value> {
        self.engine.with(
            || self.start(),
            |engine| engine.call(method, ask.clone(), limit),
        )
    }

    /// Starts the engine, so that the first source doesn't have to wait for it.
    pub fn warm_up(&self) -> Result<()> {
        self.engine.get(|| self.start()).map(drop)
    }

    /// The names of extensions that didn't load when the engine started.
    pub fn broken(&self) -> Vec<String> {
        lock(&self.broken).clone()
    }

    /// Call it now and then.
    pub fn stop_idle(&self) -> bool {
        self.engine.stop_idle(IDLE)
    }

    /// After the proxy changed, and when the app closes.
    pub fn stop(&self) {
        self.engine.stop();
    }

    /// The person passed a site's check.
    pub fn passes_changed(&self) -> Result<()> {
        if let Some(engine) = self.engine.running() {
            engine.call("setClearances", self.ground.passes.clearances(), QUICK)?;
        }
        Ok(())
    }

    fn read_repo(&self, url: &Url) -> Result<Plugins> {
        let http = &self.ground.http;
        let read = |url: &Url| -> Result<Value> {
            let bytes = index::download(http, url.as_str())?;
            serde_json::from_slice(&bytes)
                .map_err(|_| Error::Wrong("This link isn't a CloudStream repo".into()))
        };
        let repo = read(url)?;
        let lists = repo["pluginLists"]
            .as_array()
            .ok_or_else(|| Error::Wrong("This link isn't a CloudStream repo".into()))?;
        let mut found: Vec<Plugin> = Vec::new();
        for list in lists.iter().filter_map(Value::as_str) {
            let link = join(url, list)?;
            let list = read(&link)?;
            for entry in list.as_array().into_iter().flatten() {
                let Some(plugin) = plugin(entry, &link) else {
                    continue;
                };
                let same = found
                    .iter_mut()
                    .find(|other| other.internal_name == plugin.internal_name);
                match same {
                    Some(other) if other.version >= plugin.version => {}
                    Some(other) => *other = plugin,
                    None => found.push(plugin),
                }
            }
        }
        Ok(Plugins {
            name: text(&repo["name"])
                .unwrap_or_else(|| url.host_str().unwrap_or_default().to_owned()),
            plugins: found,
        })
    }

    /// For a pasted text, call [`crate::repo_link::resolve`] first.
    pub fn add_repo(&self, profile: &str, link: &str) -> Result<Plugins> {
        self.ground.shelf.check_own(profile)?;
        let url = web_link(link)?;
        let repo = self.read_repo(&url)?;
        self.ground
            .shelf
            .put_repo(profile, KIND, url.as_str(), &repo)?;
        Ok(repo)
    }

    pub fn repos(&self, profile: &str) -> Result<Vec<Repo<Plugins>>> {
        self.ground.shelf.repos(profile, KIND)
    }

    /// One that can't be reached keeps what it had.
    pub fn refresh_repo(&self, url: &str) -> Result<()> {
        let repo = self.read_repo(&web_link(url)?)?;
        self.ground.shelf.refresh_repo(KIND, url, &repo)
    }

    pub fn remove_repo(&self, profile: &str, url: &str) -> Result<()> {
        self.ground.shelf.remove_repo(profile, KIND, url)
    }

    /// The `id` of each is its internal name.
    pub fn installed(&self, profile: &str) -> Result<Vec<Installed<Package>>> {
        self.ground.shelf.sources(profile, KIND)
    }

    /// Downloads it and tries it. The old version comes back if that fails.
    fn place(&self, repo: &str, plugin: &Plugin) -> Result<Package> {
        let bytes = index::download(&self.ground.http, &plugin.url)?;
        if !bytes.starts_with(b"PK") {
            return Err(Error::Wrong("The download isn't an extension".into()));
        }
        let path = self.ground.shelf.path(KIND, repo, &plugin.internal_name);
        let old = path.with_extension("old");
        let had_old = path.is_file();
        if had_old {
            // Without this, Windows doesn't let go of the old file.
            self.call("unloadPlugin", &json!({ "path": path }), QUICK)?;
            std::fs::rename(&path, &old)?;
        }
        let ask = json!({ "path": path, "url": plugin.url });
        let package = write_whole(&path, &bytes)
            .map_err(Error::File)
            .and_then(|()| self.call("loadPlugin", &ask, LOAD))
            .and_then(|loaded| {
                let providers = loaded["providers"].as_array().into_iter().flatten();
                let providers: Vec<Provider> = providers
                    .filter_map(|provider| serde_json::from_value(provider.clone()).ok())
                    .collect();
                // Some only add players for others, and have no source.
                let empty = providers.is_empty() && loaded["extractors"].as_i64() == Some(0);
                if empty {
                    return Err(Error::Wrong("There is no source in this extension".into()));
                }
                Ok(Package {
                    about: plugin.clone(),
                    providers,
                    has_settings: loaded["hasSettings"] == true,
                })
            });
        if package.is_err() {
            // What it did inside the engine is unknown, so that ends too.
            self.engine.stop();
            let _ = std::fs::remove_file(&path);
            if had_old {
                std::fs::rename(old, path)?;
            }
        } else if had_old {
            std::fs::remove_file(old)?;
        }
        package
    }

    pub fn install(&self, profile: &str, repo: &str, plugin: &Plugin) -> Result<()> {
        let shelf = &self.ground.shelf;
        shelf.check_own(profile)?;
        let _changing = lock(&self.changing);
        let id = &plugin.internal_name;
        let here: Option<Package> = shelf.source(KIND, repo, id)?;
        let package = match here {
            // Another profile has it already.
            Some(here) if here.about.version >= plugin.version => here,
            _ => self.place(repo, plugin)?,
        };
        shelf.put_source(profile, KIND, repo, id, &package)
    }

    pub fn updates(&self, profile: &str) -> Result<Vec<(String, Plugin)>> {
        let repos = self.repos(profile)?;
        let installed = self.installed(profile)?.into_iter();
        Ok(installed
            .filter_map(|package| {
                let repo = repos.iter().find(|repo| repo.url == package.repo)?;
                let mut plugins = repo.data.plugins.iter();
                let plugin = plugins.find(|plugin| plugin.internal_name == package.id)?;
                (plugin.version > package.data.about.version)
                    .then(|| (repo.url.clone(), plugin.clone()))
            })
            .collect())
    }

    /// Switches nothing on, and keeps the old version when the new one fails.
    pub fn update(&self, repo: &str, plugin: &Plugin) -> Result<()> {
        let _changing = lock(&self.changing);
        let shelf = &self.ground.shelf;
        let id = &plugin.internal_name;
        if shelf.source::<Package>(KIND, repo, id)?.is_none() {
            return Err(Error::NotInstalled);
        }
        let package = self.place(repo, plugin)?;
        shelf.update_source(KIND, repo, id, &package)
    }

    pub fn uninstall(&self, profile: &str, repo: &str, id: &str) -> Result<()> {
        let _changing = lock(&self.changing);
        let shelf = &self.ground.shelf;
        shelf.check_own(profile)?;
        let path = shelf.path(KIND, repo, id);
        if let Some(engine) = self.engine.running() {
            engine.call("unloadPlugin", json!({ "path": path }), QUICK)?;
        }
        shelf.remove_source(profile, KIND, repo, id)?;
        // Other profiles may still have it.
        if path.is_file()
            && let Some(engine) = self.engine.running()
        {
            engine.call("loadPlugin", json!({ "path": path }), LOAD)?;
        }
        Ok(())
    }

    pub fn set_on(&self, profile: &str, repo: &str, id: &str, on: bool) -> Result<()> {
        self.ground.shelf.set_on(profile, KIND, repo, id, on)
    }

    /// Every source on this PC, with the ids of the phones: most are
    /// `cs:<name>`, and only those with the same name say from where they are.
    pub fn sources(&self) -> Result<Vec<Source<'_>>> {
        let packages = self.ground.shelf.all_sources::<Package>(KIND)?;
        let mut names: HashMap<String, usize> = HashMap::new();
        let providers = packages.iter().flat_map(|package| &package.data.providers);
        for provider in providers {
            *names.entry(provider.name.clone()).or_default() += 1;
        }
        let mut sources = Vec::new();
        for package in packages {
            let path = self.ground.shelf.path(KIND, &package.repo, &package.id);
            let file = format!(
                "{}@{}@{}",
                package.id,
                package.data.about.version,
                tag(&package.repo)
            );
            for provider in package.data.providers {
                let key = if names.get(&provider.name).is_some_and(|count| *count > 1) {
                    format!("cs:{file}")
                } else {
                    format!("cs:{}", provider.name)
                };
                sources.push(Source {
                    all: self,
                    key,
                    repo: package.repo.clone(),
                    package: package.id.clone(),
                    path: path.clone(),
                    is_adult: package
                        .data
                        .about
                        .tv_types
                        .iter()
                        .any(|kind| kind == "NSFW"),
                    provider,
                });
            }
        }
        Ok(sources)
    }

    pub fn open(&self, key: &str) -> Result<Source<'_>> {
        let mut sources = self.sources()?;
        // An id with a version in it still counts after an update.
        let without = |key: &str| {
            let mut parts = key.splitn(3, '@');
            let name = parts.next().map(str::to_owned);
            parts.next();
            Some((name?, parts.next()?.to_owned()))
        };
        let exact = sources.iter().position(|source| source.key == key);
        let place = exact.or_else(|| {
            let wanted = without(key)?;
            let is_it = |source: &Source<'_>| without(&source.key).as_ref() == Some(&wanted);
            sources.iter().position(is_it)
        });
        Ok(sources.swap_remove(place.ok_or(Error::NotInstalled)?))
    }

    /// Opens the extension's own settings. They come as [`Event::Window`].
    pub fn open_settings(&self, repo: &str, id: &str) -> Result<()> {
        let path = self.ground.shelf.path(KIND, repo, id);
        lock(&self.shown).push(path.clone());
        self.call("openSettings", &json!({ "path": path }), WAIT)
            .map(drop)
    }

    /// The person used something in an extension's window.
    pub fn press(&self, session: i64, node: i64, action: &str, value: &Value) -> Result<()> {
        let ask = json!({ "session": session, "node": node, "action": action, "value": value });
        self.call("uiAction", &ask, WAIT).map(drop)
    }

    pub fn close_window(&self, session: i64) -> Result<()> {
        let ask = json!({ "session": session, "force": true });
        self.call("closeUi", &ask, QUICK).map(drop)
    }
}

fn plugin(entry: &Value, list: &Url) -> Option<Plugin> {
    let internal_name = text(&entry["internalName"]).or_else(|| text(&entry["name"]))?;
    let number = |value: &Value| {
        value
            .as_i64()
            .or_else(|| value.as_str()?.trim().parse().ok())
    };
    Some(Plugin {
        name: text(&entry["name"]).unwrap_or_else(|| internal_name.clone()),
        url: join(list, entry["url"].as_str()?).ok()?.into(),
        version: number(&entry["version"]).unwrap_or(1),
        description: text(&entry["description"]),
        language: text(&entry["language"]),
        // `%size%` is for the phone to fill in.
        icon_url: text(&entry["iconUrl"])
            .map(|link| link.replace("%size%", "64").replace("%exact_size%", "64")),
        authors: texts(&entry["authors"]),
        tv_types: texts(&entry["tvTypes"]),
        status: number(&entry["status"]),
        internal_name,
    })
}

fn answer(
    engine: &Engine,
    event: &Value,
    name: &str,
    passes: &Passes,
    shown: &Mutex<Vec<PathBuf>>,
    tell: &dyn Fn(Event),
) -> engines::Result<()> {
    let text = |name: &str| event[name].as_str().unwrap_or_default().to_owned();
    let session = event["session"].as_i64();
    match (name, session) {
        ("webRequest", _) => {
            // The extension waits for it. Without an answer it goes on by itself.
            let mut reply = json!({ "rid": event["rid"] });
            if event["op"] == "solve" {
                let url = text("url");
                // One that the site didn't take any more is of no use.
                let held = passes
                    .for_cloudstream(&url)
                    .filter(|held| held["cookies"] != event["failed"]);
                match held {
                    Some(held) => {
                        reply["cookies"] = held["cookies"].clone();
                        reply["userAgent"] = held["userAgent"].clone();
                    }
                    None => tell(Event::Check { url }),
                }
            }
            engine.call("webReply", reply, QUICK)?;
        }
        ("ui", Some(session)) => tell(Event::Window {
            session,
            windows: event["windows"].clone(),
        }),
        ("uiClosed", Some(session)) => tell(Event::WindowClosed { session }),
        // One that nobody asked for, while a source searches.
        ("uiOpened", Some(session)) => {
            let path = PathBuf::from(text("plugin"));
            if !lock(shown).contains(&path) && event["why"] != "waiting" {
                let ask = json!({ "session": session, "force": true });
                engine.call("closeUi", ask, QUICK)?;
            }
        }
        ("repositoryAdded", _) => tell(Event::Repo { url: text("url") }),
        ("toast", _) => tell(Event::Message { text: text("text") }),
        ("copy", _) => tell(Event::Copy { text: text("text") }),
        ("openUrl", _) => tell(Event::Link { url: text("url") }),
        _ => {}
    }
    Ok(())
}

/// A source that can be asked.
pub struct Source<'a> {
    all: &'a CloudStream,
    pub key: String,
    pub repo: String,
    pub package: String,
    path: PathBuf,
    pub is_adult: bool,
    pub provider: Provider,
}

fn is_anime(kind: &str) -> bool {
    matches!(kind, "Anime" | "AnimeMovie" | "OVA")
}

impl Source<'_> {
    fn call(&self, method: &str, mut ask: Value, limit: Duration) -> Result<Value> {
        ask["provider"] = self.provider.name.clone().into();
        // Two extensions can have a source with the same name.
        ask["plugin"] = json!(self.path);
        self.all.call(method, &ask, limit)
    }

    /// Many sources call their anime `TvSeries`. One that only has anime is
    /// believed more than that.
    fn media(&self, kind: &Value) -> MediaType {
        let types = &self.provider.types;
        let only_anime = !types.is_empty() && types.iter().all(|kind| is_anime(kind));
        let anime = match kind.as_str() {
            Some(kind) if !only_anime && !kind.is_empty() => is_anime(kind),
            _ => types.iter().any(|kind| is_anime(kind)),
        };
        if anime {
            MediaType::Anime
        } else {
            MediaType::Movie
        }
    }

    /// Anime when it has any: those with only films come last for it.
    pub fn mostly(&self) -> MediaType {
        self.media(&Value::Null)
    }

    fn item(&self, title: &Value) -> Option<MediaItem> {
        let mut item = MediaItem {
            cover: text(&title["posterUrl"]),
            cover_headers: headers(&title["posterHeaders"]),
            is_adult: self.is_adult,
            ..MediaItem::new(
                &*self.key,
                self.media(&title["type"]),
                text(&title["url"])?,
                text(&title["name"]).unwrap_or_default(),
            )
        };
        item.shown.quality = text(&title["quality"]).map(|quality| {
            let short = match quality.as_str() {
                "Cam" | "CamRip" => "CAM",
                "HdCam" => "HD CAM",
                "Telesync" => "TS",
                "WorkPrint" => "WP",
                "Telecine" => "TC",
                "BlueRay" => "BLURAY",
                "FourK" | "UHD" => "4K",
                "WebRip" => "WEB",
                _ => return quality.to_uppercase(),
            };
            short.into()
        });
        Some(item)
    }

    fn items(&self, titles: &Value) -> Vec<MediaItem> {
        let titles = titles.as_array().into_iter().flatten();
        titles.filter_map(|title| self.item(title)).collect()
    }

    pub fn home(&self) -> Result<Vec<Row>> {
        self.rows(json!({ "page": 1 }))
    }

    fn rows(&self, ask: Value) -> Result<Vec<Row>> {
        let found = self.call("mainPage", ask, WAIT)?;
        let sections = found["sections"].as_array().into_iter().flatten();
        let mut problem = None;
        let rows: Vec<Row> = sections
            .filter_map(|section| {
                problem = problem.take().or_else(|| text(&section["error"]));
                let title = text(&section["name"]).unwrap_or_default();
                let items = self.items(&section["items"]);
                (!items.is_empty()).then(|| Row {
                    more: self
                        .provider
                        .sections
                        .contains(&title)
                        .then(|| title.clone()),
                    title,
                    items,
                })
            })
            .collect();
        match problem {
            Some(problem) if rows.is_empty() => Err(Error::Wrong(problem)),
            _ => Ok(rows),
        }
    }

    /// More of one row. `row` is what its `more` says, and pages start at 1.
    pub fn more(&self, row: &str, page: u32) -> Result<Vec<MediaItem>> {
        let rows = self.rows(json!({ "page": page, "section": row }))?;
        Ok(rows.into_iter().flat_map(|row| row.items).collect())
    }

    /// The titles, and whether there are more.
    pub fn search(&self, query: &str, page: u32) -> Result<(Vec<MediaItem>, bool)> {
        let found = self.call("search", json!({ "query": query, "page": page }), WAIT)?;
        Ok((self.items(&found["items"]), found["hasNext"] == true))
    }

    /// `dubbed` picks the list of episodes, when there are two.
    pub fn detail(&self, url: &str, dubbed: bool) -> Result<(MediaDetail, Vec<MediaItem>)> {
        let found = self.call("load", json!({ "url": url }), WAIT)?;
        let link = text(&found["url"]).unwrap_or_else(|| url.into());
        let kind = found["type"].as_str().unwrap_or_default();
        let mut detail: MediaDetail = serde_json::from_value(json!({
            "id": link, "url": link, "sourceId": self.key,
            "type": self.media(&found["type"]),
            "title": text(&found["name"]).unwrap_or_default(),
        }))
        .map_err(|error| Error::Wrong(error.to_string()))?;
        detail.cover = text(&found["posterUrl"]);
        detail.cover_headers = headers(&found["posterHeaders"]);
        detail.banner = text(&found["backgroundPosterUrl"]);
        detail.description = text(&found["plot"]);
        detail.genres = texts(&found["tags"]);
        detail.year = found["year"].as_i64().map(|year| year.to_string());
        detail.duration_mins = found["duration"].as_i64();
        detail.score = found["score"]
            .as_f64()
            .map(|score| (score * 10.).round() as i64);
        detail.status = match found["showStatus"].as_str() {
            Some("Completed") => MediaStatus::Completed,
            Some("Ongoing") => MediaStatus::Ongoing,
            _ => MediaStatus::Unknown,
        };
        detail.is_adult = self.is_adult;
        detail.is_live = kind == "Live";
        detail.tmdb_is_tv = !matches!(kind, "Movie" | "AnimeMovie" | "Torrent");
        let ids = &found["syncIds"];
        let number = |id: &Value| text(id).and_then(|id| id.parse().ok()).or(id.as_i64());
        detail.mal_id = number(&ids["mal"]);
        detail.tmdb_id = number(&ids["tmdb"]);
        detail.imdb_id = text(&ids["imdb"]);
        let actors = found["actors"].as_array().into_iter().flatten();
        detail.cast = actors.filter_map(|actor| text(&actor["name"])).collect();

        let all: Vec<&Value> = found["episodes"].as_array().into_iter().flatten().collect();
        let (dub, sub): (Vec<_>, Vec<_>) = all.into_iter().partition(|one| one["dub"] == "Dubbed");
        detail.sub_count = i64::try_from(sub.len()).ok();
        detail.dub_count = i64::try_from(dub.len()).ok();
        let chosen = if (dubbed && !dub.is_empty()) || sub.is_empty() {
            dub
        } else {
            sub
        };
        detail.episodes = chosen.into_iter().filter_map(episode).collect();
        // A film has one link for itself, or is a torrent.
        let film = [&found["dataUrl"], &found["magnet"], &found["torrent"]];
        if detail.episodes.is_empty()
            && let Some(data) = film.into_iter().find_map(text)
        {
            let whole = json!({ "name": detail.title, "episode": 1, "data": data });
            detail.episodes.extend(episode(&whole));
        }
        Ok((detail, self.items(&found["recommendations"])))
    }

    /// Gives every link as soon as it is there, and ends with all of them.
    /// Return `false` from `found` to stop.
    pub fn videos(
        &self,
        episode: &str,
        mut found: impl FnMut(&VideoSource) -> bool,
    ) -> Result<Vec<VideoSource>> {
        if container(episode) == Container::Torrent {
            return Ok(vec![VideoSource {
                url: episode.into(),
                container: Container::Torrent,
                ..Default::default()
            }]);
        }
        let tag = self.all.last.fetch_add(1, Ordering::Relaxed).to_string();
        let (sender, events) = mpsc::channel();
        lock(&self.all.links).insert(tag.clone(), sender);
        let limit = u64::try_from(LINKS.as_millis()).unwrap_or(u64::MAX);
        let ask = json!({ "data": episode, "timeoutMs": limit, "tag": tag });
        let answer = std::thread::scope(|scope| {
            let call = scope.spawn(|| {
                // A check window or an extension's own can make it longer.
                let answer = self.call("loadLinks", ask, LINKS * 5);
                lock(&self.all.links).remove(&tag);
                answer
            });
            let mut stopped = false;
            // It ends when the call is over.
            for event in events {
                if event["event"] != "link" || stopped {
                    continue;
                }
                if let Some(video) = video(&event["link"])
                    && !found(&video)
                {
                    stopped = true;
                    let _ = self.all.call("cancelLinks", &json!({ "tag": tag }), QUICK);
                }
            }
            call.join()
        });
        let answer = answer.map_err(|_| Error::Wrong("The source stopped".into()))??;
        let subtitles: Vec<Subtitle> = answer["subtitles"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|track| {
                Some(Subtitle {
                    url: text(&track["url"])?,
                    lang: text(&track["lang"]).unwrap_or_default(),
                    ..Default::default()
                })
            })
            .collect();
        let links = answer["links"].as_array().into_iter().flatten();
        let videos: Vec<VideoSource> = links
            .filter_map(video)
            .map(|video| VideoSource {
                subtitles: subtitles.clone(),
                ..video
            })
            .collect();
        match text(&answer["error"]) {
            Some(problem) if videos.is_empty() => Err(Error::Wrong(problem)),
            _ => Ok(videos),
        }
    }

    /// Its website now. Some find a new one by themselves.
    pub fn website(&self) -> Result<String> {
        let found = self.all.call("providers", &json!({}), QUICK)?;
        // The engine wraps answers that aren't objects.
        let found = found.get("value").unwrap_or(&found);
        let file = self.path.file_stem().and_then(|name| name.to_str());
        let mut found = found.as_array().into_iter().flatten();
        let it = found.find(|one| {
            one["name"] == self.provider.name.as_str() && one["plugin"].as_str() == file
        });
        let website = it.and_then(|one| text(&one["mainUrl"]));
        Ok(website.unwrap_or_else(|| self.provider.main_url.clone()))
    }
}

fn episode(entry: &Value) -> Option<Episode> {
    let data = text(&entry["data"])?;
    let (season, number) = (entry["season"].as_i64(), entry["episode"].as_i64());
    let id = match (season, number) {
        (None, None) => data.clone(),
        _ => format!("S{}E{}", season.unwrap_or(0), number.unwrap_or(0)),
    };
    let title = text(&entry["name"]).unwrap_or_default();
    let mut episode: Episode =
        serde_json::from_value(json!({ "id": id, "url": data, "title": title })).ok()?;
    episode.number = number.map(|number| number as f64);
    episode.season = season;
    episode.thumbnail = text(&entry["posterUrl"]);
    episode.description = text(&entry["description"]);
    episode.runtime_minutes = entry["runTime"].as_i64();
    episode.rating = entry["score"].as_f64();
    let time = entry["date"].as_i64().filter(|time| *time > 0);
    episode.date = time.and_then(|time| date(&time.into()));
    Some(episode)
}

fn video(link: &Value) -> Option<VideoSource> {
    let url = text(&link["url"])?;
    let lower = url.to_lowercase();
    // Some sources give a word such as "Ok" instead of a link.
    let starts = ["http://", "https://", "magnet:", "file:"];
    if !starts.iter().any(|start| lower.starts_with(start)) {
        return None;
    }
    let container = match (link["type"].as_str(), container(&url)) {
        (_, Container::Torrent) | (Some("TORRENT" | "MAGNET"), _) => Container::Torrent,
        (Some("M3U8"), _) => Container::Hls,
        (_, container) => container,
    };
    let mut headers = headers(&link["headers"]).unwrap_or_default();
    if let Some(referer) = text(&link["referer"]) {
        // Some sites refuse one that no browser would send: without the last `/`.
        let bare = Url::parse(&referer).is_ok_and(|url| url.path() == "/" && url.query().is_none());
        let end = if bare && !referer.ends_with('/') {
            "/"
        } else {
            ""
        };
        headers.insert("Referer".into(), format!("{referer}{end}"));
    }
    let drm = &link["drm"];
    Some(VideoSource {
        quality: match link["quality"].as_i64() {
            // 400 means unknown.
            None | Some(400) => None,
            Some(0) => Some("auto".into()),
            Some(height) => Some(format!("{height}p")),
        },
        label: text(&link["name"]),
        headers: (container != Container::Torrent && !headers.is_empty()).then_some(headers),
        drm: text(&drm["kid"]).zip(text(&drm["key"])),
        container,
        url,
        ..Default::default()
    })
}

#[cfg(test)]
mod tests;
