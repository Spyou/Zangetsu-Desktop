//! Everything the throwaway screen asks of the engines. All of it blocks.

use std::{
    path::{Path, PathBuf},
    sync::{Arc, Condvar, Mutex, PoisonError, atomic::AtomicBool},
    time::Duration,
};

use base64::Engine as _;
use engines::{CloudStream, DartSources, Extensions, Java, Kind, Needs};
use gpui::RenderImage;
use media_core::source::{ClearKey, Media, MediaCandidate, Source, StreamOptions};
use serde_json::{Value, json};
use torrents::stream::{Playing, Torrents};

use crate::player::USER_AGENT;

type Result<T> = std::result::Result<T, String>;

const LIMIT: Duration = Duration::from_secs(90);
const FILM_SOURCE: &str = include_str!("../../../engines/tests/internet_archive.dart");
const MOST_ITEMS: usize = 100;

#[derive(Clone, PartialEq)]
pub enum Engine {
    Dart,
    CloudStream,
    Extension(Kind),
}

#[derive(Clone, PartialEq)]
pub struct Provider {
    pub engine: Engine,
    /// What the engine calls it.
    pub id: String,
    pub name: String,
}

impl Provider {
    pub fn label(&self) -> &'static str {
        match self.engine {
            Engine::Dart => "Dart",
            Engine::CloudStream => "CloudStream",
            Engine::Extension(Kind::Aniyomi) => "Aniyomi",
            Engine::Extension(Kind::Mihon) => "Mihon",
        }
    }
}

#[derive(Clone)]
pub struct Item {
    pub title: String,
    pub url: String,
    pub picture: Option<Picture>,
}

#[derive(Clone)]
pub struct Picture {
    pub url: String,
    pub headers: Vec<(String, String)>,
}

pub struct Detail {
    pub title: String,
    pub text: String,
    /// Name, and what to open.
    pub episodes: Vec<(String, String)>,
}

#[derive(Clone)]
pub struct Link {
    pub name: String,
    pub url: String,
    referer: String,
    stream: StreamOptions,
}

impl Link {
    /// For the log: enough to see why a link fails, without the link itself.
    pub fn describe(&self) -> String {
        let path = self.url.split(['?', '#']).next().unwrap_or_default();
        let kind = [".m3u8", ".mpd", ".mp4", ".mkv", ".webm"]
            .into_iter()
            .find(|kind| path.ends_with(kind))
            .unwrap_or("unknown kind");
        format!(
            "{:?}, {}, {kind}, {} headers, referer {}, {} keys",
            self.name,
            only_hosts(&self.url),
            self.stream.headers.len(),
            if self.referer.is_empty() { "no" } else { "yes" },
            self.stream.clear_keys.len()
        )
    }

    pub fn source(&self) -> Source {
        Source::Online(Media {
            audio_key: None,
            volume: None,
            candidates: vec![MediaCandidate {
                url: self.url.clone(),
                audio: None,
            }],
            referer: self.referer.clone(),
            stream: self.stream.clone(),
        })
    }
}

pub enum Opened {
    Video(Vec<Link>),
    Pages(Vec<Picture>),
}

/// Something a repository offers.
#[derive(Clone)]
pub struct Offer {
    pub name: String,
    pub about: String,
    file: String,
    url: String,
    jar: Option<String>,
}

/// What the browser got when the person passed a site's check.
pub struct Session {
    pub url: String,
    pub agent: String,
    /// As the extension engine wants them.
    pub cookies: Vec<Value>,
}

/// One site's cookies, as the CloudStream engine wants them.
#[derive(Clone)]
struct Clearance {
    site: String,
    cookies: Value,
    agent: String,
}

pub struct Sources {
    /// The page whose check stopped a CloudStream source.
    blocked: Arc<Mutex<Option<String>>>,
    clearances: Arc<Mutex<Vec<Clearance>>>,
    /// Beside the app: `java`, `cloudstream`, `miwayomi-all.jar` and the Dart program.
    engines: PathBuf,
    data: PathBuf,
    http: ureq::Agent,
    dart: Mutex<Option<Arc<DartSources>>>,
    cloudstream: Mutex<Option<Arc<CloudStream>>>,
    extensions: Mutex<Option<Arc<Extensions>>>,
    pictures: Gate,
    torrents: Torrents,
}

impl Sources {
    pub fn new(engines: PathBuf, data: PathBuf) -> Self {
        Self {
            torrents: Torrents::new(data.join("playing")),
            blocked: Arc::default(),
            clearances: Arc::default(),
            engines,
            data,
            http: ureq::Agent::config_builder()
                .user_agent(USER_AGENT)
                .timeout_global(Some(Duration::from_secs(60)))
                .build()
                .into(),
            dart: Mutex::default(),
            cloudstream: Mutex::default(),
            extensions: Mutex::default(),
            pictures: Gate::new(6),
        }
    }

    pub fn torrent(&self, link: &str, stop: &AtomicBool) -> Result<Playing> {
        let wanted = torrents::Wanted::read(link).map_err(text)?;
        let http = base::http::Http::new(USER_AGENT);
        let mut looks = 0;
        let tell = |status| {
            // Every five seconds.
            if looks % 10 == 0 {
                eprintln!("torrent: {status:?}");
            }
            looks += 1;
        };
        let playing = self.torrents.play(&wanted, &http, stop, tell);
        playing.map_err(text)
    }

    pub fn folder(&self) -> PathBuf {
        self.data.join("sources")
    }

    fn files(&self, extension: &str) -> Vec<PathBuf> {
        let mut files: Vec<_> = std::fs::read_dir(self.folder())
            .into_iter()
            .flatten()
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| has_extension(path, extension))
            .collect();
        files.sort();
        files
    }

    fn java(&self) -> Result<Java> {
        let bundled = self
            .engines
            .join("java/bin")
            .join(format!("java{}", std::env::consts::EXE_SUFFIX));
        let program = if bundled.is_file() {
            bundled
        } else {
            "java".into()
        };
        Java::new(program).map_err(text)
    }

    fn dart(&self) -> Result<Arc<DartSources>> {
        running(&self.dart, DartSources::is_running, || {
            let program = format!("zangetsu_dart_sources{}", std::env::consts::EXE_SUFFIX);
            let helper = DartSources::start(&self.engines.join(program), None).map_err(text)?;
            let source =
                json!({ "id": 1, "name": "Internet Archive", "baseUrl": "https://archive.org" });
            helper
                .load("films", FILM_SOURCE, source, json!({}))
                .map_err(text)?;
            Ok(Arc::new(helper))
        })
    }

    fn cloudstream(&self) -> Result<Arc<CloudStream>> {
        running(&self.cloudstream, CloudStream::is_running, || {
            let (engine, events) = CloudStream::start(
                &self.java()?,
                &self.engines.join("cloudstream"),
                &self.data.join("cloudstream"),
                Needs::cloudstream(),
            )
            .map_err(text)?;
            let engine = Arc::new(engine);
            // An extension waits for an answer to these. It gets the session of a
            // check that was passed before, or none.
            let blocked = self.blocked.clone();
            let clearances = self.clearances.clone();
            let weak = Arc::downgrade(&engine);
            std::thread::spawn(move || {
                for event in events {
                    let Some(engine) = weak.upgrade() else { break };
                    if event["rid"].is_number() {
                        eprintln!("CloudStream wants a browser ({})", event["op"]);
                        let mut answer = json!({ "rid": event["rid"] });
                        if event["op"] == "solve" {
                            let url = event["url"].as_str().unwrap_or_default();
                            let held = lock(&clearances)
                                .iter()
                                .find(|held| is_on_site(host(url), &held.site))
                                .filter(|held| held.cookies != event["failed"])
                                .cloned();
                            if let Some(held) = held {
                                answer["cookies"] = held.cookies;
                                answer["userAgent"] = held.agent.into();
                            } else {
                                *lock(&blocked) = Some(url.to_owned());
                            }
                        }
                        let _ = engine.call("webReply", answer, LIMIT);
                    } else if event["event"] == "uiOpened" {
                        let close = json!({ "session": event["session"], "force": true });
                        let _ = engine.call("closeUi", close, LIMIT);
                    }
                }
            });
            self.send_clearances(&engine);
            for file in self.files("cs3") {
                if let Err(error) = engine.call("loadPlugin", json!({ "path": file }), LIMIT) {
                    eprintln!("could not load a CloudStream extension: {error}");
                }
            }
            Ok(engine)
        })
    }

    fn extensions(&self) -> Result<Arc<Extensions>> {
        running(&self.extensions, Extensions::is_running, || {
            let engine = Extensions::start(
                &self.java()?,
                &self.engines.join("miwayomi-all.jar"),
                &self.data.join("extensions"),
                Needs::extensions(),
            )
            .map_err(text)?;
            engine
                .call(
                    Kind::Mihon,
                    "loadInstalled",
                    json!({ "dir": self.folder() }),
                )
                .map_err(text)?;
            Ok(Arc::new(engine))
        })
    }

    /// The page with the check that stopped a source, if that is what it was.
    pub fn blocked(&self, error: &str) -> Option<String> {
        let cloudstream = lock(&self.blocked).take();
        let (_, rest) = error
            .split_once("Cloudflare challenge at ")
            .unwrap_or_default();
        let named = rest.split_whitespace().next().map(str::to_owned);
        named.or(cloudstream).filter(|url| url.starts_with("http"))
    }

    /// Opens the site in a browser window, and gives the session to the engines
    /// once the person has passed the check.
    #[cfg(windows)]
    pub fn pass_check(&self, url: &str) -> Result<()> {
        for session in super::check_window::open(url, &self.data.join("browser"))? {
            eprintln!(
                "check: passed at {}, {} cookies, {} clearance",
                only_hosts(&session.url),
                session.cookies.len(),
                if session
                    .cookies
                    .iter()
                    .any(|cookie| cookie["name"] == "cf_clearance")
                {
                    "with"
                } else {
                    "without"
                }
            );
            self.keep(&session)?;
        }
        Ok(())
    }

    #[cfg(not(windows))]
    pub fn pass_check(&self, _url: &str) -> Result<()> {
        Err("The window for this check is only on Windows for now.".into())
    }

    #[cfg_attr(not(windows), allow(dead_code))]
    fn keep(&self, session: &Session) -> Result<()> {
        let clearance = Clearance::new(session);
        let mut held = lock(&self.clearances);
        held.retain(|old| old.site != clearance.site);
        held.push(clearance);
        drop(held);
        // Only tell engines that run. CloudStream gets it again when it starts.
        let cloudstream = lock(&self.cloudstream).clone();
        if let Some(engine) = cloudstream {
            self.send_clearances(&engine);
        }
        if !self.files("apk").is_empty() {
            let ask = json!({
                "url": session.url,
                "userAgent": session.agent,
                "cookies": session.cookies,
            });
            self.extensions()?
                .call(Kind::Mihon, "importCookies", ask)
                .map_err(text)?;
        }
        Ok(())
    }

    fn send_clearances(&self, engine: &CloudStream) {
        let sites: Vec<_> = lock(&self.clearances)
            .iter()
            .map(|held| {
                json!({ "site": held.site, "cookies": held.cookies, "userAgent": held.agent })
            })
            .collect();
        if !sites.is_empty()
            && let Err(error) = engine.call("setClearances", json!({ "sites": sites }), LIMIT)
        {
            eprintln!(
                "check: CloudStream refused the session: {}",
                only_hosts(&text(error))
            );
        }
    }

    /// Every source that works, and what went wrong with the others.
    pub fn list(&self) -> (Vec<Provider>, Vec<String>) {
        let mut found = Vec::new();
        let mut problems = Vec::new();
        match self.dart() {
            Ok(_) => found.push(Provider {
                engine: Engine::Dart,
                id: "films".into(),
                name: "Internet Archive films".into(),
            }),
            Err(error) => problems.push(error),
        }
        if !self.files("cs3").is_empty() {
            match self
                .cloudstream()
                .and_then(|engine| engine.call("providers", json!({}), LIMIT).map_err(text))
            {
                Ok(answer) => {
                    // The engine wraps answers that aren't objects.
                    let list = answer.get("value").unwrap_or(&answer);
                    found.extend(items(list).map(|provider| Provider {
                        engine: Engine::CloudStream,
                        id: string(provider, "name"),
                        name: string(provider, "name"),
                    }));
                }
                Err(error) => problems.push(error),
            }
        }
        if !self.files("apk").is_empty() {
            for kind in [Kind::Aniyomi, Kind::Mihon] {
                match self
                    .extensions()
                    .and_then(|engine| parsed(engine.call(kind, "listSources", json!({}))))
                {
                    Ok(list) => found.extend(items(&list).map(|source| Provider {
                        engine: Engine::Extension(kind),
                        id: source["id"].to_string(),
                        name: format!("{} ({})", string(source, "name"), string(source, "lang")),
                    })),
                    Err(error) => {
                        problems.push(error);
                        break;
                    }
                }
            }
        }
        (found, problems)
    }

    /// Copies an extension file in and tries it.
    pub fn add(&self, file: &Path) -> Result<()> {
        let folder = self.folder();
        std::fs::create_dir_all(&folder).map_err(text)?;
        let name = file.file_name().ok_or("That isn't a file")?;
        let copy = folder.join(name);
        if has_extension(file, "apk") {
            // Closes the old version, which Windows wouldn't replace otherwise.
            self.extensions
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .take();
            let jar = file.with_extension("jar");
            let jar_copy = copy.with_extension("jar");
            let _ = std::fs::remove_file(&jar_copy);
            if jar.is_file() && jar != jar_copy {
                std::fs::copy(jar, jar_copy).map_err(text)?;
            }
        } else if has_extension(file, "cs3") {
            self.cloudstream
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .take();
        } else {
            return Err("Only .cs3 (CloudStream) and .apk (Aniyomi, Mihon) files work".into());
        }
        if file != copy {
            std::fs::copy(file, &copy).map_err(text)?;
        }
        if has_extension(&copy, "cs3") {
            return self
                .cloudstream()?
                .call("loadPlugin", json!({ "path": copy }), LIMIT)
                .map(drop)
                .map_err(text);
        }
        let engine = self.extensions()?;
        let install =
            |kind| engine.call(kind, "installExtension", json!({ "apkPath": copy.clone() }));
        install(Kind::Mihon)
            .or_else(|_| install(Kind::Aniyomi))
            .map(drop)
            .map_err(text)
    }

    /// Reads a repository of any of the three kinds.
    pub fn repository(&self, link: &str) -> Result<Vec<Offer>> {
        let link = link
            .trim()
            .replace("cloudstreamrepo://", "https://")
            .replace("https://cs.repo/?", "");
        if !link.starts_with("http") {
            return Err("Paste a link that starts with https://".into());
        }
        let base = ["index.min.json", "index.json", "index.pb"]
            .iter()
            .fold(link.trim_end_matches('/'), |link, name| {
                link.strip_suffix(name).unwrap_or(link)
            })
            .trim_end_matches('/')
            .to_owned();
        let looks_like_a_file = base.ends_with(".json");
        let mut last = String::from("Nothing found at this link");
        if looks_like_a_file {
            let repository = self.json(&base)?;
            let mut offers = Vec::new();
            for list in items(&repository["pluginLists"]) {
                let Some(list) = list.as_str() else { continue };
                match self.json(list) {
                    Ok(plugins) => offers.extend(items(&plugins).filter_map(cloudstream_offer)),
                    Err(error) => last = error,
                }
            }
            return if offers.is_empty() {
                Err(last)
            } else {
                Ok(offers)
            };
        }
        for name in ["index.json", "index.min.json"] {
            match self.json(&format!("{base}/{name}")) {
                Ok(index) => {
                    let list = index.pointer("/extensionList/extensions").unwrap_or(&index);
                    let offers: Vec<_> = items(list)
                        .filter_map(|entry| extension_offer(entry, &base))
                        .collect();
                    if !offers.is_empty() {
                        return Ok(offers);
                    }
                }
                Err(error) => last = error,
            }
        }
        Err(last)
    }

    pub fn install(&self, offer: &Offer) -> Result<()> {
        let folder = self.data.join("downloads");
        std::fs::create_dir_all(&folder).map_err(text)?;
        let file = folder.join(&offer.file);
        std::fs::write(&file, self.download(&offer.url, &[])?).map_err(text)?;
        let jar = file.with_extension("jar");
        let _ = std::fs::remove_file(&jar);
        if let Some(link) = &offer.jar
            && let Ok(bytes) = self.download(link, &[])
        {
            std::fs::write(&jar, bytes).map_err(text)?;
        }
        let added = self.add(&file);
        let _ = std::fs::remove_file(file);
        let _ = std::fs::remove_file(jar);
        added
    }

    pub fn browse(&self, provider: &Provider, query: &str, page: u32) -> Result<Vec<Item>> {
        let mut found: Vec<Item> = match &provider.engine {
            Engine::Dart => {
                let (operation, arguments) = if query.is_empty() {
                    ("getPopular", json!([page]))
                } else {
                    ("search", json!([query, page]))
                };
                let answer = self
                    .dart()?
                    .call(&provider.id, operation, arguments, LIMIT)
                    .map_err(text)?;
                items(&answer["list"])
                    .map(|item| self::item(item, "name", "link", "imageUrl"))
                    .collect()
            }
            Engine::CloudStream => {
                let engine = self.cloudstream()?;
                let cloud = |item| self::item(item, "name", "url", "posterUrl");
                if query.is_empty() {
                    let ask = json!({ "provider": provider.id, "page": page });
                    let home = engine.call("mainPage", ask, LIMIT).map_err(text)?;
                    items(&home["sections"])
                        .flat_map(|section| items(&section["items"]))
                        .map(cloud)
                        .collect()
                } else {
                    let ask = json!({ "provider": provider.id, "query": query, "page": page });
                    let answer = engine.call("search", ask, LIMIT).map_err(text)?;
                    items(&answer["items"]).map(cloud).collect()
                }
            }
            Engine::Extension(kind) => {
                let method = if query.is_empty() {
                    "getPopular"
                } else {
                    "search"
                };
                let ask = json!({ "sourceId": provider.id, "page": page, "query": query });
                let answer = parsed(self.extensions()?.call(*kind, method, ask))?;
                items(&answer)
                    .map(|item| self::item(item, "title", "url", "thumbnail_url"))
                    .collect()
            }
        };
        found.truncate(MOST_ITEMS);
        Ok(found)
    }

    pub fn detail(&self, provider: &Provider, item: &Item) -> Result<Detail> {
        match &provider.engine {
            Engine::Dart => {
                let answer = self
                    .dart()?
                    .call(&provider.id, "getDetail", json!([item.url]), LIMIT)
                    .map_err(text)?;
                Ok(Detail {
                    title: item.title.clone(),
                    text: plain(&string(&answer, "description")),
                    episodes: episodes(&answer["chapters"], "url"),
                })
            }
            Engine::CloudStream => {
                let ask = json!({ "provider": provider.id, "url": item.url });
                let answer = self.cloudstream()?.call("load", ask, LIMIT).map_err(text)?;
                let mut list: Vec<_> = items(&answer["episodes"])
                    .enumerate()
                    .map(|(index, episode)| {
                        let number = episode["episode"]
                            .as_i64()
                            .unwrap_or_else(|| index as i64 + 1);
                        let season = episode["season"]
                            .as_i64()
                            .map_or(String::new(), |season| format!("S{season} "));
                        let dub = episode["dub"]
                            .as_str()
                            .filter(|dub| *dub != "None")
                            .map_or(String::new(), |dub| format!(" [{dub}]"));
                        let name = string(episode, "name");
                        (
                            format!("{season}E{number} {name}{dub}"),
                            string(episode, "data"),
                        )
                    })
                    .collect();
                if list.is_empty() && answer["dataUrl"].is_string() {
                    list.push(("Play".into(), string(&answer, "dataUrl")));
                }
                Ok(Detail {
                    title: string(&answer, "name"),
                    text: plain(&string(&answer, "plot")),
                    episodes: list,
                })
            }
            Engine::Extension(kind) => {
                let engine = self.extensions()?;
                let ask = json!({ "sourceId": provider.id, "url": item.url });
                // The list matters more than the description.
                let about =
                    parsed(engine.call(*kind, "getDetails", ask.clone())).unwrap_or_default();
                let method = match kind {
                    Kind::Aniyomi => "getEpisodes",
                    Kind::Mihon => "getChapters",
                };
                let mut list = episodes(&parsed(engine.call(*kind, method, ask))?, "url");
                // These come newest first.
                list.reverse();
                Ok(Detail {
                    title: item.title.clone(),
                    text: plain(&string(&about, "description")),
                    episodes: list,
                })
            }
        }
    }

    pub fn open(&self, provider: &Provider, episode: &str) -> Result<Opened> {
        let links = match &provider.engine {
            Engine::Dart => {
                let answer = self
                    .dart()?
                    .call(&provider.id, "getVideoList", json!([episode]), LIMIT)
                    .map_err(text)?;
                items(&answer)
                    .map(|video| link(video, "url", "quality"))
                    .collect()
            }
            Engine::CloudStream => {
                let ask = json!({ "provider": provider.id, "data": episode, "timeoutMs": 60000 });
                let answer = self
                    .cloudstream()?
                    .call("loadLinks", ask, LIMIT)
                    .map_err(text)?;
                let mut links: Vec<_> = items(&answer["links"]).collect();
                links.sort_by_key(|link| -link["quality"].as_i64().unwrap_or(0));
                if links.is_empty()
                    && let Some(error) = answer["error"].as_str()
                {
                    return Err(error.into());
                }
                links
                    .into_iter()
                    .map(|video| link(video, "url", "name"))
                    .collect()
            }
            Engine::Extension(Kind::Aniyomi) => {
                let ask = json!({ "sourceId": provider.id, "url": episode });
                let engine = self.extensions()?;
                items(&parsed(engine.call(Kind::Aniyomi, "getVideoList", ask))?)
                    .map(|video| link(video, "videoUrl", "videoTitle"))
                    .collect()
            }
            Engine::Extension(Kind::Mihon) => {
                let ask = json!({ "sourceId": provider.id, "url": episode });
                let engine = self.extensions()?;
                let pages: Vec<_> = items(&parsed(engine.call(Kind::Mihon, "getPages", ask))?)
                    .map(|page| Picture {
                        url: string(page, "imageUrl"),
                        headers: Vec::new(),
                    })
                    .collect();
                return if pages.is_empty() {
                    Err("This chapter has no pages".into())
                } else {
                    Ok(Opened::Pages(pages))
                };
            }
        };
        let links: Vec<Link> = links;
        if links.is_empty() {
            return Err("This source gave no links".into());
        }
        Ok(Opened::Video(links))
    }

    /// Loads a picture no larger than it is shown.
    pub fn picture(
        &self,
        provider: &Provider,
        picture: &Picture,
        size: [u32; 2],
        wanted: impl Fn() -> bool,
    ) -> Result<RenderImage> {
        let _place = self.pictures.enter();
        if !wanted() {
            return Err("no longer needed".into());
        }
        let bytes = match provider.engine {
            // Its sites often want the extension's own cookies and headers.
            Engine::Extension(kind) => {
                let ask = json!({ "sourceId": provider.id, "url": picture.url });
                let answer = self
                    .extensions()?
                    .call(kind, "getImage", ask)
                    .map_err(text)?;
                base64::prelude::BASE64_STANDARD
                    .decode(answer.as_str().unwrap_or_default())
                    .map_err(text)?
            }
            _ => self.download(&picture.url, &picture.headers)?,
        };
        let picture = image::load_from_memory(&bytes).map_err(text)?;
        let [width, height] = size;
        let picture = if picture.width() > width || picture.height() > height {
            picture.thumbnail(width, height)
        } else {
            picture
        };
        let mut pixels = picture.into_rgba8();
        // GPUI wants blue first.
        for pixel in pixels.pixels_mut() {
            pixel.0.swap(0, 2);
        }
        Ok(RenderImage::new(smallvec::smallvec![image::Frame::new(
            pixels
        )]))
    }

    fn json(&self, link: &str) -> Result<Value> {
        serde_json::from_slice(&self.download(link, &[])?)
            .map_err(|_| "This link isn't a source repository".into())
    }

    fn download(&self, link: &str, headers: &[(String, String)]) -> Result<Vec<u8>> {
        let mut request = self.http.get(link);
        for (name, value) in headers {
            request = request.header(name, value);
        }
        request
            .call()
            .map_err(text)?
            .body_mut()
            .with_config()
            .limit(64 << 20)
            .read_to_vec()
            .map_err(text)
    }
}

impl Clearance {
    #[cfg_attr(not(windows), allow(dead_code))]
    fn new(session: &Session) -> Self {
        // The check's own cookie says which part of the site it is for.
        let site = session
            .cookies
            .iter()
            .find(|cookie| cookie["name"] == "cf_clearance")
            .and_then(|cookie| cookie["domain"].as_str())
            .map(|domain| domain.trim_start_matches('.'))
            .filter(|domain| !domain.is_empty())
            .unwrap_or(host(&session.url));
        Self {
            site: site.to_owned(),
            cookies: session
                .cookies
                .iter()
                .filter_map(|cookie| {
                    Some((cookie["name"].as_str()?.to_owned(), cookie["value"].clone()))
                })
                .collect::<serde_json::Map<_, _>>()
                .into(),
            agent: session.agent.clone(),
        }
    }
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn host(url: &str) -> &str {
    let rest = url.split_once("://").map_or(url, |(_, rest)| rest);
    let site = rest.split(['/', '?', '#']).next().unwrap_or_default();
    site.split(':').next().unwrap_or_default()
}

fn is_on_site(host: &str, site: &str) -> bool {
    host.strip_suffix(site)
        .is_some_and(|before| before.is_empty() || before.ends_with('.'))
}

/// Starts an engine when it isn't running (any more).
fn running<T>(
    slot: &Mutex<Option<Arc<T>>>,
    is_running: impl Fn(&T) -> bool,
    start: impl FnOnce() -> Result<Arc<T>>,
) -> Result<Arc<T>> {
    let mut slot = slot.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(engine) = slot.as_ref().filter(|engine| is_running(engine)) {
        return Ok(engine.clone());
    }
    let engine = start()?;
    *slot = Some(engine.clone());
    Ok(engine)
}

fn text(error: impl std::fmt::Display) -> String {
    error.to_string()
}

/// Shortens every web address to its site, because the rest can hold private codes.
pub fn only_hosts(message: &str) -> String {
    let mut kept = String::new();
    let mut rest = message;
    while let Some(at) = rest.find("://") {
        let (before, after) = rest.split_at(at + 3);
        kept.push_str(before);
        let end = after
            .find(|c: char| c.is_whitespace() || "\"'<>),".contains(c))
            .unwrap_or(after.len());
        let address = &after[..end];
        let site = address.split(['/', '?', '#']).next().unwrap_or_default();
        // A name and password can stand before the site.
        kept.push_str(site.rsplit('@').next().unwrap_or_default());
        if site.len() < address.len() {
            kept.push_str("/…");
        }
        rest = &after[end..];
    }
    kept + rest
}

/// Descriptions can hold web page code and be very long.
fn plain(description: &str) -> String {
    let mut inside = false;
    let kept: String = description
        .chars()
        .filter(|c| match c {
            '<' => {
                inside = true;
                false
            }
            '>' if inside => {
                inside = false;
                false
            }
            _ => !inside,
        })
        .collect();
    let words: Vec<_> = kept.split_whitespace().take(100).collect();
    words.join(" ")
}

fn has_extension(path: &Path, extension: &str) -> bool {
    path.extension()
        .is_some_and(|found| found.eq_ignore_ascii_case(extension))
}

fn items(value: &Value) -> impl Iterator<Item = &Value> {
    value.as_array().into_iter().flatten()
}

fn string(value: &Value, key: &str) -> String {
    value[key].as_str().unwrap_or_default().to_owned()
}

/// The extension engine puts JSON inside a string.
fn parsed(answer: engines::Result<Value>) -> Result<Value> {
    let answer = answer.map_err(text)?;
    serde_json::from_str(answer.as_str().unwrap_or_default()).map_err(text)
}

fn headers(value: &Value) -> Vec<(String, String)> {
    value
        .as_object()
        .into_iter()
        .flatten()
        .filter_map(|(name, value)| Some((name.clone(), value.as_str()?.to_owned())))
        .collect()
}

fn item(value: &Value, title: &str, url: &str, picture: &str) -> Item {
    Item {
        title: string(value, title),
        url: string(value, url),
        picture: value[picture]
            .as_str()
            .filter(|url| url.starts_with("http"))
            .map(|url| Picture {
                url: url.into(),
                headers: headers(&value["posterHeaders"]),
            }),
    }
}

fn episodes(value: &Value, url: &str) -> Vec<(String, String)> {
    items(value)
        .map(|episode| (string(episode, "name"), string(episode, url)))
        .collect()
}

fn link(value: &Value, url: &str, name: &str) -> Link {
    let mut stream = StreamOptions {
        styled_subtitles: true,
        headers: headers(&value["headers"]),
        ..Default::default()
    };
    let mut referer = string(value, "referer");
    stream.headers.retain(|(name, value)| {
        let is_referer = name.eq_ignore_ascii_case("referer");
        if is_referer {
            referer.clone_from(value);
        }
        !is_referer
    });
    stream.clear_keys.extend(ClearKey::new(
        value["drm"]["kid"].as_str().unwrap_or_default(),
        value["drm"]["key"].as_str().unwrap_or_default(),
    ));
    Link {
        name: string(value, name),
        url: string(value, url),
        referer,
        stream,
    }
}

/// Names come from the internet, so they must not leave the folder.
fn file_name(name: &str, extension: &str) -> String {
    let safe: String = name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect();
    format!("{safe}.{extension}")
}

fn cloudstream_offer(entry: &Value) -> Option<Offer> {
    let name = entry["internalName"].as_str().or(entry["name"].as_str())?;
    Some(Offer {
        name: entry["name"].as_str().unwrap_or(name).into(),
        about: format!("CloudStream {}", string(entry, "language")),
        file: file_name(name, "cs3"),
        url: entry["url"].as_str()?.into(),
        jar: None,
    })
}

/// Reads an entry of `index.json`, or of the older `index.min.json`.
fn extension_offer(entry: &Value, base: &str) -> Option<Offer> {
    let package = entry["packageName"].as_str().or(entry["pkg"].as_str())?;
    let url = match entry["resources"]["apkUrl"].as_str() {
        Some(url) if url.starts_with("http") => url.to_owned(),
        Some(url) => format!("{base}/apk/{}", url.rsplit('/').next()?),
        None => format!("{base}/apk/{}", entry["apk"].as_str()?),
    };
    let jar = entry["resources"]["jarUrl"]
        .as_str()
        .map(str::to_owned)
        .or_else(|| Some(format!("{}.jar", url.strip_suffix(".apk")?)));
    let anime = package.contains("animeextension");
    Some(Offer {
        name: string(entry, "name"),
        about: format!(
            "{} {}",
            if anime { "Aniyomi" } else { "Mihon" },
            string(entry, "lang")
        ),
        file: file_name(package, "apk"),
        url,
        jar,
    })
}

/// Lets a few pictures load at a time.
struct Gate {
    free: Mutex<usize>,
    changed: Condvar,
}

struct Place<'a>(&'a Gate);

impl Gate {
    fn new(places: usize) -> Self {
        Self {
            free: Mutex::new(places),
            changed: Condvar::new(),
        }
    }

    fn enter(&self) -> Place<'_> {
        let free = self.free.lock().unwrap_or_else(PoisonError::into_inner);
        let mut free = self
            .changed
            .wait_while(free, |free| *free == 0)
            .unwrap_or_else(PoisonError::into_inner);
        *free -= 1;
        Place(self)
    }
}

impl Drop for Place<'_> {
    fn drop(&mut self) {
        *self.0.free.lock().unwrap_or_else(PoisonError::into_inner) += 1;
        self.0.changed.notify_one();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_both_kinds_of_extension_lists() {
        let old = json!({ "name": "A", "pkg": "x.animeextension.a", "apk": "a.apk", "lang": "en" });
        let offer = extension_offer(&old, "https://x/repo").unwrap();
        assert_eq!(offer.url, "https://x/repo/apk/a.apk");
        assert_eq!(offer.about, "Aniyomi en");
        let new = json!({ "name": "B", "packageName": "x.extension.b",
            "resources": { "apkUrl": "https://y/b.apk", "jarUrl": "https://y/c.jar" } });
        let offer = extension_offer(&new, "https://x/repo").unwrap();
        assert_eq!(offer.url, "https://y/b.apk");
        assert_eq!(offer.jar.unwrap(), "https://y/c.jar");
    }

    #[test]
    fn a_passed_check_covers_its_whole_site_and_no_other() {
        let session = Session {
            url: "https://www.a.example/x?y".into(),
            agent: "Browser".into(),
            cookies: vec![
                json!({ "name": "cf_clearance", "value": "1", "domain": ".a.example" }),
                json!({ "name": "other", "value": "2", "domain": "www.a.example" }),
            ],
        };
        let held = Clearance::new(&session);
        assert_eq!(held.cookies, json!({ "cf_clearance": "1", "other": "2" }));
        for (url, covered) in [
            ("https://a.example/", true),
            ("https://img.a.example:443/1.jpg", true),
            ("https://ba.example/", false),
            ("https://a.example.evil/", false),
        ] {
            assert_eq!(is_on_site(host(url), &held.site), covered, "{url}");
        }
    }

    #[test]
    fn descriptions_lose_their_page_code() {
        assert_eq!(
            plain("<b>Old</b>\n\n film <a href='x'>here</a>"),
            "Old film here"
        );
    }

    #[test]
    fn the_log_keeps_only_the_site_of_a_link() {
        assert_eq!(
            only_hosts("HTTP 403 for https://me:pw@a.example/x.m3u8?token=1, \"http://b.example\""),
            "HTTP 403 for https://a.example/…, \"http://b.example\""
        );
        let video = json!({ "url": "https://a.example/x.m3u8?token=1", "name": "HD" });
        assert_eq!(
            link(&video, "url", "name").describe(),
            "\"HD\", https://a.example/…, .m3u8, 0 headers, referer no, 0 keys"
        );
    }

    #[test]
    fn file_names_stay_in_the_folder() {
        assert_eq!(file_name("../../a b", "cs3"), "______a_b.cs3");
    }

    #[test]
    fn a_link_keeps_its_headers_and_key() {
        let kid = "a".repeat(32);
        let video = json!({ "url": "https://x/a.mpd", "name": "HD",
            "headers": { "Referer": "https://r", "Origin": "https://o" },
            "drm": { "kid": kid, "key": kid } });
        let link = link(&video, "url", "name");
        assert_eq!(link.referer, "https://r");
        assert_eq!(link.stream.headers, [("Origin".into(), "https://o".into())]);
        assert_eq!(link.stream.clear_keys.len(), 1);
    }
}
