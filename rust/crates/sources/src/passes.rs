//! What the person got for passing a site's check in the browser window. It
//! goes with later requests to that site, until the site wants a new check.

use std::sync::{Arc, Mutex, PoisonError};

use account::secrets::{Secrets, Vault};
use base::{settings::Settings, store::Store};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use url::Url;

const SAVED: &str = "source.passes";
const KEY: &str = "source-passes-key";
/// Sites give at most this long, so older ones are of no use.
const LONGEST: i64 = 30 * 24 * 60 * 60 * 1000;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Cookie {
    pub name: String,
    pub value: String,
    #[serde(default)]
    pub domain: String,
    #[serde(default)]
    pub path: String,
    #[serde(default)]
    pub secure: bool,
    #[serde(default)]
    pub http_only: bool,
    /// Milliseconds since 1970.
    pub expires: Option<i64>,
}

/// What the browser window had once the person was through.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct Session {
    pub url: String,
    /// A site only takes its cookies back from the same browser.
    pub agent: String,
    pub cookies: Vec<Cookie>,
}

#[derive(Clone, Serialize, Deserialize)]
struct Pass {
    /// Also for everything below it, such as `www.`.
    site: String,
    session: Session,
    earned: i64,
}

impl Pass {
    fn cookies(&self) -> impl Iterator<Item = &Cookie> {
        let now = now();
        self.session
            .cookies
            .iter()
            .filter(move |cookie| cookie.expires.is_none_or(|end| end > now))
    }

    fn header(&self) -> String {
        let cookies: Vec<_> = self
            .cookies()
            .map(|cookie| format!("{}={}", cookie.name, cookie.value))
            .collect();
        cookies.join("; ")
    }
}

pub struct Passes {
    store: Arc<Store>,
    secrets: Arc<dyn Secrets>,
    held: Mutex<Vec<Pass>>,
}

fn now() -> i64 {
    jiff::Timestamp::now().as_millisecond()
}

fn host(url: &str) -> Option<String> {
    Url::parse(url).ok()?.host_str().map(str::to_lowercase)
}

fn is_on_site(host: &str, site: &str) -> bool {
    host.strip_suffix(site)
        .is_some_and(|before| before.is_empty() || before.ends_with('.'))
}

impl Passes {
    pub fn new(store: Arc<Store>, secrets: Arc<dyn Secrets>) -> Self {
        let saved: Option<String> = Settings::new(&store).get(SAVED);
        let saved = saved.and_then(|text| Vault::new(&*secrets, KEY).unlock(&text).ok()?);
        let mut held: Vec<Pass> = saved
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default();
        held.retain(|pass| now() - pass.earned < LONGEST);
        Self {
            store,
            secrets,
            held: Mutex::new(held),
        }
    }

    fn change(&self, change: impl FnOnce(&mut Vec<Pass>)) -> crate::Result<()> {
        let mut held = self.held.lock().unwrap_or_else(PoisonError::into_inner);
        change(&mut held);
        let text = serde_json::to_string(&*held)
            .map_err(|error| crate::Error::Wrong(error.to_string()))?;
        let text = Vault::new(&*self.secrets, KEY).lock(&text)?;
        Ok(Settings::new(&self.store).set(SAVED, &text)?)
    }

    fn all(&self) -> Vec<Pass> {
        self.held
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    pub fn keep(&self, session: Session) -> crate::Result<()> {
        let Some(host) = host(&session.url) else {
            return Ok(());
        };
        // The check's own cookie says which part of the site it is for.
        let site = session
            .cookies
            .iter()
            .find(|cookie| cookie.name == "cf_clearance")
            .map(|cookie| cookie.domain.trim_start_matches('.').to_lowercase())
            .filter(|site| is_on_site(&host, site) && !site.is_empty())
            .unwrap_or(host);
        self.change(|held| {
            held.retain(|pass| pass.site != site);
            held.push(Pass {
                site,
                session,
                earned: now(),
            });
        })
    }

    /// The site didn't take it any more.
    pub fn forget(&self, url: &str) -> crate::Result<()> {
        let Some(host) = host(url) else {
            return Ok(());
        };
        self.change(|held| held.retain(|pass| !is_on_site(&host, &pass.site)))
    }

    /// Cookies and the browser's name, for a request to this address.
    pub fn for_url(&self, url: &str) -> Option<(String, String)> {
        let pass = self.pass(url)?;
        Some((pass.header(), pass.session.agent))
    }

    fn pass(&self, url: &str) -> Option<Pass> {
        let host = host(url)?;
        let mut held = self.all();
        held.retain(|pass| is_on_site(&host, &pass.site));
        // The one that is meant most exactly.
        held.into_iter().max_by_key(|pass| pass.site.len())
    }

    /// For the CloudStream engine: an answer to one check.
    pub(crate) fn for_cloudstream(&self, url: &str) -> Option<Value> {
        let pass = self.pass(url)?;
        Some(json!({ "cookies": names(&pass), "userAgent": pass.session.agent }))
    }

    /// For the CloudStream engine: all of them.
    pub(crate) fn clearances(&self) -> Value {
        let sites: Vec<_> = self
            .all()
            .iter()
            .map(|pass| {
                json!({
                    "site": pass.site, "cookies": names(pass),
                    "userAgent": pass.session.agent,
                })
            })
            .collect();
        json!({ "sites": sites })
    }

    /// For the extension engine: one `importCookies` each.
    pub(crate) fn imports(&self) -> Vec<Value> {
        self.all()
            .iter()
            .map(|pass| {
                let cookies: Vec<_> = pass.cookies().collect();
                json!({
                    "url": pass.session.url, "userAgent": pass.session.agent,
                    "cookies": cookies,
                })
            })
            .collect()
    }

    /// For the Dart helper: the headers for each host.
    pub(crate) fn headers(&self) -> Value {
        let hosts: Map<String, Value> = self
            .all()
            .iter()
            .map(|pass| {
                let headers = json!({
                    "Cookie": pass.header(), "User-Agent": pass.session.agent,
                });
                (pass.site.clone(), headers)
            })
            .collect();
        hosts.into()
    }
}

fn names(pass: &Pass) -> Map<String, Value> {
    pass.cookies()
        .map(|cookie| (cookie.name.clone(), cookie.value.clone().into()))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cookie(name: &str, domain: &str, expires: Option<i64>) -> Cookie {
        Cookie {
            name: name.into(),
            value: "1".into(),
            domain: domain.into(),
            path: "/".into(),
            secure: true,
            http_only: true,
            expires,
        }
    }

    #[test]
    fn a_pass_counts_for_its_site_only() {
        let folder = tempfile::tempdir().unwrap();
        let store = Arc::new(Store::in_memory().unwrap());
        let secrets: Arc<dyn Secrets> =
            Arc::new(account::secrets::SecretFile::new(folder.path().join("s")));
        let passes = Passes::new(store.clone(), secrets.clone());
        passes
            .keep(Session {
                url: "https://www.site.test/a".into(),
                agent: "Browser".into(),
                cookies: vec![
                    cookie("cf_clearance", ".site.test", None),
                    cookie("old", "", Some(5)),
                ],
            })
            .unwrap();
        // It is still there after a restart, but not readable in the database.
        let saved: String = Settings::new(&store).get(SAVED).unwrap();
        assert!(!saved.contains("site"));
        let passes = Passes::new(store, secrets);
        let expected = Some(("cf_clearance=1".to_owned(), "Browser".to_owned()));
        assert_eq!(passes.for_url("https://cdn.site.test/x"), expected);
        assert_eq!(passes.for_url("https://evilsite.test/"), None);
        assert_eq!(passes.clearances()["sites"][0]["site"], "site.test");
        assert_eq!(passes.imports()[0]["cookies"][0]["httpOnly"], true);
        passes.forget("https://site.test").unwrap();
        assert_eq!(passes.for_url("https://site.test/"), None);
    }
}
