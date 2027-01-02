//! Stremio addons: small web services that give catalogues, details, links and
//! subtitles. An addon is only a link, and that link often holds a key of the
//! person, so it is kept encrypted and never shown in an error or the log.

use std::{
    collections::HashMap,
    sync::{Arc, Mutex, PoisonError},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use account::secrets::{Secrets, Vault};
use base::{http::Http, settings::Settings};
use ring::digest;
use serde_json::{Value, json};
use url::Url;

use crate::{
    Error, Result,
    shelf::{Kind, MAIN, Shelf},
    web_link,
};

pub mod addon;
mod config;
mod titles;

pub use addon::{Addon, Catalog, Stream, Target};
pub use titles::{Links, Ref, SOURCE, Shown};

const KIND: Kind = Kind::Stremio;
pub const WAIT: Duration = Duration::from_secs(12);
const MOST_BYTES: usize = 5 << 20;
/// How long an answer is used again.
const PAGE_LASTS: Duration = Duration::from_secs(300);
const LINKS_LAST: Duration = Duration::from_secs(30);
const MOST_KEPT: usize = 200;
/// Stremio's own information about movies and series. It gives no links.
pub const INFO: &str = "stremio_cinemeta";
const INFO_URL: &str = "https://v3-cinemeta.strem.io";

pub struct Stremio {
    shelf: Shelf,
    http: Http,
    secrets: Arc<dyn Secrets>,
    answers: Mutex<HashMap<String, (Instant, Arc<Value>)>>,
    changing: Mutex<()>,
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |time| time.as_millis() as i64)
}

/// Any text as one part of an address, as JavaScript's `encodeURIComponent`.
fn encode(text: &str) -> String {
    text.bytes()
        .map(|byte| match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' => char::from(byte).to_string(),
            b'-' | b'_' | b'.' | b'!' | b'~' | b'*' | b'\'' | b'(' | b')' => {
                char::from(byte).to_string()
            }
            byte => format!("%{byte:02X}"),
        })
        .collect()
}

/// The folder of an addon, from any of the links that people copy.
///
/// The mobile app names an addon by a hash of this text, and refuses all addons
/// of an account when one hash is wrong. So it is written exactly as Dart's
/// `Uri` does it.
fn normalize(link: &str) -> Result<String> {
    let link = link.trim();
    let link = match link.strip_prefix("stremio://") {
        Some(rest) => format!("https://{rest}"),
        None => link.to_owned(),
    };
    let link = link.split('#').next().unwrap_or_default();
    let url = web_link(link)?;
    let (place, query) = match link.split_once('?') {
        Some((place, query)) => (place, Some(query)),
        None => (link, None),
    };
    let after_host = place.split_once("://").map_or("", |(_, rest)| rest);
    let path = after_host.split_once('/').map_or("", |(_, path)| path);
    let mut parts: Vec<Vec<u8>> = Vec::new();
    for part in path.split(['/', '\\']) {
        match part {
            "" | "." => {}
            ".." => drop(parts.pop()),
            part => parts.push(decode(part)),
        }
    }
    if parts.last().is_some_and(|last| last == b"manifest.json") {
        parts.pop();
    }
    let path: Vec<String> = parts.iter().map(|part| encode_as(part, b"")).collect();
    let mut text = url.origin().ascii_serialization();
    if !path.is_empty() {
        text += &format!("/{}", path.join("/"));
    }
    if let Some(query) = query {
        text += &format!("?{}", tidy_query(query));
    }
    web_link(&text)?;
    Ok(text)
}

fn hex(pair: Option<&[u8]>) -> Option<u8> {
    u8::from_str_radix(std::str::from_utf8(pair?).ok()?, 16).ok()
}

fn decode(text: &str) -> Vec<u8> {
    let (bytes, mut out, mut at) = (text.as_bytes(), Vec::new(), 0);
    while at < bytes.len() {
        match (bytes[at], hex(bytes.get(at + 1..at + 3))) {
            (b'%', Some(byte)) => {
                out.push(byte);
                at += 3;
            }
            (byte, _) => {
                out.push(byte);
                at += 1;
            }
        }
    }
    out
}

/// Keeps what a part of a path may hold, and the bytes in `more`.
fn encode_as(bytes: &[u8], more: &[u8]) -> String {
    bytes
        .iter()
        .map(|byte| {
            let kept = byte.is_ascii_alphanumeric()
                || b"-._~!$&'()*+,;=:@".contains(byte)
                || more.contains(byte);
            if kept {
                char::from(*byte).to_string()
            } else {
                format!("%{byte:02X}")
            }
        })
        .collect()
}

/// Encoded letters and digits become plain, and everything else stays encoded.
fn tidy_query(query: &str) -> String {
    let (bytes, mut out, mut at) = (query.as_bytes(), String::new(), 0);
    while at < bytes.len() {
        match (bytes[at], hex(bytes.get(at + 1..at + 3))) {
            (b'%', Some(byte)) => {
                if byte.is_ascii_alphanumeric() || b"-._~".contains(&byte) {
                    out.push(char::from(byte));
                } else {
                    out += &format!("%{byte:02X}");
                }
                at += 3;
            }
            (byte, _) => {
                out += &encode_as(&[byte], b"/?");
                at += 1;
            }
        }
    }
    out
}

fn digest_of(link: &str) -> String {
    let hash = digest::digest(&digest::SHA256, link.as_bytes());
    hash.as_ref()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

impl Stremio {
    /// Give `http` a shorter limit: one slow addon must not hold up the page.
    pub fn new(shelf: Shelf, http: Http, secrets: Arc<dyn Secrets>) -> Self {
        Self {
            shelf,
            http,
            secrets,
            answers: Mutex::default(),
            changing: Mutex::new(()),
        }
    }

    fn vault(&self) -> Vault<'_> {
        Vault::new(&*self.secrets, "addons")
    }

    fn link_key(id: &str) -> String {
        format!("stremio.link.{id}")
    }

    fn save_link(&self, id: &str, link: &str) -> Result<()> {
        let locked = self.vault().lock(link)?;
        Ok(Settings::new(self.shelf.store()).set(&Self::link_key(id), &locked)?)
    }

    /// The addon's link, for its setup page. Never log or show it.
    pub fn link(&self, id: &str) -> Result<String> {
        let saved: Option<String> = Settings::new(self.shelf.store()).get(&Self::link_key(id));
        let link = match saved {
            Some(saved) => self.vault().unlock(&saved)?,
            None if id == INFO => Some(INFO_URL.into()),
            None => None,
        };
        link.ok_or_else(|| {
            Error::Wrong("The link of this addon is gone. Please install it again.".into())
        })
    }

    fn lock_changes(&self) -> std::sync::MutexGuard<'_, ()> {
        self.changing.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn forget_answers(&self) {
        self.answers
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clear();
    }

    /// Asks an addon. The same question is answered from memory for a while.
    fn ask(&self, base: &str, parts: &[String], lasts: Duration) -> Result<Arc<Value>> {
        let mut url = web_link(base)?;
        let folder = url.path().trim_end_matches('/').to_owned();
        // The parts are encoded already, and `set_path` leaves that alone.
        url.set_path(&format!("{folder}/{}", parts.join("/")));
        let key = url.to_string();
        let answers = || self.answers.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some((when, answer)) = answers().get(&key)
            && when.elapsed() < lasts
        {
            return Ok(answer.clone());
        }
        let bytes = self.http.get(&key, &[]).map_err(hide_link)?;
        let wrong = || Error::Wrong("The addon gave an answer that makes no sense".into());
        if bytes.len() > MOST_BYTES {
            return Err(wrong());
        }
        let answer: Value = serde_json::from_slice(&bytes).map_err(|_| wrong())?;
        let answer = Arc::new(answer);
        let mut answers = answers();
        if answers.len() >= MOST_KEPT {
            answers.retain(|_, (when, _)| when.elapsed() < LINKS_LAST);
            if answers.len() >= MOST_KEPT {
                answers.clear();
            }
        }
        answers.insert(key, (Instant::now(), answer.clone()));
        Ok(answer)
    }

    fn read_manifest(&self, base: &str) -> Result<Addon> {
        let manifest = self.ask(base, &["manifest.json".into()], Duration::ZERO)?;
        Addon::from_manifest(&manifest, &web_link(base)?)
            .ok_or_else(|| Error::Wrong("This link isn't a Stremio addon".into()))
    }

    /// In the person's order.
    pub fn addons(&self, profile: &str) -> Result<Vec<Addon>> {
        let installed = self.shelf.sources::<Addon>(profile, KIND)?;
        let mut addons: Vec<Addon> = installed
            .into_iter()
            .map(|installed| Addon {
                enabled: installed.on,
                ..installed.data
            })
            .collect();
        addons.sort_by(|left, right| {
            let place = |addon: &Addon| addon.position.unwrap_or(addon.created_at);
            (place(left), &left.id).cmp(&(place(right), &right.id))
        });
        Ok(addons)
    }

    fn known(&self, digest: &str) -> Result<Option<Addon>> {
        let all = self.shelf.all_sources::<Addon>(KIND)?;
        let mut all = all.into_iter().map(|installed| installed.data);
        Ok(all.find(|addon| addon.url_digest == digest))
    }

    pub fn install(&self, profile: &str, link: &str) -> Result<Addon> {
        self.shelf.check_own(profile)?;
        let base = normalize(link)?;
        let digest = digest_of(&base);
        if let Some(addon) = self.known(&digest)? {
            // On the PC for another profile.
            if self.addons(profile)?.iter().any(|mine| mine.id == addon.id) {
                return Err(Error::Known);
            }
            self.shelf
                .put_source(profile, KIND, "", &addon.id, &addon)?;
            return Ok(addon);
        }
        let mut addon = self.read_manifest(&base)?;
        let _one_at_a_time = self.lock_changes();
        addon.created_at = now_ms();
        addon.id = format!("stremio_{}_{}", addon.created_at, &digest[..8]);
        addon.url_digest = digest;
        self.save_link(&addon.id, &base)?;
        self.shelf
            .put_source(profile, KIND, "", &addon.id, &addon)?;
        Ok(addon)
    }

    /// Reads the addon's description again, or gives it another link after the
    /// person changed its setup. Place, rows and on/off stay.
    pub fn update(&self, id: &str, link: Option<&str>) -> Result<Addon> {
        let base = match link {
            Some(link) => normalize(link)?,
            None => self.link(id)?,
        };
        let digest = digest_of(&base);
        if self.known(&digest)?.is_some_and(|other| other.id != id) {
            return Err(Error::Known);
        }
        let new = self.read_manifest(&base)?;
        let _one_at_a_time = self.lock_changes();
        let old = self.addon(id)?;
        let addon = Addon {
            id: old.id,
            created_at: old.created_at,
            position: old.position,
            hidden_catalogs: old.hidden_catalogs,
            enabled: old.enabled,
            other: old.other,
            revision: old.revision + 1,
            url_digest: digest,
            ..new
        };
        self.save_link(id, &base)?;
        self.shelf.update_source(KIND, "", id, &addon)?;
        self.forget_answers();
        Ok(addon)
    }

    fn addon(&self, id: &str) -> Result<Addon> {
        let id = self.real_id(id);
        self.shelf.source(KIND, "", &id)?.ok_or(Error::NotInstalled)
    }

    /// Another device may have installed the same addon under another id.
    fn real_id(&self, id: &str) -> String {
        let aliases: Value = Settings::new(self.shelf.store())
            .get(config::ALIASES)
            .unwrap_or_default();
        aliases[id].as_str().unwrap_or(id).to_owned()
    }

    pub fn remove(&self, profile: &str, id: &str) -> Result<()> {
        let _one_at_a_time = self.lock_changes();
        self.shelf.remove_source(profile, KIND, "", id)?;
        if id == INFO && profile == MAIN {
            Settings::new(self.shelf.store()).set(config::INFO_REMOVED, &true)?;
        }
        self.drop_unused_links()
    }

    fn drop_unused_links(&self) -> Result<()> {
        let settings = Settings::new(self.shelf.store());
        let all = self.shelf.all_sources::<Value>(KIND)?;
        let start = Self::link_key("");
        for (key, _) in settings.all(&start)? {
            if !all.iter().any(|addon| addon.id == key[start.len()..]) {
                settings.remove(&key)?;
            }
        }
        self.forget_answers();
        Ok(())
    }

    pub fn set_on(&self, profile: &str, id: &str, on: bool) -> Result<()> {
        let _one_at_a_time = self.lock_changes();
        self.shelf.set_on(profile, KIND, "", id, on)?;
        if profile == MAIN {
            // The account knows the main profile's list.
            let addon = Addon {
                enabled: on,
                ..self.addon(id)?
            };
            self.shelf.update_source(KIND, "", id, &addon)?;
        }
        Ok(())
    }

    /// Those that aren't in `ids` come after them.
    pub fn sort(&self, profile: &str, ids: &[&str]) -> Result<()> {
        self.shelf.check_own(profile)?;
        let _one_at_a_time = self.lock_changes();
        let mut addons = self.addons(profile)?;
        addons.sort_by_key(|addon| {
            let place = ids.iter().position(|id| *id == addon.id);
            place.unwrap_or(ids.len())
        });
        for (place, addon) in (0..).zip(addons) {
            let mut saved = self.addon(&addon.id)?;
            saved.position = Some(place);
            self.shelf.update_source(KIND, "", &addon.id, &saved)?;
        }
        Ok(())
    }

    /// Shows or hides a row of the addon on Home.
    pub fn show_catalog(&self, id: &str, catalog: &Catalog, show: bool) -> Result<()> {
        let _one_at_a_time = self.lock_changes();
        let mut addon = self.addon(id)?;
        let key = Addon::catalog_key(&catalog.kind, &catalog.id);
        addon.hidden_catalogs.retain(|hidden| *hidden != key);
        if !show {
            addon.hidden_catalogs.push(key);
        }
        addon.hidden_catalogs.sort();
        self.shelf.update_source(KIND, "", &addon.id, &addon)
    }

    /// Stremio's own information comes with the app, as in Stremio, until the
    /// person removes it.
    pub fn add_info(&self) -> Result<()> {
        let _one_at_a_time = self.lock_changes();
        let settings = Settings::new(self.shelf.store());
        let removed = settings.get(config::INFO_REMOVED).unwrap_or(false);
        let all = self.shelf.all_sources::<Addon>(KIND)?;
        if removed
            || all
                .iter()
                .any(|addon| addon.data.manifest_id == INFO_MANIFEST)
        {
            return Ok(());
        }
        let base = Url::parse(INFO_URL).map_err(|error| Error::Wrong(error.to_string()))?;
        let Some(mut addon) = Addon::from_manifest(&info_manifest(), &base) else {
            return Ok(());
        };
        addon.id = INFO.into();
        addon.url_digest = digest_of(INFO_URL);
        self.shelf.put_source(MAIN, KIND, "", INFO, &addon)
    }
}

const INFO_MANIFEST: &str = "com.linvo.cinemeta";

/// Written down here, so that the first start needs no internet for it.
fn info_manifest() -> Value {
    let year = 1970 + now_ms() / 31_556_952_000;
    let catalogs: Vec<Value> = [
        ("top", "Popular", json!([{ "name": "search" }, { "name": "skip" }])),
        (
            "year",
            "New",
            json!([{ "name": "genre", "isRequired": true, "options": [year.to_string()] }, { "name": "skip" }]),
        ),
        ("imdbRating", "Featured", json!([{ "name": "skip" }])),
    ]
    .iter()
    .flat_map(|(id, name, extra)| {
        ["movie", "series"]
            .map(|kind| json!({ "type": kind, "id": id, "name": name, "extra": extra }))
    })
    .collect();
    json!({
        "id": INFO_MANIFEST, "name": "Cinemeta", "version": "3.0.0",
        "description": "Movie and series catalogues and metadata",
        "types": ["movie", "series"], "idPrefixes": ["tt"],
        "resources": ["catalog", "meta"], "catalogs": catalogs,
    })
}

/// An error can name the address, and that holds the person's key.
fn hide_link(error: base::http::Error) -> Error {
    use base::http::Error as Web;
    Error::Web(match error {
        Web::Offline(_) => Web::Offline("the addon can't be reached".into()),
        Web::Timeout => Web::Timeout,
        Web::Status(code, _) => Web::Status(code, String::new()),
        Web::Answer(_) => Web::Answer("the addon's answer is broken".into()),
    })
}

#[cfg(test)]
mod tests;
