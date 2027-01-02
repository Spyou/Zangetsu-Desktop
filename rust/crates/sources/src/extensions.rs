//! Aniyomi extensions (video) and Mihon extensions (manga). Both run in one
//! engine in its own process, which starts when it is needed.

use std::{
    path::Path,
    sync::{Arc, LazyLock, Mutex},
    time::Duration,
};

use base::models::{
    AudioKind, Container, Episode, Headers, MediaDetail, MediaItem, MediaStatus, MediaType,
    Subtitle, VideoSource,
};
use base64::{Engine as _, prelude::BASE64_STANDARD};
pub use engines::Kind as Flavor;
use engines::{Extensions as Engine, Needs};
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

pub use crate::index::{Extension, Inside};
use crate::{
    Error, Ground, Page, Result, Row, index,
    mangayomi::{date, headers, text},
    shelf::{Installed, Kind, Repo, write_whole},
    slot::{Slot, lock},
};

const IDLE: Duration = Duration::from_secs(20 * 60);

/// An extension that is on this PC.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Package {
    #[serde(flatten)]
    pub about: Extension,
    /// Where updates come from.
    pub repo: String,
    /// What the engine found in it.
    pub loaded: Vec<Loaded>,
}

/// A source as the engine describes it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Loaded {
    pub id: i64,
    pub name: String,
    pub lang: String,
    #[serde(rename = "baseUrl", default)]
    pub website: String,
    #[serde(default)]
    pub headers: Headers,
    #[serde(default, rename = "pkg")]
    package: Option<String>,
}

pub struct Extensions {
    ground: Ground,
    engine: Slot<Engine>,
    /// One installs at a time, because all share the engine.
    changing: Mutex<()>,
    broken: Mutex<Vec<(Flavor, String)>>,
}

fn kind(flavor: Flavor) -> Kind {
    match flavor {
        Flavor::Aniyomi => Kind::Aniyomi,
        Flavor::Mihon => Kind::Mihon,
    }
}

/// The engine answers with JSON inside a text, as Android did.
fn inner(answer: Value) -> engines::Result<Value> {
    match answer.as_str() {
        Some(text) => {
            serde_json::from_str(text).map_err(|error| engines::Error::Answer(error.to_string()))
        }
        None => Ok(answer),
    }
}

fn list(engine: &Engine, flavor: Flavor) -> engines::Result<Vec<Loaded>> {
    let found = inner(engine.call(flavor, "listSources", json!({}))?)?;
    serde_json::from_value(found).map_err(|error| engines::Error::Answer(error.to_string()))
}

/// The ending of an old file during an update.
const ENDINGS: [(&str, &str); 2] = [("apk", "old"), ("jar", "old-jar")];

fn put_aside(path: &Path) -> std::io::Result<()> {
    for (ending, old) in ENDINGS {
        let file = path.with_extension(ending);
        if file.is_file() {
            std::fs::rename(&file, path.with_extension(old))?;
        }
    }
    Ok(())
}

fn put_back(path: &Path) -> std::io::Result<()> {
    if !path.with_extension("old").is_file() {
        return Ok(());
    }
    for (ending, old) in ENDINGS {
        let (file, old) = (path.with_extension(ending), path.with_extension(old));
        let _ = std::fs::remove_file(&file);
        if old.is_file() {
            std::fs::rename(old, file)?;
        }
    }
    Ok(())
}

impl Extensions {
    pub fn new(ground: Ground) -> Self {
        Self {
            ground,
            engine: Slot::new(Engine::is_running),
            changing: Mutex::default(),
            broken: Mutex::default(),
        }
    }

    fn start(&self) -> Result<Arc<Engine>> {
        let ground = &self.ground;
        for flavor in [Flavor::Aniyomi, Flavor::Mihon] {
            // The app ended in the middle of an update.
            let files = std::fs::read_dir(ground.shelf.folder(kind(flavor)));
            for file in files.into_iter().flatten().flatten() {
                if file.path().extension().is_some_and(|end| end == "old") {
                    put_back(&file.path().with_extension("apk"))?;
                }
            }
        }
        let needs = Needs {
            proxy: ground.lane.port()?,
            ..Needs::extensions()
        };
        let engine = Engine::start(
            &ground.programs.java()?,
            &ground.programs.extensions(),
            &ground.data.join("extensions"),
            needs,
        )?;
        for pass in ground.passes.imports() {
            engine.call(Flavor::Mihon, "importCookies", pass)?;
        }
        let mut broken = Vec::new();
        for flavor in [Flavor::Aniyomi, Flavor::Mihon] {
            let installed = ground.shelf.all_sources::<Package>(kind(flavor))?;
            if installed.is_empty() {
                continue;
            }
            let folder = ground.shelf.folder(kind(flavor));
            engine.call(flavor, "loadInstalled", json!({ "dir": folder }))?;
            let found = list(&engine, flavor)?;
            for mut package in installed {
                let loaded = of_package(&found, &package.id);
                if loaded.is_empty() {
                    broken.push((flavor, package.data.about.name));
                } else if loaded != package.data.loaded {
                    // The person can choose another website in its settings.
                    package.data.loaded = loaded;
                    let shelf = &ground.shelf;
                    shelf.update_source(kind(flavor), "", &package.id, &package.data)?;
                }
            }
        }
        *lock(&self.broken) = broken;
        Ok(Arc::new(engine))
    }

    fn with<R>(&self, run: impl Fn(&Engine) -> engines::Result<R>) -> Result<R> {
        self.engine.with(|| self.start(), run)
    }

    /// Starts the engine, so that the first source doesn't have to wait for it.
    pub fn warm_up(&self) -> Result<()> {
        self.engine.get(|| self.start()).map(drop)
    }

    /// The names of extensions that didn't load when the engine started.
    pub fn broken(&self) -> Vec<(Flavor, String)> {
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
            for pass in self.ground.passes.imports() {
                engine.call(Flavor::Mihon, "importCookies", pass)?;
            }
            // It also keeps the page with the check.
            engine.call(Flavor::Mihon, "clearHttpCache", json!({}))?;
        }
        Ok(())
    }

    pub fn add_repo(&self, profile: &str, flavor: Flavor, link: &str) -> Result<Vec<Extension>> {
        self.ground.shelf.check_own(profile)?;
        let folder = index::repo_folder(link)?;
        let offers = index::fetch(&self.ground.http, &folder)?;
        let shelf = &self.ground.shelf;
        shelf.put_repo(profile, kind(flavor), &folder, &offers)?;
        Ok(offers)
    }

    pub fn repos(&self, profile: &str, flavor: Flavor) -> Result<Vec<Repo<Vec<Extension>>>> {
        self.ground.shelf.repos(profile, kind(flavor))
    }

    /// One that can't be reached keeps what it had.
    pub fn refresh_repo(&self, flavor: Flavor, url: &str) -> Result<()> {
        let offers = index::fetch(&self.ground.http, url)?;
        self.ground.shelf.refresh_repo(kind(flavor), url, &offers)
    }

    pub fn remove_repo(&self, profile: &str, flavor: Flavor, url: &str) -> Result<()> {
        self.ground.shelf.remove_repo(profile, kind(flavor), url)
    }

    /// The `id` of each is its package.
    pub fn installed(&self, profile: &str, flavor: Flavor) -> Result<Vec<Installed<Package>>> {
        self.ground.shelf.sources(profile, kind(flavor))
    }

    /// Downloads it and tries it. The old version comes back if that fails.
    fn place(&self, flavor: Flavor, repo: &str, offer: &Extension) -> Result<Package> {
        let bytes = index::download(&self.ground.http, &offer.apk)?;
        if !bytes.starts_with(b"PK") {
            return Err(Error::Wrong("The download isn't an extension".into()));
        }
        // Without it the engine makes one from the `.apk`.
        let jar = offer.jar.as_ref().and_then(|link| {
            let bytes = index::download(&self.ground.http, link).ok()?;
            bytes.starts_with(b"PK").then_some(bytes)
        });
        let path = self.ground.shelf.path(kind(flavor), "", &offer.package);
        // Without this, Windows doesn't let go of the old file.
        let release = json!({ "pkg": offer.package });
        self.with(|engine| engine.call(flavor, "prepareExtensionUpdate", release.clone()))?;
        put_aside(&path)?;
        // The engine only takes one that is newer than the `.apk`.
        let loaded = write_whole(&path, &bytes)
            .and_then(|()| match &jar {
                Some(jar) => write_whole(&path.with_extension("jar"), jar),
                None => Ok(()),
            })
            .map_err(Error::File)
            .and_then(|()| {
                self.with(|engine| {
                    let file = json!({ "apkPath": path });
                    engine.call(flavor, "installExtension", file)?;
                    Ok(of_package(&list(engine, flavor)?, &offer.package))
                })
            });
        let loaded = loaded.and_then(|loaded| {
            let empty = || Error::Wrong("There is no source in this extension".into());
            (!loaded.is_empty()).then_some(loaded).ok_or_else(empty)
        });
        if loaded.is_err() {
            // What it did inside the engine is unknown, so that ends too.
            self.engine.stop();
            for (ending, _) in ENDINGS {
                let _ = std::fs::remove_file(path.with_extension(ending));
            }
            put_back(&path)?;
        } else {
            for (_, old) in ENDINGS {
                let _ = std::fs::remove_file(path.with_extension(old));
            }
        }
        Ok(Package {
            about: offer.clone(),
            repo: repo.into(),
            loaded: loaded?,
        })
    }

    pub fn install(
        &self,
        profile: &str,
        flavor: Flavor,
        repo: &str,
        offer: &Extension,
    ) -> Result<()> {
        let shelf = &self.ground.shelf;
        shelf.check_own(profile)?;
        let _changing = lock(&self.changing);
        let id = &offer.package;
        let here: Option<Package> = shelf.source(kind(flavor), "", id)?;
        let package = match here {
            // Another profile has it already.
            Some(here) if here.about.code >= offer.code => here,
            _ => self.place(flavor, repo, offer)?,
        };
        shelf.put_source(profile, kind(flavor), "", id, &package)
    }

    /// From the repo that each came from.
    pub fn updates(&self, profile: &str, flavor: Flavor) -> Result<Vec<(String, Extension)>> {
        let repos = self.repos(profile, flavor)?;
        let installed = self.installed(profile, flavor)?.into_iter();
        Ok(installed
            .filter_map(|package| {
                let repo = repos.iter().find(|repo| repo.url == package.data.repo)?;
                let mut offers = repo.data.iter();
                let offer = offers.find(|offer| offer.package == package.id)?;
                (offer.code > package.data.about.code).then(|| (repo.url.clone(), offer.clone()))
            })
            .collect())
    }

    /// Switches nothing on, and keeps the old version when the new one fails.
    pub fn update(&self, flavor: Flavor, repo: &str, offer: &Extension) -> Result<()> {
        let _changing = lock(&self.changing);
        let shelf = &self.ground.shelf;
        let id = &offer.package;
        if shelf.source::<Package>(kind(flavor), "", id)?.is_none() {
            return Err(Error::NotInstalled);
        }
        let package = self.place(flavor, repo, offer)?;
        shelf.update_source(kind(flavor), "", id, &package)
    }

    pub fn uninstall(&self, profile: &str, flavor: Flavor, package: &str) -> Result<()> {
        let _changing = lock(&self.changing);
        let shelf = &self.ground.shelf;
        shelf.check_own(profile)?;
        if let Some(engine) = self.engine.running() {
            let release = json!({ "pkg": package });
            engine.call(flavor, "prepareExtensionUpdate", release)?;
        }
        shelf.remove_source(profile, kind(flavor), "", package)?;
        // Other profiles may still have it.
        let path = shelf.path(kind(flavor), "", package);
        if path.is_file()
            && let Some(engine) = self.engine.running()
        {
            engine.call(flavor, "installExtension", json!({ "apkPath": path }))?;
        }
        Ok(())
    }

    pub fn set_on(&self, profile: &str, flavor: Flavor, package: &str, on: bool) -> Result<()> {
        let shelf = &self.ground.shelf;
        shelf.set_on(profile, kind(flavor), "", package, on)
    }

    /// One of the sources inside a package.
    pub fn open(&self, flavor: Flavor, id: i64) -> Result<Source<'_>> {
        let shelf = &self.ground.shelf;
        let packages = shelf.all_sources::<Package>(kind(flavor))?;
        packages
            .into_iter()
            .find_map(|package| {
                let is_adult = package.data.about.is_adult;
                let mut loaded = package.data.loaded.into_iter();
                let about = loaded.find(|source| source.id == id)?;
                Some(Source {
                    all: self,
                    flavor,
                    about,
                    is_adult,
                })
            })
            .ok_or(Error::NotInstalled)
    }
}

fn of_package(found: &[Loaded], package: &str) -> Vec<Loaded> {
    let found = found.iter();
    found
        .filter(|source| source.package.as_deref() == Some(package))
        .cloned()
        .collect()
}

/// A source that can be asked.
pub struct Source<'a> {
    all: &'a Extensions,
    flavor: Flavor,
    pub about: Loaded,
    pub is_adult: bool,
}

/// The id of the phones, so that My List and history fit together.
pub fn key(flavor: Flavor, id: i64) -> String {
    match flavor {
        Flavor::Aniyomi => format!("ani:{id}"),
        Flavor::Mihon => format!("mihon:{id}"),
    }
}

/// The other way round.
pub fn from_key(key: &str) -> Option<(Flavor, i64)> {
    let (name, id) = key.split_once(':')?;
    let flavor = match name {
        "ani" => Flavor::Aniyomi,
        "mihon" => Flavor::Mihon,
        _ => return None,
    };
    Some((flavor, id.parse().ok()?))
}

impl Source<'_> {
    pub fn key(&self) -> String {
        key(self.flavor, self.about.id)
    }

    fn media(&self) -> MediaType {
        match self.flavor {
            Flavor::Aniyomi => MediaType::Anime,
            Flavor::Mihon => MediaType::Manga,
        }
    }

    fn call(&self, method: &str, mut arguments: Value) -> Result<Value> {
        arguments["sourceId"] = self.about.id.to_string().into();
        self.all
            .with(|engine| engine.call(self.flavor, method, arguments.clone()))
    }

    fn read(&self, method: &str, arguments: Value) -> Result<Value> {
        Ok(inner(self.call(method, arguments)?)?)
    }

    /// The marker tells the phones and us to load the picture through the
    /// extension, which has the cookies of its site.
    fn cover_headers(&self) -> Headers {
        let mut headers = self.about.headers.clone();
        let has_referer = headers
            .keys()
            .any(|name| name.eq_ignore_ascii_case("referer"));
        if !has_referer && !self.about.website.is_empty() {
            headers.insert("Referer".into(), self.about.website.clone());
        }
        let marker = match self.flavor {
            Flavor::Aniyomi => "x-ani-src",
            Flavor::Mihon => "x-mihon-src",
        };
        headers.insert(marker.into(), self.about.id.to_string());
        headers
    }

    fn titles(&self, method: &str, arguments: Value) -> Result<Vec<MediaItem>> {
        let found = self.read(method, arguments)?;
        let found = found.as_array().into_iter().flatten();
        let cover_headers = self.cover_headers();
        Ok(found
            .filter_map(|title| {
                Some(MediaItem {
                    cover: text(&title["thumbnail_url"]),
                    cover_headers: Some(cover_headers.clone()),
                    genres: genres(&title["genre"]),
                    status: status(&title["status"]),
                    is_adult: self.is_adult,
                    ..MediaItem::new(
                        self.key(),
                        self.media(),
                        text(&title["url"])?,
                        text(&title["title"]).unwrap_or_default(),
                    )
                })
            })
            .collect())
    }

    /// Pages start at 1. An empty one is the end.
    pub fn popular(&self, page: u32) -> Result<Vec<MediaItem>> {
        self.titles("getPopular", json!({ "page": page }))
    }

    pub fn latest(&self, page: u32) -> Result<Vec<MediaItem>> {
        self.titles("getLatest", json!({ "page": page }))
    }

    /// `filters` is what the person chose of [`Self::filters`].
    pub fn search(&self, query: &str, page: u32, filters: Option<&str>) -> Result<Vec<MediaItem>> {
        let filters = filters.unwrap_or_default();
        let ask = json!({ "query": query, "page": page, "filters": filters });
        self.titles("search", ask)
    }

    /// The source's own filters, as the engine describes them.
    pub fn filters(&self) -> Result<Value> {
        self.read("getFilterList", json!({}))
    }

    pub fn home(&self) -> Result<Vec<Row>> {
        let (popular, latest) = std::thread::scope(|scope| {
            let latest = scope.spawn(|| self.latest(1));
            (self.popular(1), latest.join())
        });
        let latest = latest.ok().and_then(Result::ok).unwrap_or_default();
        let popular = match popular {
            Err(error) if latest.is_empty() => return Err(error),
            popular => popular.unwrap_or_default(),
        };
        let row = |title: &str, more: &str, items| Row {
            title: title.into(),
            items,
            more: Some(more.into()),
        };
        let mut rows = vec![
            row("Popular", "popular", popular),
            row("Latest", "latest", latest),
        ];
        rows.retain(|row| !row.items.is_empty());
        Ok(rows)
    }

    pub fn detail(&self, url: &str) -> Result<MediaDetail> {
        let ask = json!({ "url": url });
        let (about, episodes) = std::thread::scope(|scope| {
            let about = scope.spawn(|| self.read("getDetails", ask.clone()));
            let episodes = self.episodes(url);
            (about.join(), episodes)
        });
        // Without one of them the page is still worth showing.
        let about = about.ok().and_then(Result::ok);
        let episodes = match episodes {
            Err(error) if about.is_none() => return Err(error),
            episodes => episodes.unwrap_or_default(),
        };
        let about = about.unwrap_or_default();
        let mut detail: MediaDetail = serde_json::from_value(json!({
            "id": url, "url": url, "sourceId": self.key(), "type": self.media(),
            "title": text(&about["title"]).unwrap_or_default(),
        }))
        .map_err(|error| Error::Wrong(error.to_string()))?;
        detail.cover = text(&about["thumbnail_url"]);
        detail.cover_headers = Some(self.cover_headers());
        detail.description = text(&about["description"]);
        detail.status = status(&about["status"]).unwrap_or_default();
        detail.genres = genres(&about["genre"]);
        for maker in [&about["author"], &about["artist"]] {
            if let Some(maker) = text(maker).filter(|maker| !detail.studios.contains(maker)) {
                detail.studios.push(maker);
            }
        }
        detail.is_adult = self.is_adult;
        detail.episodes = episodes;
        Ok(detail)
    }

    /// Episodes or chapters, from the first to the last.
    pub fn episodes(&self, url: &str) -> Result<Vec<Episode>> {
        let (method, number, letters) = match self.flavor {
            Flavor::Aniyomi => ("getEpisodes", "episode_number", "ep"),
            Flavor::Mihon => ("getChapters", "chapter_number", "ch"),
        };
        let found = self.read(method, json!({ "url": url }))?;
        let found = found.as_array().into_iter().flatten();
        let mut episodes: Vec<Episode> = found
            .filter_map(|entry| {
                let url = text(&entry["url"])?;
                let title = text(&entry["name"]).unwrap_or_default();
                let number = entry[number].as_f64().filter(|number| *number >= 0.);
                // A single-precision number: 12.1 came as 12.100000381.
                let number = number.map(|number| (number * 1000.).round() / 1000.);
                let number = match self.flavor {
                    Flavor::Aniyomi => number,
                    Flavor::Mihon => number.or_else(|| chapter_number(&title)),
                };
                let group = text(&entry["scanlator"]);
                // The phones' ids. Progress is saved under them.
                let id = match (number, &group) {
                    (Some(number), Some(group)) => format!("{letters}-{number:.1}-{group}"),
                    (Some(number), None) => format!("{letters}-{number:.1}"),
                    (None, _) => url.clone(),
                };
                let mut episode: Episode =
                    serde_json::from_value(json!({ "id": id, "url": url, "title": title })).ok()?;
                episode.number = number;
                let uploaded = entry["date_upload"].as_i64().filter(|time| *time > 0);
                episode.date = uploaded.and_then(|time| date(&time.into()));
                episode.thumbnail = text(&entry["preview_url"]);
                episode.filler = entry["fillermark"] == true;
                episode.scanlator = group;
                Some(episode)
            })
            .collect();
        // They come with the newest first.
        episodes.reverse();
        if episodes.iter().all(|episode| episode.number.is_some()) {
            episodes.sort_by(|left, right| {
                let (left, right) = (left.number, right.number);
                left.partial_cmp(&right)
                    .unwrap_or(std::cmp::Ordering::Equal)
            });
        }
        Ok(episodes)
    }

    pub fn videos(&self, episode: &str) -> Result<Vec<VideoSource>> {
        let found = self.read("getVideoList", json!({ "url": episode }))?;
        let found: Vec<_> = found.as_array().cloned().unwrap_or_default();
        let titles: Vec<_> = found
            .iter()
            .map(|video| audio(text(&video["videoTitle"])))
            .collect();
        // When one says that it is dubbed, those that say nothing aren't.
        let has_dub = titles.iter().any(|(kind, _)| *kind == AudioKind::Dub);
        let videos = found.iter().zip(titles).filter_map(|(video, title)| {
            let url = text(&video["videoUrl"])?;
            let (kind, quality) = title;
            let tracks = video["subtitleTracks"].as_array().into_iter().flatten();
            Some(VideoSource {
                container: container(&url),
                kind: match kind {
                    AudioKind::Unknown if has_dub => AudioKind::Sub,
                    kind => kind,
                },
                label: quality.clone(),
                quality,
                headers: headers(&video["headers"]),
                subtitles: tracks
                    .filter_map(|track| {
                        Some(Subtitle {
                            url: text(&track["url"])?,
                            lang: text(&track["lang"]).unwrap_or_default(),
                            ..Default::default()
                        })
                    })
                    .collect(),
                url,
                ..Default::default()
            })
        });
        Ok(videos.collect())
    }

    /// Load each with [`Self::image`]: some addresses only mean something there.
    pub fn pages(&self, chapter: &str) -> Result<Vec<Page>> {
        let found = self.read("getPages", json!({ "url": chapter }))?;
        let found = found.as_array().into_iter().flatten();
        Ok(found
            .filter_map(|page| {
                Some(Page {
                    url: text(&page["imageUrl"])?,
                    headers: headers(&page["headers"]),
                })
            })
            .collect())
    }

    /// A cover or a page, with the extension's own cookies and headers.
    pub fn image(&self, url: &str) -> Result<Vec<u8>> {
        let answer = self.call("getImage", json!({ "url": url }))?;
        BASE64_STANDARD
            .decode(answer.as_str().unwrap_or_default())
            .map_err(|_| Error::Wrong("This isn't a picture".into()))
    }

    /// Where the title is on the source's website.
    pub fn web_link(&self, url: &str) -> Result<String> {
        let answer = self.call("webUrl", json!({ "url": url }))?;
        Ok(crate::web_link(answer.as_str().unwrap_or_default())?.into())
    }

    /// The fields of its own settings. Empty when it has none.
    pub fn settings(&self) -> Result<Vec<Value>> {
        if self.call("hasSourceSettings", json!({}))? != true {
            return Ok(Vec::new());
        }
        let fields = self.read("readSourceSettings", json!({}))?;
        Ok(fields.as_array().cloned().unwrap_or_default())
    }

    pub fn save_setting(&self, name: &str, value: &Value) -> Result<()> {
        let ask = json!({ "key": name, "value": value });
        if self.call("writeSourceSetting", ask)? == false {
            return Err(Error::Wrong("The source didn't take this setting".into()));
        }
        Ok(())
    }
}

pub(crate) fn container(url: &str) -> Container {
    let path = url.split(['?', '#']).next().unwrap_or_default();
    let path = path.to_lowercase();
    if path.starts_with("magnet:") || path.ends_with(".torrent") {
        Container::Torrent
    } else if path.ends_with(".m3u8") {
        Container::Hls
    } else if path.ends_with(".mp4") {
        Container::Mp4
    } else {
        Container::Unknown
    }
}

fn genres(value: &Value) -> Vec<String> {
    let all = value.as_str().unwrap_or_default().split(',');
    all.map(str::trim)
        .filter(|genre| !genre.is_empty())
        .map(str::to_owned)
        .collect()
}

fn status(value: &Value) -> Option<MediaStatus> {
    match value.as_i64()? {
        1 => Some(MediaStatus::Ongoing),
        2 | 4 => Some(MediaStatus::Completed),
        5 => Some(MediaStatus::Cancelled),
        6 => Some(MediaStatus::Hiatus),
        _ => None,
    }
}

/// A source without a field for it writes `Dub - 1080p` as the name of a video.
fn audio(title: Option<String>) -> (AudioKind, Option<String>) {
    static WORD: LazyLock<Option<Regex>> = LazyLock::new(|| {
        Regex::new(
            r"(?i)\b(hard[\s-]?sub(?:bed)?|soft[\s-]?sub(?:bed)?|dub(?:bed)?|sub(?:bed)?|raw)\b",
        )
        .ok()
    });
    let Some(title) = title else {
        return (AudioKind::Unknown, None);
    };
    let Some(found) = WORD.as_ref().and_then(|word| word.find(&title)) else {
        return (AudioKind::Unknown, Some(title));
    };
    let word = found.as_str().to_lowercase();
    let kind = match word.as_str() {
        "raw" => AudioKind::Raw,
        word if word.starts_with("dub") => AudioKind::Dub,
        _ => AudioKind::Sub,
    };
    let loose = |letter: char| letter.is_whitespace() || "-–—·•|:/()[]".contains(letter);
    let before = title[..found.start()].trim_matches(loose);
    let after = title[found.end()..].trim_matches(loose);
    let rest = match (before, after) {
        ("", rest) | (rest, "") => rest.to_owned(),
        (before, after) => format!("{before} - {after}"),
    };
    (kind, (!rest.is_empty()).then_some(rest))
}

/// Many sources only write the number in the name.
fn chapter_number(name: &str) -> Option<f64> {
    static FORMS: LazyLock<Vec<Regex>> = LazyLock::new(|| {
        [
            r"(?i)(?:chapter|chap|ch)\.?\s*(\d+(?:\.\d+)?)",
            r"#\s*(\d+(?:\.\d+)?)",
            r"(?:^|[^\d.])(\d+(?:\.\d+)?)(?:[^\d.]|$)",
        ]
        .iter()
        .filter_map(|form| Regex::new(form).ok())
        .collect()
    });
    FORMS
        .iter()
        .find_map(|form| form.captures(name)?.get(1)?.as_str().parse().ok())
}

#[cfg(test)]
mod tests;
