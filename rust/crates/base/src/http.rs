//! Web requests. Calls block, so make them from a background thread.

use std::{
    io,
    sync::{Arc, PoisonError, RwLock},
    time::Duration,
};

use serde::{Serialize, de::DeserializeOwned};
use ureq::{
    Agent, Body,
    http::{Request, Response},
    tls::{RootCerts, TlsConfig},
};

use crate::proxy::Proxy;

const LIMIT: Duration = Duration::from_secs(30);
/// Waits before trying again, when the connection broke.
const RETRIES: [Duration; 2] = [Duration::from_millis(300), Duration::from_millis(1200)];
const MOST_BYTES: u64 = 64 << 20;

#[derive(Debug)]
pub enum Error {
    /// The request never reached anyone. Not the same as a server that says no:
    /// the screens must not blame a source for a missing connection.
    Offline(String),
    Timeout,
    /// The server said no, with what it said.
    Status(u16, String),
    /// The answer makes no sense.
    Answer(String),
}

pub type Result<T> = std::result::Result<T, Error>;

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Offline(reason) => write!(f, "No connection: {reason}"),
            Self::Timeout => f.write_str("The server took too long to answer"),
            Self::Status(code, _) => write!(f, "The server answered with error {code}"),
            Self::Answer(reason) => write!(f, "The server gave a wrong answer: {reason}"),
        }
    }
}

impl std::error::Error for Error {}

impl Error {
    /// Whether the same request may work later without changing anything.
    pub fn may_pass(&self) -> bool {
        match self {
            Self::Offline(_) | Self::Timeout => true,
            Self::Status(code, _) => *code == 429 || *code >= 500,
            Self::Answer(_) => false,
        }
    }
}

impl From<ureq::Error> for Error {
    fn from(error: ureq::Error) -> Self {
        use ureq::Error as From;
        match error {
            From::Timeout(ureq::Timeout::Connect | ureq::Timeout::Resolve) => {
                Self::Offline("no answer".into())
            }
            From::Timeout(_) => Self::Timeout,
            From::HostNotFound | From::ConnectionFailed => Self::Offline(error.to_string()),
            From::Io(error) if error.kind() == io::ErrorKind::TimedOut => Self::Timeout,
            From::Io(error) => Self::Offline(error.to_string()),
            error => Self::Answer(error.to_string()),
        }
    }
}

#[derive(Clone)]
pub struct Http {
    /// Shared, so that a new proxy counts for every copy.
    agent: Arc<RwLock<Agent>>,
    user_agent: String,
    limit: Duration,
}

impl Http {
    pub fn new(user_agent: &str) -> Self {
        Self::with_limit(user_agent, LIMIT)
    }

    /// For servers that are only worth a shorter wait.
    pub fn with_limit(user_agent: &str, limit: Duration) -> Self {
        Self {
            agent: Arc::new(RwLock::new(build(user_agent, limit, None))),
            user_agent: user_agent.into(),
            limit,
        }
    }

    fn agent(&self) -> Agent {
        self.agent
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// `None` goes back to the system's own way.
    pub fn set_proxy(&self, proxy: Option<&Proxy>) -> Result<()> {
        let proxy = proxy.map(Proxy::connect).transpose();
        let proxy = proxy.map_err(|error| wrong(&error))?;
        let new = build(&self.user_agent, self.limit, proxy);
        *self.agent.write().unwrap_or_else(PoisonError::into_inner) = new;
        Ok(())
    }

    /// Reading can't change anything on a server, so this tries again by itself.
    pub fn get(&self, url: &str, headers: &[(&str, &str)]) -> Result<Vec<u8>> {
        let mut waits = RETRIES.iter();
        loop {
            match self.get_once(url, headers) {
                Err(error) if matches!(error, Error::Offline(_)) => match waits.next() {
                    Some(wait) => std::thread::sleep(*wait),
                    None => return Err(error),
                },
                answer => return answer,
            }
        }
    }

    fn get_once(&self, url: &str, headers: &[(&str, &str)]) -> Result<Vec<u8>> {
        let mut request = self.agent().get(url);
        for (name, value) in headers {
            request = request.header(*name, *value);
        }
        bytes(request.call()?)
    }

    pub fn get_json<T: DeserializeOwned>(&self, url: &str, headers: &[(&str, &str)]) -> Result<T> {
        json(&self.get(url, headers)?)
    }

    /// Never tries again: the server may have done it although the answer was lost.
    pub fn post_json<T: DeserializeOwned>(
        &self,
        url: &str,
        headers: &[(&str, &str)],
        body: &impl Serialize,
    ) -> Result<T> {
        json(&self.send("POST", url, headers, body)?)
    }

    /// For the less common methods, such as `PATCH`. Never tries again either.
    pub fn send(
        &self,
        method: &str,
        url: &str,
        headers: &[(&str, &str)],
        body: &impl Serialize,
    ) -> Result<Vec<u8>> {
        let body = serde_json::to_vec(body).map_err(|error| wrong(&error))?;
        self.send_bytes(method, url, headers, "application/json", body)
    }

    /// Such as a picture.
    pub fn send_bytes(
        &self,
        method: &str,
        url: &str,
        headers: &[(&str, &str)],
        kind: &str,
        body: Vec<u8>,
    ) -> Result<Vec<u8>> {
        let mut request = Request::builder().method(method).uri(url);
        for (name, value) in headers {
            request = request.header(*name, *value);
        }
        let request = request
            .header("Content-Type", kind)
            .body(body)
            .map_err(|error| wrong(&error))?;
        bytes(self.agent().run(request)?)
    }
}

/// Trusts what the PC trusts. Some antivirus programs and companies put their
/// own certificate between us and every website.
pub fn tls() -> TlsConfig {
    TlsConfig::builder()
        .root_certs(RootCerts::PlatformVerifier)
        .build()
}

fn build(user_agent: &str, limit: Duration, proxy: Option<ureq::Proxy>) -> Agent {
    Agent::config_builder()
        .user_agent(user_agent)
        .tls_config(tls())
        .timeout_connect(Some(Duration::from_secs(10)))
        .timeout_global(Some(limit))
        .http_status_as_error(false)
        .proxy(proxy.or_else(ureq::Proxy::try_from_env))
        .build()
        .into()
}

fn wrong(error: &dyn std::fmt::Display) -> Error {
    Error::Answer(format!("This request can't be made: {error}"))
}

fn bytes(mut answer: Response<Body>) -> Result<Vec<u8>> {
    let status = answer.status();
    let body = answer
        .body_mut()
        .with_config()
        .limit(MOST_BYTES)
        .read_to_vec()?;
    if status.is_success() {
        Ok(body)
    } else {
        let text = String::from_utf8_lossy(&body[..body.len().min(2000)]).into_owned();
        Err(Error::Status(status.as_u16(), text))
    }
}

fn json<T: DeserializeOwned>(body: &[u8]) -> Result<T> {
    // Some answers, such as 204, have no body at all.
    let body = if body.is_empty() { b"null" } else { body };
    serde_json::from_slice(body).map_err(|error| Error::Answer(error.to_string()))
}

#[cfg(test)]
mod tests {
    use std::{
        io::{BufRead, BufReader, Read, Write},
        net::TcpListener,
        sync::{
            Arc,
            atomic::{AtomicUsize, Ordering},
        },
    };

    use serde_json::{Value, json};

    use super::*;

    /// Answers each connection with the next of `answers`. An empty one hangs up.
    fn server(answers: &'static [&'static str]) -> (String, Arc<AtomicUsize>) {
        let server = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}", server.local_addr().unwrap());
        let count = Arc::new(AtomicUsize::new(0));
        let counter = count.clone();
        std::thread::spawn(move || {
            for stream in server.incoming() {
                let mut stream = stream.unwrap();
                let answer = answers[counter
                    .fetch_add(1, Ordering::SeqCst)
                    .min(answers.len() - 1)];
                // Windows drops the answer when something sent wasn't read.
                let (mut reader, mut length) = (BufReader::new(&stream), 0);
                loop {
                    let mut line = String::new();
                    if reader.read_line(&mut line).is_err() || line.trim().is_empty() {
                        break;
                    }
                    if let Some(size) = line.to_lowercase().strip_prefix("content-length:") {
                        length = size.trim().parse().unwrap();
                    }
                }
                let _ = reader.read_exact(&mut vec![0; length]);
                let _ = stream.write_all(answer.as_bytes());
            }
        });
        (address, count)
    }

    #[test]
    fn no_internet_is_told_apart_from_a_server_that_says_no() {
        // Nobody listens on this port any more.
        let closed = TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap();
        let error = Http::new("test")
            .get(&format!("http://{closed}"), &[])
            .unwrap_err();
        assert!(matches!(error, Error::Offline(_)), "{error:?}");
        assert!(error.may_pass());

        let (address, count) =
            server(&["HTTP/1.1 403 Forbidden\r\nContent-Length: 2\r\nConnection: close\r\n\r\nno"]);
        let error = Http::new("test").get(&address, &[]).unwrap_err();
        assert!(matches!(&error, Error::Status(403, text) if text == "no"));
        assert!(!error.may_pass());
        assert_eq!(count.load(Ordering::SeqCst), 1, "a no isn't asked again");
    }

    #[test]
    fn reading_survives_a_broken_connection_and_sending_is_never_repeated() {
        const GOOD: &str =
            "HTTP/1.1 200 OK\r\nContent-Length: 8\r\nConnection: close\r\n\r\n{\"a\": 1}";
        let (address, count) = server(&["", GOOD]);
        let http = Http::new("test");
        assert_eq!(
            http.get_json::<Value>(&address, &[]).unwrap(),
            json!({ "a": 1 })
        );
        assert_eq!(count.load(Ordering::SeqCst), 2);

        let (address, count) = server(&["", GOOD]);
        assert!(http.post_json::<Value>(&address, &[], &json!({})).is_err());
        assert_eq!(count.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn wrong_and_empty_answers_are_handled() {
        let (address, _) =
            server(&["HTTP/1.1 200 OK\r\nContent-Length: 5\r\nConnection: close\r\n\r\n<html"]);
        let answer = Http::new("test").get_json::<Value>(&address, &[]);
        assert!(matches!(answer, Err(Error::Answer(_))));
        let (address, _) = server(&["HTTP/1.1 204 No Content\r\nConnection: close\r\n\r\n"]);
        let answer = Http::new("test").post_json::<()>(&address, &[], &json!({}));
        assert!(answer.is_ok(), "{answer:?}");
    }
}
