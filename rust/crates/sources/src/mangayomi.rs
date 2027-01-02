//! Mangayomi sources: video, manga and novels, written in JavaScript or Dart.
//! Those in JavaScript run inside the app, and those in Dart in a helper beside
//! it. Both give the same answers.

use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::{Duration, Instant},
};

use base::{
    http::{self, Http},
    models::{
        Container, Episode, Headers, MediaDetail, MediaItem, MediaStatus, MediaType, Subtitle,
        VideoSource,
    },
    settings::Settings,
};
use engines::DartSources;
use ring::digest;
use scripts::{web::Web, zangetsu::Script};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use url::Url;

use crate::{
    Error, Ground, Page, Result, Row, is_newer,
    lane::Lane,
    passes::Passes,
    shelf::{Installed, Kind, Repo, Shelf},
    web_link,
};

const KIND: Kind = Kind::Mangayomi;
const IDLE: Duration = Duration::from_secs(5 * 60);
const WAIT: Duration = Duration::from_secs(60);
const MOST_CODE: usize = 2 << 20;
/// The files of a repo whose link is only a folder.
const INDEXES: [&str; 4] = [
    "index.json",
    "anime_index.json",
    "manga_index.json",
    "novel_index.json",
];

/// A source as its repo describes it. Some fields are for the source itself.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Offer {
    pub id: i64,
    pub name: String,
    pub base_url: String,
    pub source_code_url: String,
    pub version: String,
    pub lang: String,
    /// 0 is manga, 1 is video and 2 is novels.
    pub item_type: u8,
    /// 0 is Dart and 1 is JavaScript.
    #[serde(default)]
    pub source_code_language: u8,
    pub icon_url: Option<String>,
    pub api_url: Option<String>,
    #[serde(default)]
    pub is_nsfw: bool,
    #[serde(default)]
    pub has_cloudflare: bool,
    #[serde(default)]
    pub is_full_data: bool,
    pub date_format: Option<String>,
    pub date_format_locale: Option<String>,
    pub additional_params: Option<String>,
    pub notes: Option<String>,
}

impl Offer {
    fn is_good(&self) -> bool {
        let filled = [&self.name, &self.version, &self.lang];
        self.id != 0
            && self.item_type <= 2
            && self.source_code_language <= 1
            && filled.iter().all(|text| !text.trim().is_empty())
            && web_link(&self.base_url).is_ok()
            && web_link(&self.source_code_url).is_ok()
    }

    /// The id of the phones, so that My List and history fit together.
    pub fn key(&self, repo: &str) -> String {
        let folder = Url::parse(repo).ok().and_then(|url| url.join(".").ok());
        let folder = folder.map_or_else(|| repo.to_owned(), String::from);
        let hash = digest::digest(&digest::SHA256, folder.as_bytes());
        let hash: String = hash
            .as_ref()
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect();
        format!(
            "mg:{hash}:{}:{}:{}",
            self.item_type, self.source_code_language, self.id
        )
    }

    pub fn kind(&self) -> MediaType {
        match self.item_type {
            0 => MediaType::Manga,
            1 => MediaType::Anime,
            _ => MediaType::Novel,
        }
    }

    fn is_javascript(&self) -> bool {
        self.source_code_language == 1
    }

    fn code_link(&self) -> Result<Url> {
        let url = web_link(&self.source_code_url)?;
        if !self.is_javascript() || !url.path().ends_with("/javascript/") {
            return Ok(url);
        }
        // Some repos only name the folder of all sources.
        let kind = ["manga", "anime", "novel"][usize::from(self.item_type)];
        let mut file = url.clone();
        file.set_path(&format!(
            "{}{kind}/src/{}/{}.js",
            url.path(),
            self.lang,
            self.name
        ));
        Ok(file)
    }

    /// What the source reads as `source`.
    fn about(&self) -> Value {
        json!({
            "id": self.id, "name": self.name, "baseUrl": self.base_url,
            "apiUrl": self.api_url, "lang": self.lang, "isFullData": self.is_full_data,
            "hasCloudflare": self.has_cloudflare, "dateFormat": self.date_format,
            "dateFormatLocale": self.date_format_locale,
            "additionalParams": self.additional_params, "notes": self.notes,
        })
    }
}

#[derive(Clone)]
enum Runner {
    Script(Script),
    Dart(Arc<DartSources>),
}

struct Running {
    runner: Runner,
    used: Instant,
}

pub struct Mangayomi {
    shelf: Shelf,
    http: Http,
    web: Arc<Web>,
    /// The program for sources in Dart.
    helper: PathBuf,
    lane: Arc<Lane>,
    passes: Arc<Passes>,
    dart: Mutex<Option<Arc<DartSources>>>,
    running: Mutex<HashMap<String, Running>>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Different sources of a repo can have the same number only by mistake. One
/// that is listed once for each language is shown once.
fn join_languages(offers: Vec<Offer>, repo: &str) -> Vec<Offer> {
    let mut found: Vec<(String, Offer)> = Vec::new();
    for offer in offers {
        let key = offer.key(repo);
        match found.iter_mut().find(|(other, _)| *other == key) {
            Some((_, old)) => {
                if old.lang != offer.lang {
                    old.lang = "all".into();
                }
            }
            None => found.push((key, offer)),
        }
    }
    found.into_iter().map(|(_, offer)| offer).collect()
}

impl Mangayomi {
    pub fn new(ground: &Ground, web: Arc<Web>) -> Self {
        Self {
            shelf: ground.shelf.clone(),
            http: ground.http.clone(),
            web,
            helper: ground.programs.dart(),
            lane: ground.lane.clone(),
            passes: ground.passes.clone(),
            dart: Mutex::default(),
            running: Mutex::default(),
        }
    }

    fn read_repo(&self, repo: &str) -> Result<Vec<Offer>> {
        let url = web_link(repo)?;
        let links: Vec<Url> = if url.path().ends_with(".json") {
            vec![url]
        } else {
            let folder = url.path().trim_end_matches('/').to_owned();
            INDEXES
                .iter()
                .map(|name| {
                    let mut url = url.clone();
                    url.set_path(&format!("{folder}/{name}"));
                    url
                })
                .collect()
        };
        let only = links.len() == 1;
        let (mut offers, mut found) = (Vec::new(), false);
        for link in links {
            let text = match self
                .http
                .get(link.as_str(), &[("Cache-Control", "no-cache")])
            {
                Err(http::Error::Status(404, _)) if !only => continue,
                text => text?,
            };
            let list: Value = serde_json::from_slice(&text).unwrap_or_default();
            let list = list
                .as_array()
                .ok_or_else(|| Error::Wrong("This link isn't a Mangayomi repo".into()))?;
            found = true;
            let good = list
                .iter()
                .filter_map(|offer| serde_json::from_value::<Offer>(offer.clone()).ok());
            offers.extend(good.filter(Offer::is_good));
        }
        if !found {
            return Err(Error::Wrong("This link isn't a Mangayomi repo".into()));
        }
        Ok(join_languages(offers, repo))
    }

    pub fn add_repo(&self, profile: &str, link: &str) -> Result<Vec<Offer>> {
        self.shelf.check_own(profile)?;
        let url = web_link(link)?;
        let offers = self.read_repo(url.as_str())?;
        self.shelf.put_repo(profile, KIND, url.as_str(), &offers)?;
        Ok(offers)
    }

    pub fn repos(&self, profile: &str) -> Result<Vec<Repo<Vec<Offer>>>> {
        self.shelf.repos(profile, KIND)
    }

    /// One that can't be reached keeps what it had.
    pub fn refresh_repo(&self, url: &str) -> Result<()> {
        self.shelf.refresh_repo(KIND, url, &self.read_repo(url)?)
    }

    pub fn remove_repo(&self, profile: &str, url: &str) -> Result<()> {
        self.shelf.remove_repo(profile, KIND, url)
    }

    /// The `id` of each is its key.
    pub fn installed(&self, profile: &str) -> Result<Vec<Installed<Offer>>> {
        self.shelf.sources(profile, KIND)
    }

    fn start(&self, key: &str, offer: &Offer, code: &str) -> Result<Runner> {
        let settings = self.settings(key);
        if offer.is_javascript() {
            let about = offer.about();
            let script = Script::start_mangayomi(key, &about, code, settings, self.web.clone())?;
            return Ok(Runner::Script(script));
        }
        let mut dart = lock(&self.dart);
        let helper = match dart.as_ref().filter(|helper| helper.is_running()) {
            Some(helper) => helper.clone(),
            None => {
                // The sources of the old one are gone with it.
                lock(&self.running)
                    .retain(|_, running| matches!(running.runner, Runner::Script(_)));
                let helper = Arc::new(DartSources::start(&self.helper, self.lane.port()?)?);
                helper.set_sessions(self.passes.headers())?;
                *dart = Some(helper.clone());
                helper
            }
        };
        helper.load(key, code, offer.about(), settings)?;
        Ok(Runner::Dart(helper))
    }

    /// Downloads it and tries whether it starts.
    fn fetch(&self, key: &str, offer: &Offer) -> Result<String> {
        let code = self.http.get(offer.code_link()?.as_str(), &[])?;
        let code = String::from_utf8(code)
            .ok()
            .filter(|code| !code.trim().is_empty() && code.len() <= MOST_CODE)
            .ok_or_else(|| Error::Wrong("The file of this source is empty or broken".into()))?;
        // The running one is replaced only after the new one is saved.
        let new = format!("{key}:new");
        if let Runner::Dart(helper) = self.start(&new, offer, &code)? {
            // The helper reads the code when it is used for the first time. This
            // asks no website.
            let tried = helper.call(&new, "getSourcePreferences", json!([]), WAIT);
            let _ = helper.unload(&new);
            match tried.map_err(Error::Engine) {
                Err(error) if !is_missing(&error) => return Err(error),
                _ => {}
            }
        }
        Ok(code)
    }

    pub fn install(&self, profile: &str, repo: &str, offer: &Offer) -> Result<()> {
        self.shelf.check_own(profile)?;
        let key = offer.key(repo);
        let code = self.fetch(&key, offer)?;
        self.shelf.write_code(KIND, repo, &key, &code)?;
        self.shelf.put_source(profile, KIND, repo, &key, offer)?;
        self.stop(&key);
        Ok(())
    }

    pub fn updates(&self, profile: &str) -> Result<Vec<(String, Offer)>> {
        let repos = self.repos(profile)?;
        let installed = self.installed(profile)?.into_iter();
        Ok(installed
            .filter_map(|source| {
                let repo = repos.iter().find(|repo| repo.url == source.repo)?;
                let mut offers = repo.data.iter();
                let offer = offers.find(|offer| offer.key(&repo.url) == source.id)?;
                is_newer(&offer.version, &source.data.version)
                    .then(|| (source.repo.clone(), offer.clone()))
            })
            .collect())
    }

    /// The old version stays when the new one can't be read or doesn't start.
    pub fn update(&self, repo: &str, offer: &Offer) -> Result<()> {
        let key = offer.key(repo);
        if self.shelf.source::<Offer>(KIND, repo, &key)?.is_none() {
            return Err(Error::NotInstalled);
        }
        let code = self.fetch(&key, offer)?;
        self.shelf.write_code(KIND, repo, &key, &code)?;
        self.shelf.update_source(KIND, repo, &key, offer)?;
        self.stop(&key);
        Ok(())
    }

    pub fn uninstall(&self, profile: &str, repo: &str, key: &str) -> Result<()> {
        self.shelf.remove_source(profile, KIND, repo, key)?;
        self.stop(key);
        Ok(())
    }

    pub fn set_on(&self, profile: &str, repo: &str, key: &str, on: bool) -> Result<()> {
        self.shelf.set_on(profile, KIND, repo, key, on)
    }

    /// The person passed a site's check. Sources in JavaScript ask by themselves.
    pub fn passes_changed(&self) -> Result<()> {
        let helper = lock(&self.dart)
            .clone()
            .filter(|helper| helper.is_running());
        if let Some(helper) = helper {
            helper.set_sessions(self.passes.headers())?;
        }
        Ok(())
    }

    /// After the proxy changed. The next one who asks starts the helper again.
    pub fn stop_helper(&self) {
        lock(&self.running).retain(|_, running| matches!(running.runner, Runner::Script(_)));
        lock(&self.dart).take();
    }

    fn stop(&self, key: &str) {
        let old = lock(&self.running).remove(key);
        if let Some(Runner::Dart(helper)) = old.map(|old| old.runner) {
            let _ = helper.unload(key);
        }
    }

    /// Call it now and then. The helper ends with its last source.
    pub fn stop_idle(&self) {
        let idle: Vec<String> = lock(&self.running)
            .iter()
            .filter(|(_, running)| running.used.elapsed() >= IDLE)
            .map(|(key, _)| key.clone())
            .collect();
        for key in idle {
            self.stop(&key);
        }
        let mut dart = lock(&self.dart);
        let used = lock(&self.running)
            .values()
            .any(|running| matches!(running.runner, Runner::Dart(_)));
        if !used {
            *dart = None;
        }
    }

    pub fn open(&self, repo: &str, key: &str) -> Result<Source> {
        let offer: Offer = self
            .shelf
            .source(KIND, repo, key)?
            .ok_or(Error::NotInstalled)?;
        let source = |runner: Runner| Source {
            runner,
            key: key.into(),
            offer: offer.clone(),
        };
        if let Some(running) = lock(&self.running).get_mut(key) {
            let alive = match &running.runner {
                Runner::Script(_) => true,
                Runner::Dart(helper) => helper.is_running(),
            };
            if alive {
                running.used = Instant::now();
                return Ok(source(running.runner.clone()));
            }
        }
        let code = self.shelf.read_code(KIND, repo, key)?;
        let runner = self.start(key, &offer, &code)?;
        let running = Running {
            runner: runner.clone(),
            used: Instant::now(),
        };
        lock(&self.running).insert(key.into(), running);
        Ok(source(runner))
    }

    /// What the person changed in the source's own settings.
    pub fn settings(&self, key: &str) -> Value {
        Settings::new(self.shelf.store())
            .get(&format!("source.settings.{key}"))
            .unwrap_or_else(|| json!({}))
    }

    /// The source starts again with them.
    pub fn save_settings(&self, key: &str, settings: &Value) -> Result<()> {
        Settings::new(self.shelf.store()).set(&format!("source.settings.{key}"), settings)?;
        self.stop(key);
        Ok(())
    }
}

/// A source that runs.
pub struct Source {
    runner: Runner,
    pub key: String,
    pub offer: Offer,
}

pub(crate) fn text(value: &Value) -> Option<String> {
    let text = value.as_str()?.trim();
    (!text.is_empty()).then(|| text.to_owned())
}

fn is_missing(error: &Error) -> bool {
    match error {
        Error::Script(scripts::Error::Missing) => true,
        Error::Engine(engines::Error::Failed { message, .. }) => {
            // Both are what the helper says about a function that isn't there.
            ["not implemented", "not found on instance"]
                .iter()
                .any(|words| message.contains(words))
        }
        _ => false,
    }
}

impl Source {
    fn call(&self, name: &str, arguments: Value) -> Result<Value> {
        match &self.runner {
            Runner::Script(script) => Ok(script.call(name, arguments, WAIT)?),
            Runner::Dart(helper) => Ok(helper.call(&self.key, name, arguments, WAIT)?),
        }
    }

    /// Links can leave out the website.
    fn absolute(&self, link: &Value) -> Option<String> {
        let link = text(link)?;
        if Url::parse(&link).is_ok() {
            return Some(link);
        }
        let base = Url::parse(&self.offer.base_url).ok()?;
        base.join(&link).ok().map(String::from)
    }

    fn item(&self, title: &Value) -> Option<MediaItem> {
        Some(MediaItem {
            cover: self.absolute(&title["imageUrl"]),
            genres: texts(&title["genre"]),
            status: status(&title["status"]),
            is_adult: self.offer.is_nsfw,
            ..MediaItem::new(
                &*self.key,
                self.offer.kind(),
                text(&title["link"])?,
                text(&title["name"]).unwrap_or_default(),
            )
        })
    }

    /// The titles, and whether there are more.
    fn titles(&self, name: &str, arguments: Value) -> Result<(Vec<MediaItem>, bool)> {
        let answer = self.call(name, arguments)?;
        let list = answer["list"].as_array().into_iter().flatten();
        let items = list.filter_map(|title| self.item(title)).collect();
        Ok((items, answer["hasNextPage"] == true))
    }

    pub fn popular(&self, page: u32) -> Result<(Vec<MediaItem>, bool)> {
        self.titles("getPopular", json!([page]))
    }

    pub fn latest(&self, page: u32) -> Result<(Vec<MediaItem>, bool)> {
        self.titles("getLatestUpdates", json!([page]))
    }

    /// `filters` is the list of [`Self::filters`], with what the person chose.
    pub fn search(&self, text: &str, page: u32, filters: &Value) -> Result<(Vec<MediaItem>, bool)> {
        let filters = if filters.is_array() {
            filters.clone()
        } else {
            json!([])
        };
        self.titles("search", json!([text, page, filters]))
    }

    pub fn home(&self) -> Result<Vec<Row>> {
        let (popular, latest) = std::thread::scope(|scope| {
            let latest = scope.spawn(|| self.latest(1));
            (self.popular(1), latest.join())
        });
        let latest = latest.ok().and_then(Result::ok).unwrap_or_default();
        let popular = match popular {
            Err(error) if latest.0.is_empty() => return Err(error),
            popular => popular.unwrap_or_default(),
        };
        let row = |title: &str, more: &str, (items, has_more): (Vec<MediaItem>, bool)| Row {
            title: title.into(),
            items,
            more: has_more.then(|| more.into()),
        };
        let mut rows = vec![
            row("Popular", "popular", popular),
            row("Latest", "latest", latest),
        ];
        rows.retain(|row| !row.items.is_empty());
        Ok(rows)
    }

    pub fn detail(&self, url: &str) -> Result<MediaDetail> {
        let answer = self.call("getDetail", json!([url]))?;
        let link = text(&answer["link"]).unwrap_or_else(|| url.into());
        let mut makers = vec![text(&answer["author"]), text(&answer["artist"])];
        makers.dedup();
        let mut detail: MediaDetail = serde_json::from_value(json!({
            "id": link, "url": link, "sourceId": self.key, "type": self.offer.kind(),
            "title": text(&answer["name"]).unwrap_or_default(),
        }))
        .map_err(|error| Error::Wrong(error.to_string()))?;
        detail.cover = self.absolute(&answer["imageUrl"]);
        detail.description = text(&answer["description"]);
        detail.status = status(&answer["status"]).unwrap_or_default();
        detail.genres = texts(&answer["genre"]);
        detail.studios = makers.into_iter().flatten().collect();
        detail.is_adult = self.offer.is_nsfw;
        let chapters = [&answer["chapters"], &answer["episodes"]];
        let chapters = chapters.into_iter().find_map(Value::as_array);
        detail.episodes = self.episodes(chapters.map_or(&[], Vec::as_slice));
        Ok(detail)
    }

    fn episodes(&self, chapters: &[Value]) -> Vec<Episode> {
        let mut episodes: Vec<Episode> = (1..)
            .zip(chapters)
            .filter_map(|(place, chapter)| {
                let url = text(&chapter["url"])?;
                let name = text(&chapter["name"]);
                let mut episode: Episode = serde_json::from_value(json!({
                    "id": url, "url": url,
                    "title": name.clone().unwrap_or_else(|| format!("Chapter {place}")),
                }))
                .ok()?;
                episode.number = name.as_deref().and_then(first_number);
                episode.date = date(&chapter["dateUpload"]);
                episode.thumbnail = self.absolute(&chapter["thumbnailUrl"]);
                episode.filler = chapter["isFiller"] == true;
                episode.scanlator = text(&chapter["scanlator"]);
                episode.description = text(&chapter["description"]);
                Some(episode)
            })
            .collect();
        // Most sources begin with the newest.
        if episodes.iter().all(|episode| episode.number.is_some()) {
            episodes.sort_by(|left, right| {
                left.number
                    .partial_cmp(&right.number)
                    .unwrap_or(std::cmp::Ordering::Equal)
            });
        }
        episodes
    }

    pub fn videos(&self, url: &str) -> Result<Vec<VideoSource>> {
        let answer = self.call("getVideoList", json!([url]))?;
        let videos = answer.as_array().into_iter().flatten();
        Ok(videos
            .filter_map(|video| {
                let url = text(&video["url"])?;
                let path = Url::parse(&url).map_or(url.clone(), |url| url.path().to_owned());
                let path = path.to_lowercase();
                let container = if url.starts_with("magnet:") || path.ends_with(".torrent") {
                    Container::Torrent
                } else if path.ends_with(".m3u8") {
                    Container::Hls
                } else if path.ends_with(".mp4") {
                    Container::Mp4
                } else {
                    Container::Unknown
                };
                let subtitles = video["subtitles"].as_array().into_iter().flatten();
                Some(VideoSource {
                    quality: text(&video["quality"]),
                    label: text(&video["quality"]),
                    container,
                    headers: headers(&video["headers"]),
                    subtitles: subtitles
                        .filter_map(|track| {
                            let url = self.absolute(&track["file"])?;
                            let path = Url::parse(&url).ok()?.path().to_lowercase();
                            let label = text(&track["label"]);
                            Some(Subtitle {
                                lang: label.clone().unwrap_or_default(),
                                label,
                                format: path.rsplit_once('.').map(|(_, end)| end.into()),
                                url,
                                ..Default::default()
                            })
                        })
                        .collect(),
                    url,
                    ..Default::default()
                })
            })
            .collect())
    }

    pub fn pages(&self, chapter: &str) -> Result<Vec<Page>> {
        let answer = self.call("getPageList", json!([chapter]))?;
        let pages = answer.as_array().into_iter().flatten();
        Ok(pages
            .filter_map(|page| {
                let url = if page.is_object() { &page["url"] } else { page };
                Some(Page {
                    url: self.absolute(url)?,
                    headers: headers(&page["headers"]),
                })
            })
            .collect())
    }

    /// The HTML of a novel's chapter.
    pub fn text(&self, name: &str, chapter: &str) -> Result<String> {
        let html = self.call("getHtmlContent", json!([name, chapter]))?;
        let html = html.as_str().map(str::to_owned);
        html.ok_or_else(|| Error::Wrong("The source gave no text".into()))
    }

    /// The source's own filters, as it describes them. Empty when it has none.
    pub fn filters(&self) -> Result<Vec<Value>> {
        self.list_or_nothing("getFilterList")
    }

    /// The fields of the source's own settings.
    pub fn settings_fields(&self) -> Result<Vec<Value>> {
        self.list_or_nothing("getSourcePreferences")
    }

    fn list_or_nothing(&self, name: &str) -> Result<Vec<Value>> {
        match self.call(name, json!([])) {
            Ok(Value::Array(mut list)) => {
                list.retain(Value::is_object);
                Ok(list)
            }
            Err(error) if !is_missing(&error) => Err(error),
            _ => Ok(Vec::new()),
        }
    }
}

pub(crate) fn texts(list: &Value) -> Vec<String> {
    list.as_array()
        .into_iter()
        .flatten()
        .filter_map(text)
        .collect()
}

pub(crate) fn headers(value: &Value) -> Option<Headers> {
    let headers: Headers = value
        .as_object()?
        .iter()
        .filter_map(|(name, value)| Some((name.clone(), text(value)?)))
        .collect();
    (!headers.is_empty()).then_some(headers)
}

/// JavaScript sources give a number, and the helper a name.
fn status(value: &Value) -> Option<MediaStatus> {
    match (value.as_i64(), value.as_str()) {
        (Some(0), _) | (_, Some("ongoing")) => Some(MediaStatus::Ongoing),
        (Some(1 | 4), _) | (_, Some("completed" | "publishingFinished")) => {
            Some(MediaStatus::Completed)
        }
        (Some(2), _) | (_, Some("onHiatus")) => Some(MediaStatus::Hiatus),
        (Some(3), _) | (_, Some("canceled")) => Some(MediaStatus::Cancelled),
        _ => None,
    }
}

fn first_number(name: &str) -> Option<f64> {
    let start = name.find(|letter: char| letter.is_ascii_digit())?;
    let rest = &name[start..];
    let end = rest
        .find(|letter: char| !letter.is_ascii_digit() && letter != '.')
        .unwrap_or(rest.len());
    let mut parts = rest[..end].split('.');
    let whole = parts.next()?;
    match parts.next().filter(|part| !part.is_empty()) {
        Some(part) => format!("{whole}.{part}").parse().ok(),
        None => whole.parse().ok(),
    }
}

/// Sources give seconds or milliseconds since 1970, or a text to show.
pub(crate) fn date(value: &Value) -> Option<String> {
    let text = match value {
        Value::Number(number) => number.to_string(),
        value => text(value)?,
    };
    let Some(time) = text.parse::<i64>().ok().filter(|time| *time >= 100_000_000) else {
        return Some(text);
    };
    let time = if time < 100_000_000_000 {
        time * 1000
    } else {
        time
    };
    match jiff::Timestamp::from_millisecond(time) {
        Ok(time) => Some(time.to_string()),
        Err(_) => Some(text),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        fake::website,
        shelf::{MAIN, test_shelf},
    };

    const CODE: &str = r#"
class DefaultExtension extends MProvider {
  async getPopular(page) { return { hasNextPage: true, list: [
    { name: "A" + page, link: "/a", imageUrl: "c.jpg", status: 1, genre: ["G"] }, { name: "no link" }] }; }
  async search(text, page, filters) { return { list: [{ name: text + filters.length, link: "/s" }] }; }
  async getDetail(url) { return { name: "A", author: "X", artist: "X", status: 2, episodes: [
    { name: "Ep 2.5", url: "/2", dateUpload: "1700000000000" }, { name: "Ep 1", url: "/1", dateUpload: "1700000000" }, { name: "x" }] }; }
  async getVideoList(url) { return [{ url: "https://v/a.m3u8", originalUrl: "o", quality: "720p",
    headers: { Referer: "r" }, subtitles: [{ file: "/s.vtt", label: "English" }] }, { quality: "no url" }]; }
  async getPageList() { return ["/p1.jpg", { url: "https://p/2", headers: { a: "b" } }]; }
  async getHtmlContent(name, url) { return name + url; }
  getSourcePreferences() { return [{ key: "k", editTextPreference: { value: new SharedPreferences().get("k", "none") } }]; }
}"#;

    fn offer(name: &str, id: i64, version: &str, site: &str) -> Value {
        json!({ "name": name, "id": id, "version": version, "lang": "en", "itemType": 1,
            "sourceCodeLanguage": 1, "baseUrl": format!("{site}/web/"),
            "sourceCodeUrl": format!("{site}/{name}.js"), "iconUrl": "", "isNsfw": true })
    }

    #[test]
    fn javascript_sources_install_run_and_update() {
        let (site, pages) = website();
        let (shelf, _folder) = test_shelf();
        let mangayomi = Mangayomi::new(&crate::ground(shelf), Arc::default());
        let repo = format!("{site}/repo");
        assert!(mangayomi.add_repo(MAIN, &repo).is_err());
        let twice = {
            let mut twin = offer("a", 1, "0.1", &site);
            twin["lang"] = "de".into();
            twin
        };
        let list = json!([offer("a", 1, "0.1", &site), twice, offer("zero", 0, "1", &site), { "name": "x" }]);
        pages.set("/repo/anime_index.json", list.to_string());
        let offers = mangayomi.add_repo(MAIN, &repo).unwrap();
        assert_eq!((offers.len(), offers[0].lang.as_str()), (1, "all"));
        pages.set("/a.js", "class Nothing {}");
        assert!(mangayomi.install(MAIN, &repo, &offers[0]).is_err());
        pages.set("/a.js", CODE);
        mangayomi.install(MAIN, &repo, &offers[0]).unwrap();
        let key = mangayomi.installed(MAIN).unwrap().remove(0).id;
        assert!(key.starts_with("mg:") && key.ends_with(":1:1:1"));

        let source = mangayomi.open(&repo, &key).unwrap();
        let (items, more) = source.popular(2).unwrap();
        assert!(more && items.len() == 1);
        assert_eq!(
            (items[0].title.as_str(), items[0].source_id.as_str()),
            ("A2", key.as_str())
        );
        assert_eq!(items[0].cover, Some(format!("{site}/web/c.jpg")));
        assert_eq!(items[0].status, Some(MediaStatus::Completed));
        let home = source.home().unwrap();
        assert_eq!((home.len(), home[0].more.as_deref()), (1, Some("popular")));
        assert_eq!(
            source.search("Q", 1, &json!([1, 2])).unwrap().0[0].title,
            "Q2"
        );
        let detail = source.detail("/a").unwrap();
        assert_eq!(
            (detail.studios, detail.status),
            (vec!["X".into()], MediaStatus::Hiatus)
        );
        let episodes: Vec<_> = detail
            .episodes
            .iter()
            .map(|one| (one.number, one.date.clone()))
            .collect();
        let day = Some("2023-11-14T22:13:20Z".to_owned());
        assert_eq!(episodes, [(Some(1.0), day.clone()), (Some(2.5), day)]);
        let videos = source.videos("/1").unwrap();
        assert_eq!((videos.len(), videos[0].container), (1, Container::Hls));
        assert_eq!(videos[0].subtitles[0].url, format!("{site}/s.vtt"));
        assert_eq!(source.pages("/c").unwrap()[0].url, format!("{site}/p1.jpg"));
        assert_eq!(source.text("N", "/c").unwrap(), "N/c");
        assert!(source.filters().unwrap().is_empty());
        mangayomi
            .save_settings(&key, &json!({ "k": "mine" }))
            .unwrap();
        let fields = mangayomi
            .open(&repo, &key)
            .unwrap()
            .settings_fields()
            .unwrap();
        assert_eq!(fields[0]["editTextPreference"]["value"], "mine");

        pages.set(
            "/repo/anime_index.json",
            json!([offer("a", 1, "0.2", &site)]).to_string(),
        );
        mangayomi.refresh_repo(&repo).unwrap();
        let (_, new) = mangayomi.updates(MAIN).unwrap().remove(0);
        pages.set("/a.js", "broken(");
        assert!(mangayomi.update(&repo, &new).is_err());
        assert_eq!(
            mangayomi
                .open(&repo, &key)
                .unwrap()
                .popular(1)
                .unwrap()
                .0
                .len(),
            1
        );
        pages.set("/a.js", CODE);
        mangayomi.update(&repo, &new).unwrap();
        assert!(mangayomi.updates(MAIN).unwrap().is_empty());
        mangayomi.uninstall(MAIN, &repo, &key).unwrap();
        assert!(mangayomi.open(&repo, &key).is_err());
    }

    /// Hashed with the mobile app's rule: the folder of the repo's link.
    #[test]
    fn keys_are_the_same_as_on_the_phones() {
        let offer: Offer = serde_json::from_value(offer("a", 7, "1", "https://x.y")).unwrap();
        let sha = "mg:";
        for (repo, folder) in [
            ("https://a.b/r/index.json", "https://a.b/r/"),
            ("https://a.b/r", "https://a.b/"),
        ] {
            let hash = digest::digest(&digest::SHA256, folder.as_bytes());
            let hash: String = hash
                .as_ref()
                .iter()
                .map(|byte| format!("{byte:02x}"))
                .collect();
            assert_eq!(offer.key(repo), format!("{sha}{hash}:1:1:7"));
        }
    }

    /// Needs `ENGINES`, a folder with the Dart helper.
    #[test]
    #[ignore = "needs the engine files"]
    fn dart_sources_install_run_and_update() {
        const CODE: &str = include_str!("../../engines/tests/source.dart");
        let (site, pages) = website();
        let (shelf, _folder) = test_shelf();
        let mangayomi = Mangayomi::new(&crate::ground(shelf), Arc::default());
        let list = |version: &str| {
            let mut offer = offer("d", 9, version, &site);
            offer["sourceCodeLanguage"] = 0.into();
            offer["sourceCodeUrl"] = format!("{site}/d.dart").into();
            offer["baseUrl"] = site.clone().into();
            json!([offer]).to_string()
        };
        pages.set("/index.json", list("1"));
        pages.set("/d.dart", CODE);
        pages.set("/search?q=", r#"<a class="show" href="/show/1">Show</a>"#);
        pages.set("/show/1", r#"{"name": "Show", "episode": "/watch/1"}"#);
        pages.set("/protected", "Latest");
        let repo = format!("{site}/index.json");
        let first = mangayomi.add_repo(MAIN, &repo).unwrap().remove(0);
        mangayomi.install(MAIN, &repo, &first).unwrap();
        let key = first.key(&repo);
        let home = || {
            let source = mangayomi.open(&repo, &key).unwrap();
            let rows = source.home().unwrap();
            let titles = rows.into_iter().flat_map(|row| row.items);
            titles.map(|item| item.title).collect::<Vec<_>>()
        };
        assert_eq!(home(), ["Show", "Latest"]);
        let source = mangayomi.open(&repo, &key).unwrap();
        let detail = source.detail("/show/1").unwrap();
        let videos = source.videos(&detail.episodes[0].url).unwrap();
        assert_eq!(videos[0].url, format!("{site}/watch/1.mp4"));
        assert_eq!(videos[0].container, Container::Mp4);

        // A broken update changes nothing, and a stopped helper comes back.
        pages.set("/index.json", list("2"));
        pages.set("/d.dart", "class {");
        mangayomi.refresh_repo(&repo).unwrap();
        let (repo, next) = mangayomi.updates(MAIN).unwrap().remove(0);
        assert!(mangayomi.update(&repo, &next).is_err());
        mangayomi.stop_helper();
        assert_eq!(home(), ["Show", "Latest"]);
        pages.set(
            "/d.dart",
            CODE.replace("show.name = item.text", "show.name = \"New\""),
        );
        mangayomi.update(&repo, &next).unwrap();
        assert_eq!(home(), ["New", "Latest"]);
        assert!(mangayomi.updates(MAIN).unwrap().is_empty());
    }

    #[test]
    fn numbers_come_from_names() {
        for (name, number) in [
            ("Chapter 12.5 - x", Some(12.5)),
            ("Ep. 3.", Some(3.0)),
            ("S2 E4", Some(2.0)),
            ("Special", None),
        ] {
            assert_eq!(first_number(name), number, "{name}");
        }
    }
}
