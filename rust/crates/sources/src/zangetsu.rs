//! Zangetsu's own sources: repos, installing, and asking them.

use std::{
    collections::HashMap,
    sync::{Arc, Mutex, PoisonError},
    time::{Duration, Instant},
};

use base::{
    http::Http,
    models::{Episode, MediaDetail, MediaItem, MediaType, VideoSource},
};
use scripts::{web::Web, zangetsu::Script};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Value, json};

use crate::{
    Error, Page, Result, Row, is_newer,
    shelf::{Installed, Kind, Repo, Shelf},
    web_link,
};

const KIND: Kind = Kind::Zangetsu;
/// A source that nobody asks for this long gives its memory back.
const IDLE: Duration = Duration::from_secs(5 * 60);

/// The file behind a repo's link.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Manifest {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub description: String,
    pub sources: Vec<Offer>,
}

/// A source that a repo offers.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Offer {
    pub id: String,
    pub name: String,
    #[serde(default = "first_version")]
    pub version: String,
    #[serde(rename = "type", default = "anime")]
    pub kind: String,
    #[serde(default = "english")]
    pub lang: String,
    pub file: String,
    pub logo: Option<String>,
    /// For adults.
    #[serde(default)]
    pub nsfw: bool,
}

fn first_version() -> String {
    "1.0.0".into()
}

fn anime() -> String {
    "anime".into()
}

fn english() -> String {
    "en".into()
}

fn read_manifest(text: &[u8]) -> Result<Manifest> {
    let wrong = || Error::Wrong("This link isn't a repo of sources".into());
    let value: Value = serde_json::from_slice(text).map_err(|_| wrong())?;
    let offers = value["sources"].as_array().ok_or_else(wrong)?;
    let text = |name: &str| value[name].as_str().unwrap_or_default().trim().to_owned();
    Ok(Manifest {
        name: text("name"),
        description: text("description"),
        // One broken entry doesn't take the others along.
        sources: offers
            .iter()
            .filter_map(|offer| serde_json::from_value::<Offer>(offer.clone()).ok())
            .map(|mut offer| {
                offer.id = offer.id.trim().into();
                offer
            })
            .filter(|offer| !offer.id.is_empty() && !offer.file.trim().is_empty())
            .collect(),
    })
}

struct Running {
    script: Script,
    used: Instant,
}

pub struct Sources {
    shelf: Shelf,
    http: Http,
    web: Arc<Web>,
    running: Mutex<HashMap<(String, String), Running>>,
}

/// One that failed, with the reason to show.
pub type Failed = (String, Error);

impl Sources {
    pub fn new(shelf: Shelf, http: Http, web: Arc<Web>) -> Self {
        Self {
            shelf,
            http,
            web,
            running: Mutex::default(),
        }
    }

    fn download(&self, url: &str) -> Result<Vec<u8>> {
        // Some hosts give an old copy otherwise.
        Ok(self.http.get(url, &[("Cache-Control", "no-cache")])?)
    }

    pub fn add_repo(&self, profile: &str, link: &str) -> Result<Manifest> {
        self.shelf.check_own(profile)?;
        let url = web_link(link)?;
        let manifest = read_manifest(&self.download(url.as_str())?)?;
        self.shelf
            .put_repo(profile, KIND, url.as_str(), &manifest)?;
        Ok(manifest)
    }

    pub fn repos(&self, profile: &str) -> Result<Vec<Repo<Manifest>>> {
        self.shelf.repos(profile, KIND)
    }

    /// Reads all repos again. One that can't be reached keeps what it had.
    pub fn refresh_repos(&self, profile: &str) -> Result<Vec<Failed>> {
        let mut failed = Vec::new();
        for repo in self.repos(profile)? {
            let new = self
                .download(&repo.url)
                .and_then(|text| read_manifest(&text))
                .and_then(|manifest| self.shelf.refresh_repo(KIND, &repo.url, &manifest));
            if let Err(error) = new {
                failed.push((repo.data.name, error));
            }
        }
        Ok(failed)
    }

    pub fn remove_repo(&self, profile: &str, url: &str) -> Result<()> {
        self.shelf.remove_repo(profile, KIND, url)
    }

    pub fn installed(&self, profile: &str) -> Result<Vec<Installed<Offer>>> {
        self.shelf.sources(profile, KIND)
    }

    /// Downloads it and tries whether it starts, before anything is replaced.
    fn fetch(&self, repo: &str, offer: &Offer) -> Result<String> {
        let file = web_link(repo)?
            .join(offer.file.trim())
            .map_err(|_| Error::Wrong("The repo has a broken link for this source".into()))?;
        let code = self.download(web_link(file.as_str())?.as_str())?;
        let code = String::from_utf8(code)
            .ok()
            .filter(|code| !code.trim().is_empty())
            .ok_or_else(|| Error::Wrong("The file of this source is empty or broken".into()))?;
        Script::start(&offer.id, &code, json!({}), self.web.clone())?;
        Ok(code)
    }

    pub fn install(&self, profile: &str, repo: &str, offer: &Offer) -> Result<()> {
        self.shelf.check_own(profile)?;
        let code = self.fetch(repo, offer)?;
        self.shelf.write_code(KIND, repo, &offer.id, &code)?;
        self.shelf
            .put_source(profile, KIND, repo, &offer.id, offer)?;
        self.stop(repo, &offer.id);
        Ok(())
    }

    /// The sources that have a later version in their repo.
    pub fn updates(&self, profile: &str) -> Result<Vec<(String, Offer)>> {
        let repos = self.repos(profile)?;
        let installed = self.installed(profile)?.into_iter();
        Ok(installed
            .filter_map(|source| {
                let repo = repos.iter().find(|repo| repo.url == source.repo)?;
                let mut offers = repo.data.sources.iter();
                let offer = offers.find(|offer| offer.id == source.id)?;
                is_newer(&offer.version, &source.data.version)
                    .then(|| (source.repo.clone(), offer.clone()))
            })
            .collect())
    }

    /// The old version stays when the new one can't be read or doesn't start.
    /// One that is switched off stays off.
    pub fn update(&self, repo: &str, offer: &Offer) -> Result<()> {
        if self.shelf.source::<Offer>(KIND, repo, &offer.id)?.is_none() {
            return Err(Error::NotInstalled);
        }
        let code = self.fetch(repo, offer)?;
        self.shelf.write_code(KIND, repo, &offer.id, &code)?;
        self.shelf.update_source(KIND, repo, &offer.id, offer)?;
        self.stop(repo, &offer.id);
        Ok(())
    }

    pub fn uninstall(&self, profile: &str, repo: &str, id: &str) -> Result<()> {
        self.shelf.remove_source(profile, KIND, repo, id)?;
        self.stop(repo, id);
        Ok(())
    }

    pub fn set_on(&self, profile: &str, repo: &str, id: &str, on: bool) -> Result<()> {
        self.shelf.set_on(profile, KIND, repo, id, on)?;
        if !on {
            self.stop(repo, id);
        }
        Ok(())
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<(String, String), Running>> {
        self.running.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn stop(&self, repo: &str, id: &str) {
        self.lock().remove(&(repo.into(), id.into()));
    }

    /// Call it now and then.
    pub fn stop_idle(&self) {
        self.lock()
            .retain(|_, running| running.used.elapsed() < IDLE);
    }

    pub fn running(&self) -> usize {
        self.lock().len()
    }

    /// Starts the source if it doesn't run yet.
    pub fn open(&self, repo: &str, id: &str) -> Result<Source> {
        let offer: Offer = self
            .shelf
            .source(KIND, repo, id)?
            .ok_or(Error::NotInstalled)?;
        let key = (repo.to_owned(), id.to_owned());
        if let Some(running) = self.lock().get_mut(&key) {
            running.used = Instant::now();
            return Ok(Source::new(running.script.clone(), offer));
        }
        let code = self.shelf.read_code(KIND, repo, id)?;
        let settings = self.settings(id);
        let script = Script::start(id, &code, settings, self.web.clone())?;
        // Another thread may have started it too. The later one is used.
        let running = Running {
            script: script.clone(),
            used: Instant::now(),
        };
        self.lock().insert(key, running);
        Ok(Source::new(script, offer))
    }

    /// What the person chose in the source's own settings.
    pub fn settings(&self, id: &str) -> Value {
        base::settings::Settings::new(self.shelf.store())
            .get(&format!("source.settings.{id}"))
            .unwrap_or_else(|| json!({}))
    }

    pub fn save_settings(&self, repo: &str, id: &str, settings: &Value) -> Result<()> {
        base::settings::Settings::new(self.shelf.store())
            .set(&format!("source.settings.{id}"), settings)?;
        if let Some(running) = self.lock().get(&(repo.to_owned(), id.to_owned())) {
            running.script.set_settings(settings.clone());
        }
        Ok(())
    }
}

/// A source that runs. The id of its titles is the one of the mobile app, so
/// that My List and history fit together.
pub struct Source {
    script: Script,
    pub offer: Offer,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Audio {
    #[default]
    Sub,
    Dub,
}

impl Audio {
    fn name(self) -> &'static str {
        match self {
            Self::Sub => "sub",
            Self::Dub => "dub",
        }
    }
}

/// Some sources give a year or a name as a number.
fn write_numbers(value: &mut Value) {
    for name in ["title", "year", "description", "url", "date", "imdbId"] {
        if let Some(Value::Number(number)) = value.get(name) {
            value[name] = number.to_string().into();
        }
    }
    for list in ["episodes", "genres", "studios", "cast"] {
        let list = value.get_mut(list).and_then(Value::as_array_mut);
        for one in list.into_iter().flatten() {
            if one.is_object() {
                write_numbers(one);
            } else if one.is_number() {
                *one = one.to_string().into();
            }
        }
    }
}

impl Source {
    fn new(script: Script, offer: Offer) -> Self {
        Self { script, offer }
    }

    fn call(&self, name: &str, arguments: Value, seconds: u64) -> Result<Value> {
        Ok(self
            .script
            .call(name, arguments, Duration::from_secs(seconds))?)
    }

    fn kind(&self) -> MediaType {
        serde_json::from_value(self.offer.kind.clone().into()).unwrap_or(MediaType::Anime)
    }

    /// Fills in what sources leave out.
    fn complete(&self, mut value: Value) -> Value {
        if value.is_object() {
            value["sourceId"] = self.offer.id.as_str().into();
            if serde_json::from_value::<MediaType>(value["type"].clone()).is_err() {
                value["type"] = json!(self.kind());
            }
            if !value["id"].is_string() {
                let id = match &value["id"] {
                    Value::Number(number) => number.to_string().into(),
                    _ => value["url"].clone(),
                };
                value["id"] = id;
            }
            write_numbers(&mut value);
        }
        value
    }

    /// One broken title doesn't take the others along.
    fn items(&self, list: &Value) -> Vec<MediaItem> {
        each(list, |item| self.complete(item))
    }

    /// The rows of the source's own page. `None` when it has none.
    pub fn home(&self, audio: Audio) -> Result<Option<Vec<Row>>> {
        let arguments = json!([{ "category": audio.name() }]);
        let rows = match self.call("getHome", arguments, 30) {
            Err(Error::Script(scripts::Error::Missing)) => return Ok(None),
            rows => rows?,
        };
        let rows = rows.as_array().into_iter().flatten().filter_map(|row| {
            let text = |name: &str| match &row[name] {
                Value::String(text) => text.trim().to_owned(),
                Value::Number(number) => number.to_string(),
                _ => String::new(),
            };
            let (title, more) = (text("title"), text("id"));
            (!title.is_empty()).then(|| Row {
                title,
                items: self.items(&row["items"]),
                more: (!more.is_empty()).then_some(more),
            })
        });
        Ok(Some(rows.collect()))
    }

    /// More of a row that gave its `more`.
    pub fn home_page(&self, row: &str, page: u32, audio: Audio) -> Result<Vec<MediaItem>> {
        let arguments = json!([row, page, { "category": audio.name() }]);
        let answer = self.call("getHomePage", arguments, 20)?;
        let list = if answer.is_object() {
            &answer["items"]
        } else {
            &answer
        };
        Ok(self.items(list))
    }

    pub fn popular(&self, page: u32, audio: Audio) -> Result<Vec<MediaItem>> {
        let arguments = json!([{ "category": audio.name(), "dateRange": 7, "page": page }]);
        Ok(self.items(&self.call("popular", arguments, 15)?))
    }

    pub fn search(&self, text: &str, page: u32) -> Result<Vec<MediaItem>> {
        let arguments = json!([text, page, { "category": "" }]);
        Ok(self.items(&self.call("search", arguments, 15)?))
    }

    pub fn detail(&self, url: &str, audio: Audio) -> Result<MediaDetail> {
        let arguments = json!([url, { "category": audio.name() }]);
        let mut detail = self.complete(self.call("getDetail", arguments, 30)?);
        if detail["episodes"].is_null() {
            detail["episodes"] = detail["chapters"].take();
        }
        detail["episodes"] = json!(each::<Episode>(&detail["episodes"], episode));
        if detail["url"].is_null() {
            detail["url"] = url.into();
        }
        read(detail)
    }

    pub fn episodes(&self, url: &str, audio: Audio) -> Result<Vec<Episode>> {
        let arguments = json!([url, { "category": audio.name() }]);
        let list = match self.call("getEpisodes", arguments.clone(), 15) {
            Err(Error::Script(scripts::Error::Missing)) => {
                self.call("getChapters", arguments, 15)?
            }
            list => list?,
        };
        Ok(each(&list, episode))
    }

    /// `fast` gives the first link that works, instead of all.
    pub fn videos(&self, episode: &str, fast: bool) -> Result<Vec<VideoSource>> {
        let list = self.call("getVideoSources", json!([episode, fast]), 60)?;
        Ok(each(&list, |video| video))
    }

    pub fn pages(&self, chapter: &str) -> Result<Vec<Page>> {
        let list = self.call("getPages", json!([chapter]), 15)?;
        Ok(each(&list, |page| match page {
            Value::String(url) => json!({ "url": url }),
            page => page,
        }))
    }

    /// The HTML of a novel's chapter.
    pub fn text(&self, chapter: &str) -> Result<String> {
        let text = match self.call("getText", json!([chapter]), 15) {
            Err(Error::Script(scripts::Error::Missing)) => {
                self.call("getChapterContent", json!([chapter]), 15)?
            }
            text => text?,
        };
        let html = if text.is_object() {
            let names = ["html", "content", "text"].iter();
            names.map(|name| &text[*name]).find(|text| text.is_string())
        } else {
            Some(&text)
        };
        html.and_then(Value::as_str)
            .map(str::to_owned)
            .ok_or_else(|| Error::Wrong("The source gave no text".into()))
    }

    /// The fields of the source's own settings. Empty when it has none.
    pub fn settings_fields(&self) -> Result<Vec<Value>> {
        match self.call("getSettings", json!([]), 15) {
            Ok(Value::Array(fields)) => Ok(fields),
            Ok(_) | Err(Error::Script(scripts::Error::Missing)) => Ok(Vec::new()),
            Err(error) => Err(error),
        }
    }
}

fn read<T: DeserializeOwned>(value: Value) -> Result<T> {
    serde_json::from_value(value)
        .map_err(|error| Error::Wrong(format!("The source gave a wrong answer: {error}")))
}

/// Everything in a list that can be read.
fn each<T: DeserializeOwned>(list: &Value, complete: impl Fn(Value) -> Value) -> Vec<T> {
    list.as_array()
        .into_iter()
        .flatten()
        .filter_map(|value| serde_json::from_value(complete(value.clone())).ok())
        .collect()
}

fn episode(mut value: Value) -> Value {
    write_numbers(&mut value);
    if value["id"].is_null() {
        value["id"] = value["url"].clone();
    }
    if let Value::Number(number) = &value["id"] {
        value["id"] = number.to_string().into();
    }
    if let Some(number) = value["number"].as_str() {
        value["number"] = json!(number.trim().parse::<f64>().ok());
    }
    if value["title"].is_null() {
        value["title"] = value["name"].as_str().unwrap_or_default().into();
    }
    value
}

#[cfg(test)]
mod tests;
