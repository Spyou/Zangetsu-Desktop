use std::{
    fs::File,
    net::{Ipv4Addr, TcpListener},
    path::Path,
    process::{Child, Stdio},
    sync::{Mutex, PoisonError},
    time::{Duration, Instant},
};

use serde_json::{Value, json};

use crate::{Error, Java, Needs, Result, java::stop};

const START_LIMIT: Duration = Duration::from_secs(40);
const KEY_HEADER: &str = "X-Zangetsu-Key";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Aniyomi,
    Mihon,
}

/// The engine for Aniyomi and Mihon extensions (our modified Miwayomi).
pub struct Extensions {
    child: Mutex<Child>,
    http: ureq::Agent,
    address: String,
    key: String,
}

impl Extensions {
    /// `jar` is `miwayomi-all.jar`. `data` holds its files and `engine.log`.
    pub fn start(java: &Java, jar: &Path, data: &Path, needs: Needs) -> Result<Self> {
        std::fs::create_dir_all(data)?;
        if !jar.is_file() {
            return Err(Error::Start(format!("{} is missing", jar.display())));
        }
        let port = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?
            .local_addr()?
            .port();
        let mut secret = [0_u8; 32];
        getrandom::fill(&mut secret).map_err(|error| Error::Start(error.to_string()))?;
        let key: String = secret.iter().map(|byte| format!("{byte:02x}")).collect();
        let log = File::create(data.join("engine.log"))?;
        let child = java
            .command(needs)
            .arg("-jar")
            .arg(jar)
            .args(["--host", "127.0.0.1", "--port", &port.to_string(), "--data"])
            .arg(data)
            .arg("--no-open")
            .env("ZANGETSU_TOKEN", &key)
            .env("ZANGETSU_PARENT_PID", std::process::id().to_string())
            .stdout(log.try_clone()?)
            .stderr(log)
            .stdin(Stdio::null())
            .spawn()?;
        let engine = Self {
            child: Mutex::new(child),
            // Never through a proxy: the engine is on this PC.
            http: ureq::Agent::config_builder()
                .proxy(None)
                .http_status_as_error(false)
                .build()
                .into(),
            address: format!("http://127.0.0.1:{port}/zangetsu"),
            key,
        };
        engine.wait_until_ready()?;
        Ok(engine)
    }

    fn wait_until_ready(&self) -> Result<()> {
        let end = Instant::now() + START_LIMIT;
        while Instant::now() < end {
            if !self.is_running() {
                return Err(Error::Start("it stopped at once. See engine.log".into()));
            }
            let health = self
                .http
                .get(format!("{}/health", self.address))
                .header(KEY_HEADER, &self.key)
                .config()
                .timeout_global(Some(Duration::from_secs(5)))
                .build()
                .call()
                .and_then(|mut answer| answer.body_mut().read_json::<Value>());
            if health.is_ok_and(|health| health["service"] == "zangetsu-extensions") {
                return Ok(());
            }
            std::thread::sleep(Duration::from_millis(250));
        }
        Err(Error::Timeout(START_LIMIT))
    }

    pub fn is_running(&self) -> bool {
        let mut child = self.child.lock().unwrap_or_else(PoisonError::into_inner);
        matches!(child.try_wait(), Ok(None))
    }

    /// After a broken connection. An engine that crashed needs a moment to end.
    fn stays(&self) -> bool {
        let end = Instant::now() + Duration::from_secs(1);
        while self.is_running() {
            if Instant::now() >= end {
                return true;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        false
    }

    pub fn call(&self, kind: Kind, method: &str, args: Value) -> Result<Value> {
        let limit = limit(method);
        let kind = match kind {
            Kind::Aniyomi => "aniyomi",
            Kind::Mihon => "mihon",
        };
        let answer = self
            .http
            .post(format!("{}/invoke", self.address))
            .header(KEY_HEADER, &self.key)
            .config()
            .timeout_global(Some(limit))
            .build()
            .send_json(json!({ "kind": kind, "method": method, "args": args }));
        let mut answer = match answer {
            Ok(answer) => answer,
            Err(ureq::Error::Timeout(_)) => return Err(Error::Timeout(limit)),
            Err(error) if self.stays() => return Err(Error::Answer(error.to_string())),
            Err(_) => return Err(Error::Stopped("See engine.log".into())),
        };
        if answer.status() != 200 {
            return Err(Error::Answer(format!("HTTP {}", answer.status())));
        }
        // Covers come back inside the answer, so allow more than the usual 10 MB.
        let mut answer: Value = answer
            .body_mut()
            .with_config()
            .limit(64 << 20)
            .read_json()
            .map_err(|error| match error {
                ureq::Error::Timeout(_) => Error::Timeout(limit),
                error => Error::Answer(error.to_string()),
            })?;
        if let Some(error) = answer.get("error").filter(|error| !error.is_null()) {
            let text = |key: &str| error[key].as_str().unwrap_or("unknown").to_owned();
            return Err(Error::Failed {
                kind: text("code"),
                // The Dart helper says it with the same words.
                message: match error["details"].as_str() {
                    Some(url) if error["code"] == "CLOUDFLARE" => {
                        format!("Cloudflare challenge at {url}")
                    }
                    // Java writes whole pages about code that it can't load.
                    _ => text("message")
                        .lines()
                        .take(5)
                        .collect::<Vec<_>>()
                        .join("\n"),
                },
            });
        }
        Ok(answer["result"].take())
    }
}

impl Drop for Extensions {
    fn drop(&mut self) {
        let child = self.child.get_mut().unwrap_or_else(PoisonError::into_inner);
        stop(child, Duration::ZERO);
    }
}

/// How long each action may take. These are the limits the Flutter app ended up with.
fn limit(method: &str) -> Duration {
    Duration::from_secs(match method {
        "getImage" | "imageCookie" | "listSources" => 30,
        "search" | "getPopular" | "getLatest" | "getFilterList" => 75,
        "getDetails"
        | "getEpisodes"
        | "getChapters"
        | "getAnimeEpisodeUpdate"
        | "getAnimeSeasonUpdate" => 45,
        // These convert or load whole extensions.
        "installExtension" | "loadInstalled" | "uninstallExtension" => 120,
        _ => 60,
    })
}
