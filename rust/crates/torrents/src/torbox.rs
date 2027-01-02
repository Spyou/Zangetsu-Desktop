//! TorBox: a paid service that downloads torrents for the person and gives a
//! normal link. What others asked for before is ready at once.

use std::{
    collections::HashMap,
    sync::{
        Arc, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

use account::secrets::Secrets;
use base::{
    http::{self, Http},
    settings::Settings,
    store::Store,
};
use serde_json::{Value, json};

use crate::{
    Error, Result, Wanted,
    choose::{File, choose},
    hash,
};

const SITE: &str = "https://api.torbox.app/v1/api";
/// Where the person types the code.
pub const CODE_PAGE: &str = "https://torbox.app/oauth/device";
const KEY: &str = "torbox-api-key";
const KNOWN_FOR: Duration = Duration::from_secs(5 * 60);
const LINK_FOR: Duration = Duration::from_secs(15 * 60);
/// This many hashes in one question.
const AT_ONCE: usize = 80;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Account {
    pub email: Option<String>,
    pub plan: Option<i64>,
}

/// Signing in without typing a key: the person types `code` on `page`.
#[derive(Clone, PartialEq, Eq)]
pub struct SignIn {
    pub code: String,
    pub page: String,
    /// Ask this often, and for this long.
    pub every: Duration,
    pub lasts: Duration,
    device: String,
}

pub struct TorBox {
    http: Http,
    site: String,
    store: Arc<Store>,
    secrets: Arc<dyn Secrets>,
    memory: Mutex<Memory>,
    /// One link is asked for once, also when it is prepared and clicked.
    asking: Mutex<HashMap<Wanted, Arc<Mutex<()>>>>,
}

#[derive(Default)]
struct Memory {
    /// Grows when the person signs in or out.
    version: u64,
    ready: HashMap<String, (Instant, bool)>,
    links: HashMap<Wanted, (Instant, String)>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn filled(value: &Value) -> Option<String> {
    let text = value.as_str()?;
    (!text.is_empty()).then(|| text.to_owned())
}

fn number(value: &Value) -> Option<i64> {
    value
        .as_i64()
        .or_else(|| value.as_str()?.trim().parse().ok())
}

fn wrong() -> Error {
    Error::Other("TorBox gave an answer that makes no sense".into())
}

/// Takes the answer out of its envelope. TorBox also explains errors in one.
fn open(answer: http::Result<Vec<u8>>) -> Result<Value> {
    let (status, text) = match answer {
        Ok(bytes) => (200, bytes),
        Err(http::Error::Status(status, text)) => (status, text.into_bytes()),
        Err(error) => return Err(error.into()),
    };
    let mut envelope: Value = serde_json::from_slice(&text).unwrap_or_default();
    let error = filled(&envelope["error"]).unwrap_or_default();
    if error.to_uppercase().contains("NOT_CACHED") {
        return Err(Error::NotReady);
    }
    if matches!(status, 401 | 403) {
        return Err(Error::Key);
    }
    if status != 200 || envelope["success"] == false || !envelope.is_object() {
        let detail = filled(&envelope["detail"]).unwrap_or(error);
        return Err(if detail.is_empty() {
            Error::Web(http::Error::Status(status, String::new()))
        } else {
            Error::Other(format!("TorBox: {detail}"))
        });
    }
    Ok(envelope["data"].take())
}

impl TorBox {
    /// `http` shouldn't wait longer than about 12 seconds.
    pub fn new(http: Http, store: Arc<Store>, secrets: Arc<dyn Secrets>) -> Self {
        Self {
            http,
            site: SITE.into(),
            store,
            secrets,
            memory: Mutex::default(),
            asking: Mutex::default(),
        }
    }

    fn setting(&self, name: &str) -> bool {
        let settings = Settings::new(&self.store);
        settings
            .get(&format!("torbox_prefs.{name}"))
            .unwrap_or(false)
    }

    fn set(&self, name: &str, value: bool) -> Result<()> {
        let settings = Settings::new(&self.store);
        Ok(settings.set(&format!("torbox_prefs.{name}"), &value)?)
    }

    fn key(&self) -> Result<String> {
        self.secrets.get(KEY)?.ok_or(Error::Key)
    }

    pub fn is_signed_in(&self) -> bool {
        self.key().is_ok()
    }

    /// Signed in and switched on.
    pub fn is_on(&self) -> bool {
        self.setting("enabled") && self.is_signed_in()
    }

    pub fn set_on(&self, on: bool) -> Result<()> {
        self.set("enabled", on)
    }

    /// Whether torrents that TorBox doesn't have ready stay hidden.
    pub fn hides_others(&self) -> bool {
        self.setting("enabled") && self.setting("excludeUncachedP2p")
    }

    pub fn set_hides_others(&self, hide: bool) -> Result<()> {
        self.set("excludeUncachedP2p", hide)
    }

    /// How many links get prepared before the person clicks: 0 to 3.
    pub fn prepares(&self) -> usize {
        let settings = Settings::new(&self.store);
        let saved = settings.get("torbox_prefs.prepareLinksLimit");
        saved.unwrap_or(1).min(3)
    }

    pub fn set_prepares(&self, count: usize) -> Result<()> {
        let settings = Settings::new(&self.store);
        Ok(settings.set("torbox_prefs.prepareLinksLimit", &count.min(3))?)
    }

    /// Whether a torrent may play at all. `others` is the person's choice to
    /// play torrents straight from other people.
    pub fn allows(&self, wanted: &Wanted, others: bool) -> bool {
        let is_ready = wanted.hash().and_then(|hash| self.is_ready(hash));
        (self.is_on() && is_ready == Some(true)) || (others && !self.hides_others())
    }

    fn get(&self, key: &str, path: &str) -> Result<Value> {
        let login = format!("Bearer {key}");
        let answer = self.http.get(
            &format!("{}/{path}", self.site),
            &[("Authorization", &login)],
        );
        open(answer)
    }

    fn account(&self, key: &str) -> Result<Account> {
        let account = self.get(key, "user/me")?;
        Ok(Account {
            email: filled(&account["email"]),
            plan: number(&account["plan"]),
        })
    }

    /// With a key from the person. It is only saved when it works.
    pub fn sign_in(&self, key: &str) -> Result<Account> {
        let key = key.trim();
        if key.is_empty() {
            return Err(Error::Key);
        }
        let account = self.account(key)?;
        self.secrets.set(KEY, key)?;
        self.set_on(true)?;
        self.forget();
        Ok(account)
    }

    /// Whether the saved key still works.
    pub fn check(&self) -> Result<Account> {
        self.account(&self.key()?)
    }

    pub fn sign_out(&self) -> Result<()> {
        self.secrets.delete(KEY)?;
        self.set_on(false)?;
        self.forget();
        Ok(())
    }

    fn forget(&self) {
        let mut memory = lock(&self.memory);
        *memory = Memory {
            version: memory.version + 1,
            ..Memory::default()
        };
    }

    pub fn start_sign_in(&self) -> Result<SignIn> {
        let url = format!("{}/user/auth/device/start?app=Zangetsu", self.site);
        let about = open(self.http.get(&url, &[]))?;
        let code = filled(&about["code"]).or_else(|| filled(&about["user_code"]));
        // Only their own page: the person types a code there.
        let page = filled(&about["verification_url"])
            .filter(|page| page.starts_with("https://torbox.app/"));
        let seconds = |name: &str, usual: u64| {
            let seconds = number(&about[name]).and_then(|time| u64::try_from(time).ok());
            seconds.unwrap_or(usual)
        };
        Ok(SignIn {
            code: code.ok_or_else(wrong)?,
            page: page.unwrap_or_else(|| CODE_PAGE.into()),
            every: Duration::from_secs(seconds("interval", 5).clamp(2, 60)),
            lasts: Duration::from_secs(seconds("expires_in", 600).clamp(60, 3600)),
            device: filled(&about["device_code"]).ok_or_else(wrong)?,
        })
    }

    /// `None` as long as the person hasn't typed the code yet.
    pub fn finish_sign_in(&self, sign_in: &SignIn) -> Result<Option<Account>> {
        let url = format!("{}/user/auth/device/token", self.site);
        let ask = json!({ "device_code": sign_in.device });
        let text = match self.http.send("POST", &url, &[], &ask) {
            Ok(text) => text,
            Err(http::Error::Status(status, text)) if status < 500 => {
                let text_low = text.to_lowercase();
                if status == 410 || text_low.contains("expired") {
                    return Err(Error::Key);
                }
                return Ok(None);
            }
            Err(error) => return Err(error.into()),
        };
        let answer: Value = serde_json::from_slice(&text).unwrap_or_default();
        let data = &answer["data"];
        let key = filled(&data["access_token"]).or_else(|| filled(&data["api_key"]));
        match key {
            Some(key) if answer["success"] != false => self.sign_in(&key).map(Some),
            _ => Ok(None),
        }
    }

    /// What is known about a torrent. `None` when it wasn't asked lately.
    pub fn is_ready(&self, torrent: &str) -> Option<bool> {
        let memory = lock(&self.memory);
        let (at, ready) = memory.ready.get(&hash(torrent)?)?;
        (at.elapsed() < KNOWN_FOR).then_some(*ready)
    }

    /// Asks which of these torrents are ready. [`Self::is_ready`] knows them
    /// afterwards.
    pub fn look_up<'a>(&self, torrents: impl IntoIterator<Item = &'a str>) -> Result<()> {
        if !self.is_on() {
            return Ok(());
        }
        let key = self.key()?;
        let version = lock(&self.memory).version;
        let mut unknown: Vec<String> = torrents.into_iter().filter_map(hash).collect();
        unknown.sort();
        unknown.dedup();
        unknown.retain(|hash| self.is_ready(hash).is_none());
        for part in unknown.chunks(AT_ONCE) {
            let login = format!("Bearer {key}");
            let answer = self.http.send(
                "POST",
                &format!("{}/torrents/checkcached?format=object", self.site),
                &[("Authorization", &login)],
                &json!({ "hashes": part }),
            );
            let mut ready = Vec::new();
            match open(answer)? {
                Value::Object(found) => {
                    for (name, about) in found {
                        if about.is_object() || about == true {
                            ready.extend(hash(&name));
                            hashes_in(&about, &mut ready);
                        }
                    }
                }
                Value::Array(found) => found.iter().for_each(|about| hashes_in(about, &mut ready)),
                // Nothing of it is ready.
                Value::Null => {}
                _ => return Err(wrong()),
            }
            let mut memory = lock(&self.memory);
            if memory.version != version {
                return Ok(());
            }
            let now = Instant::now();
            for hash in part {
                let is_ready = ready.contains(hash);
                memory.ready.insert(hash.clone(), (now, is_ready));
            }
        }
        Ok(())
    }

    /// A normal link for the player. `again` asks for a new one, when the old
    /// one stopped working.
    pub fn link(&self, wanted: &Wanted, again: bool) -> Result<String> {
        self.find_link(wanted, again, None)
    }

    fn find_link(&self, wanted: &Wanted, again: bool, stop: Option<&AtomicBool>) -> Result<String> {
        if !self.is_on() {
            return Err(Error::Key);
        }
        let hash = wanted.hash().ok_or(Error::NotReady)?;
        let turn = lock(&self.asking)
            .entry(wanted.clone())
            .or_default()
            .clone();
        let _turn = lock(&turn);
        // A click that waited for the preparation finds the link here.
        if !again {
            let memory = lock(&self.memory);
            let held = memory.links.get(wanted);
            if let Some((_, link)) = held.filter(|(at, _)| at.elapsed() < LINK_FOR) {
                return Ok(link.clone());
            }
        }
        let version = lock(&self.memory).version;
        let found = self.ask_for_link(&self.key()?, hash, wanted, stop);
        lock(&self.asking).remove(wanted);
        let mut memory = lock(&self.memory);
        if memory.version != version {
            return Err(Error::Key);
        }
        match &found {
            Ok(link) => {
                memory.links.retain(|_, (at, _)| at.elapsed() < LINK_FOR);
                let held = (Instant::now(), link.clone());
                memory.links.insert(wanted.clone(), held);
            }
            Err(Error::NotReady) => {
                memory.ready.insert(hash.into(), (Instant::now(), false));
            }
            Err(_) => {}
        }
        found
    }

    fn ask_for_link(
        &self,
        key: &str,
        hash: &str,
        wanted: &Wanted,
        stop: Option<&AtomicBool>,
    ) -> Result<String> {
        let go_on = || match stop {
            Some(stop) if stop.load(Ordering::Relaxed) => Err(Error::Stopped),
            _ => Ok(()),
        };
        go_on()?;
        let id = self.add(key, hash)?;
        go_on()?;
        let mut files = self.files(key, id)?;
        if files.is_empty() {
            // A new one needs a moment to show its files.
            std::thread::sleep(Duration::from_millis(350));
            files = self.files(key, id)?;
        }
        go_on()?;
        let plain: Vec<File> = files.iter().map(|(_, file)| file.clone()).collect();
        let place = choose(&plain, wanted).ok_or(Error::NoVideo)?;
        let file = files[place].0;
        let link = self.get(
            key,
            &format!(
                "torrents/requestdl?token={}&torrent_id={id}&file_id={file}\
                 &zip_link=false&redirect=false&append_name=false",
                url::form_urlencoded::byte_serialize(key.as_bytes()).collect::<String>()
            ),
        )?;
        let link = filled(&link).ok_or_else(wrong)?;
        let url = url::Url::parse(&link).map_err(|_| wrong())?;
        if !matches!(url.scheme(), "http" | "https") {
            return Err(wrong());
        }
        Ok(link)
    }

    /// Only one that is ready, so that it never fills the person's account.
    fn add(&self, key: &str, hash: &str) -> Result<i64> {
        const EDGE: &str = "----zangetsu-form";
        let mut form = String::new();
        for (name, value) in [
            ("magnet", format!("magnet:?xt=urn:btih:{hash}")),
            ("add_only_if_cached", "true".into()),
            ("allow_zip", "false".into()),
        ] {
            form += &format!(
                "--{EDGE}\r\nContent-Disposition: form-data; name=\"{name}\"\r\n\r\n{value}\r\n"
            );
        }
        form += &format!("--{EDGE}--\r\n");
        let login = format!("Bearer {key}");
        let about = open(self.http.send_bytes(
            "POST",
            &format!("{}/torrents/createtorrent", self.site),
            &[("Authorization", &login)],
            &format!("multipart/form-data; boundary={EDGE}"),
            form.into_bytes(),
        ))?;
        let ids = ["torrent_id", "queued_id", "id"];
        let id = ids.iter().find_map(|name| number(&about[*name]));
        id.ok_or_else(wrong)
    }

    fn files(&self, key: &str, id: i64) -> Result<Vec<(i64, File)>> {
        let found = self.get(key, &format!("torrents/mylist?id={id}&bypass_cache=true"))?;
        let torrent = match &found {
            Value::Array(all) => {
                let this = all.iter().find(|one| number(&one["id"]) == Some(id));
                this.or(all.first()).unwrap_or(&Value::Null)
            }
            one => one,
        };
        let files = torrent["files"].as_array().into_iter().flatten();
        // Every one keeps its place: links name files by it.
        Ok(files
            .map(|file| {
                let size = number(&file["size"]).and_then(|size| u64::try_from(size).ok());
                let about = File {
                    name: filled(&file["name"])
                        .or_else(|| filled(&file["short_name"]))
                        .unwrap_or_default(),
                    size: size.unwrap_or(0),
                };
                (number(&file["id"]).unwrap_or(-1), about)
            })
            .collect())
    }

    /// Gets the first links before the person clicks. Call it with the links in
    /// the order on the screen, and set `stop` when the person leaves.
    pub fn prepare(&self, links: &[Wanted], stop: &AtomicBool) {
        if !self.is_on() {
            return;
        }
        let ready = links.iter().filter(|wanted| {
            let hash = wanted.hash().unwrap_or_default();
            self.is_ready(hash) == Some(true)
        });
        std::thread::scope(|scope| {
            for wanted in ready.take(self.prepares()) {
                // The click says what went wrong, if it still does then.
                scope.spawn(|| drop(self.find_link(wanted, false, Some(stop))));
            }
        });
    }
}

/// The names TorBox uses for a hash and for others of the same files.
fn hashes_in(about: &Value, found: &mut Vec<String>) {
    for (name, value) in about.as_object().into_iter().flatten() {
        let name = name.replace(['_', '-'], "").to_lowercase();
        let names = [
            "hash",
            "alternativehash",
            "alternativehashes",
            "althash",
            "althashes",
        ];
        if !names.contains(&&*name) {
            continue;
        }
        let all = value.as_array().into_iter().flatten();
        let all = all.chain([value]).filter_map(Value::as_str);
        found.extend(all.filter_map(hash));
    }
}

#[cfg(test)]
mod tests;
