//! The web, as the scripts see it.

use std::{
    collections::HashMap,
    sync::{Arc, Mutex, OnceLock, PoisonError, RwLock},
    time::Duration,
};

use base::proxy::Proxy;
use base64::{Engine, prelude::BASE64_STANDARD};
use serde::{Deserialize, Serialize};
use ureq::{Agent, ResponseExt, http};

const LONGEST: Duration = Duration::from_secs(20);
const MOST_BYTES: u64 = 32 << 20;
/// Many websites refuse programs that don't look like a browser at all.
const USER_AGENT: &str = "Mozilla/5.0";

/// What `fetch` of the scripts sends.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Request {
    pub url: String,
    #[serde(default = "get")]
    pub method: String,
    #[serde(default, deserialize_with = "headers")]
    pub headers: Vec<(String, String)>,
    pub body: Option<String>,
    /// For a body that isn't text.
    pub body_base64: Option<String>,
    #[serde(default)]
    pub timeout_ms: u64,
    #[serde(default = "yes")]
    pub follow_redirects: bool,
}

fn get() -> String {
    "GET".into()
}

fn yes() -> bool {
    true
}

/// Scripts also write numbers as headers.
fn headers<'de, D: serde::Deserializer<'de>>(
    from: D,
) -> std::result::Result<Vec<(String, String)>, D::Error> {
    let headers = HashMap::<String, serde_json::Value>::deserialize(from)?;
    let mut headers: Vec<_> = headers
        .into_iter()
        .filter_map(|(name, value)| match value {
            serde_json::Value::Null => None,
            serde_json::Value::String(text) => Some((name, text)),
            value => Some((name, value.to_string())),
        })
        .collect();
    headers.sort();
    Ok(headers)
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Answer {
    pub status: u16,
    pub status_text: String,
    pub headers: HashMap<String, String>,
    pub url: String,
    pub body: String,
    #[serde(skip)]
    pub bytes: Vec<u8>,
}

impl Answer {
    /// Cloudflare wants to see a person before it shows the page.
    pub fn wants_check(&self) -> bool {
        if !matches!(self.status, 403 | 503) {
            return false;
        }
        let marked = self
            .headers
            .get("cf-mitigated")
            .is_some_and(|value| value.to_lowercase().contains("challenge"));
        let page = self.body.to_lowercase();
        marked || page.contains("just a moment") || page.contains("cf-chl")
    }
}

pub type Result = std::result::Result<Arc<Answer>, String>;

/// Gives what the person got for a website by passing its check: cookies and
/// the browser's name.
pub type Passes = dyn Fn(&str) -> Option<(String, String)> + Send + Sync;

pub struct Web {
    agent: RwLock<Agent>,
    /// Several sources ask for the same page at the same time. One answer does.
    running: Mutex<HashMap<Request, Arc<OnceLock<Result>>>>,
    passes: Box<Passes>,
}

fn build(proxy: Option<ureq::Proxy>) -> Agent {
    Agent::config_builder()
        .tls_config(base::http::tls())
        .http_status_as_error(false)
        .timeout_connect(Some(Duration::from_secs(10)))
        .max_redirects_will_error(false)
        .proxy(proxy.or_else(ureq::Proxy::try_from_env))
        .build()
        .into()
}

impl Default for Web {
    fn default() -> Self {
        Self::new(|_| None)
    }
}

impl Web {
    pub fn new(passes: impl Fn(&str) -> Option<(String, String)> + Send + Sync + 'static) -> Self {
        Self {
            agent: RwLock::new(build(None)),
            running: Mutex::default(),
            passes: Box::new(passes),
        }
    }

    /// `None` goes back to the system's own way.
    pub fn set_proxy(&self, proxy: Option<&Proxy>) -> std::result::Result<(), ureq::Error> {
        let new = build(proxy.map(Proxy::connect).transpose()?);
        *self.agent.write().unwrap_or_else(PoisonError::into_inner) = new;
        Ok(())
    }

    pub fn fetch(&self, request: &Request) -> Result {
        if request.method != "GET" {
            return self.fetch_once(request).map(Arc::new);
        }
        let lock = || self.running.lock().unwrap_or_else(PoisonError::into_inner);
        let shared = lock().entry(request.clone()).or_default().clone();
        let answer = shared
            .get_or_init(|| self.fetch_once(request).map(Arc::new))
            .clone();
        // Only while it runs: the next one may get another answer.
        lock().remove(request);
        answer
    }

    fn fetch_once(&self, request: &Request) -> std::result::Result<Answer, String> {
        let wanted = Duration::from_millis(request.timeout_ms);
        let time = if wanted.is_zero() {
            LONGEST
        } else {
            wanted.min(LONGEST)
        };
        let mut builder = http::Request::builder()
            .method(request.method.as_str())
            .uri(&request.url);
        let has = |name: &str| {
            let mut headers = request.headers.iter();
            headers.any(|(header, _)| header.eq_ignore_ascii_case(name))
        };
        let host = request.url.parse::<http::Uri>().ok();
        let host = host.as_ref().and_then(|url| url.host()).unwrap_or_default();
        let pass = (self.passes)(host);
        for (name, value) in &request.headers {
            let ours = ["content-length", "host", "connection", "accept-encoding"];
            let replaced = pass.is_some() && name.eq_ignore_ascii_case("user-agent");
            if ours.contains(&name.to_lowercase().as_str()) || replaced {
                continue;
            }
            builder = builder.header(name, value);
        }
        if let Some((cookies, browser)) = &pass {
            builder = builder
                .header("Cookie", cookies)
                .header("User-Agent", browser);
        } else if !has("user-agent") {
            builder = builder.header("User-Agent", USER_AGENT);
        }
        let text = |error: &dyn std::fmt::Display| error.to_string();
        let redirects = if request.follow_redirects { 5 } else { 0 };
        let body = match (&request.body_base64, &request.body) {
            (Some(body), _) => Some(BASE64_STANDARD.decode(body).map_err(|error| text(&error))?),
            (None, body) => body.as_ref().map(|body| body.clone().into_bytes()),
        };
        let agent = self
            .agent
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        let mut answer = match body {
            Some(body) => {
                let request = builder.body(body).map_err(|error| text(&error))?;
                let limited = agent.configure_request(request).timeout_global(Some(time));
                agent.run(limited.max_redirects(redirects).build())
            }
            None => {
                let request = builder.body(()).map_err(|error| text(&error))?;
                let limited = agent.configure_request(request).timeout_global(Some(time));
                agent.run(limited.max_redirects(redirects).build())
            }
        }
        .map_err(|error| text(&error))?;
        let mut headers: HashMap<String, String> = HashMap::new();
        for (name, value) in answer.headers() {
            let value = String::from_utf8_lossy(value.as_bytes());
            headers
                .entry(name.as_str().into())
                .and_modify(|old| *old = format!("{old}, {value}"))
                .or_insert_with(|| value.into());
        }
        let body = answer
            .body_mut()
            .with_config()
            .limit(MOST_BYTES)
            .read_to_vec()
            .map_err(|error| error.to_string())?;
        Ok(Answer {
            status: answer.status().as_u16(),
            status_text: answer
                .status()
                .canonical_reason()
                .unwrap_or_default()
                .into(),
            url: answer.get_uri().to_string(),
            headers,
            body: String::from_utf8_lossy(&body).into_owned(),
            bytes: body,
        })
    }
}
