//! The way sources get to the web: straight, or through the person's proxy.

use std::sync::{Arc, Mutex, PoisonError};

use account::secrets::Secrets;
use base::{http::Http, proxy::Proxy, relay::Relay};
use scripts::web::Web;

use crate::{Error, Result};

const SAVED: &str = "source-proxy";

#[derive(Default)]
enum Way {
    #[default]
    Straight,
    Relay(Relay),
    /// A proxy is set but can't be used. Going straight instead would show the
    /// sites what the person wanted to hide.
    Closed,
}

/// Everything that sources use for the web.
pub struct Lane {
    secrets: Arc<dyn Secrets>,
    https: Vec<Http>,
    web: Arc<Web>,
    way: Mutex<Way>,
}

impl Lane {
    /// Starts with the proxy that was saved, if there is one.
    pub fn new(secrets: Arc<dyn Secrets>, https: Vec<Http>, web: Arc<Web>) -> Result<Self> {
        let lane = Self {
            secrets,
            https,
            web,
            way: Mutex::default(),
        };
        if let Some(proxy) = lane.proxy()? {
            lane.apply(Some(proxy))?;
        }
        Ok(lane)
    }

    pub fn proxy(&self) -> Result<Option<Proxy>> {
        let saved = self.secrets.get(SAVED)?;
        Ok(saved.and_then(|text| serde_json::from_str(&text).ok()))
    }

    /// The engines only follow after they were stopped.
    pub fn set_proxy(&self, proxy: Option<Proxy>) -> Result<()> {
        match &proxy {
            Some(proxy) => {
                let text = serde_json::to_string(proxy)
                    .map_err(|error| Error::Wrong(error.to_string()))?;
                self.secrets.set(SAVED, &text)?;
            }
            None => self.secrets.delete(SAVED)?,
        }
        self.apply(proxy)
    }

    fn apply(&self, proxy: Option<Proxy>) -> Result<()> {
        let mut way = self.way.lock().unwrap_or_else(PoisonError::into_inner);
        *way = Way::Closed;
        for http in &self.https {
            http.set_proxy(proxy.as_ref())?;
        }
        self.web
            .set_proxy(proxy.as_ref())
            .map_err(|error| Error::Wrong(error.to_string()))?;
        *way = match proxy {
            Some(proxy) => Way::Relay(Relay::start(proxy)?),
            None => Way::Straight,
        };
        Ok(())
    }

    /// The port an engine has to use, if any.
    pub(crate) fn port(&self) -> Result<Option<u16>> {
        match &*self.way.lock().unwrap_or_else(PoisonError::into_inner) {
            Way::Straight => Ok(None),
            Way::Relay(relay) => Ok(Some(relay.port())),
            Way::Closed => Err(Error::Wrong("The proxy doesn't work".into())),
        }
    }
}

/// Whether a proxy works, before it is saved.
pub fn try_proxy(proxy: &Proxy, user_agent: &str) -> Result<()> {
    let http = Http::with_limit(user_agent, std::time::Duration::from_secs(8));
    http.set_proxy(Some(proxy))?;
    http.get("https://example.com", &[])?;
    Ok(())
}
