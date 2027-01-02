//! The sync server's tables and functions, as the signed-in person.

use std::{
    collections::HashMap,
    sync::{Mutex, PoisonError},
    time::{Duration, Instant},
};

use base::http::{self, Http};
use serde_json::{Value, json};
use url::form_urlencoded;

use crate::auth::{self, Auth};

/// The server lets an unlocked profile in for 12 hours.
const GRANT_LASTS: Duration = Duration::from_secs(12 * 60 * 60);

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    SignedOut,
    Offline,
    /// The account's login has to be renewed with the password.
    Expired,
    /// This needs the PIN of the profile first.
    Locked,
    /// Another account was signed in while waiting for the answer.
    AccountChanged,
    Refused {
        code: String,
        message: String,
    },
}

pub type Result<T> = std::result::Result<T, Error>;

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::SignedOut => f.write_str("Nobody is signed in"),
            Self::Offline => f.write_str("The server can't be reached"),
            Self::Expired => f.write_str("The password is needed again"),
            Self::Locked => f.write_str("The profile is locked"),
            Self::AccountChanged => f.write_str("The account changed"),
            Self::Refused { code, message } => write!(f, "The server refused: {code} {message}"),
        }
    }
}

impl std::error::Error for Error {}

/// Who is signed in. A trait, so that tests don't need a login server.
pub trait Login: Send + Sync {
    fn user_id(&self) -> Option<String>;
    fn token(&self) -> auth::Result<String>;
}

impl Login for Auth<'_> {
    fn user_id(&self) -> Option<String> {
        self.user().map(|user| user.id)
    }

    fn token(&self) -> auth::Result<String> {
        Auth::token(self)
    }
}

struct Grant {
    token: String,
    since: Instant,
}

pub struct Cloud<'a> {
    http: &'a Http,
    login: &'a dyn Login,
    url: String,
    /// What the server gave us for the right PIN, by account and profile.
    grants: Mutex<HashMap<(String, String), Grant>>,
}

/// A table's columns in an address, such as `user_key=eq.1`.
fn query(parts: &[(&str, &str)]) -> String {
    form_urlencoded::Serializer::new(String::new())
        .extend_pairs(parts)
        .finish()
}

impl<'a> Cloud<'a> {
    pub fn new(http: &'a Http, login: &'a dyn Login, url: &str) -> Self {
        Self {
            http,
            login,
            url: url.trim_end_matches('/').into(),
            grants: Mutex::default(),
        }
    }

    pub fn user_id(&self) -> Option<String> {
        self.login.user_id()
    }

    pub(crate) fn token(&self) -> Result<String> {
        self.login.token().map_err(|error| match error {
            auth::Error::SignedOut => Error::SignedOut,
            auth::Error::Expired => Error::Expired,
            _ => Error::Offline,
        })
    }

    /// For a job with more than one request: all of them are for one account.
    pub fn session(&self) -> Result<Session<'_, 'a>> {
        let owner = self.login.user_id().ok_or(Error::SignedOut)?;
        Ok(Session { cloud: self, owner })
    }

    pub fn call(&self, function: &str, arguments: &Value) -> Result<Value> {
        self.session()?.call(function, arguments)
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<(String, String), Grant>> {
        self.grants.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn grants_of(&self, owner: &str) -> Option<String> {
        let mut grants = self.lock();
        grants.retain(|_, grant| grant.since.elapsed() < GRANT_LASTS);
        let mine: serde_json::Map<_, _> = grants
            .iter()
            .filter(|((of, _), _)| of == owner)
            .map(|((_, profile), grant)| (profile.clone(), grant.token.as_str().into()))
            .collect();
        (!mine.is_empty()).then(|| Value::Object(mine).to_string())
    }

    pub(crate) fn allow(&self, owner: &str, profile: &str, token: &str) {
        let grant = Grant {
            token: token.into(),
            since: Instant::now(),
        };
        self.lock().insert((owner.into(), profile.into()), grant);
    }

    pub(crate) fn forbid(&self, owner: &str, profile: &str) {
        self.lock().remove(&(owner.into(), profile.into()));
    }

    pub(crate) fn is_allowed(&self, owner: &str, profile: &str) -> bool {
        self.lock()
            .get(&(owner.into(), profile.into()))
            .is_some_and(|grant| grant.since.elapsed() < GRANT_LASTS)
    }
}

/// Requests of one account. They fail after another one signed in.
pub struct Session<'c, 'a> {
    cloud: &'c Cloud<'a>,
    pub owner: String,
}

impl Session<'_, '_> {
    /// `filters` are PostgREST's, such as `("user_key", "eq.1")`.
    pub fn select(&self, table: &str, filters: &[(&str, &str)]) -> Result<Vec<Value>> {
        let path = format!("{table}?{}", query(filters));
        match self.ask("GET", &path, None, &Value::Null)? {
            Value::Array(rows) => Ok(rows),
            _ => Err(refused("invalid_response")),
        }
    }

    /// Adds rows, or replaces those with the same primary key.
    pub fn upsert(&self, table: &str, rows: &Value) -> Result<()> {
        let prefer = "resolution=merge-duplicates,return=minimal";
        self.ask("POST", table, Some(prefer), rows).map(drop)
    }

    pub fn update(&self, table: &str, filters: &[(&str, &str)], change: &Value) -> Result<()> {
        debug_assert!(!filters.is_empty(), "this would change every row");
        let path = format!("{table}?{}", query(filters));
        self.ask("PATCH", &path, Some("return=minimal"), change)
            .map(drop)
    }

    pub fn delete(&self, table: &str, filters: &[(&str, &str)]) -> Result<()> {
        debug_assert!(!filters.is_empty(), "this would delete every row");
        let path = format!("{table}?{}", query(filters));
        self.ask("DELETE", &path, Some("return=minimal"), &json!({}))
            .map(drop)
    }

    pub fn call(&self, function: &str, arguments: &Value) -> Result<Value> {
        self.ask("POST", &format!("rpc/{function}"), None, arguments)
    }

    /// Something beside the tables, such as the addons' own service.
    pub fn service(&self, path: &str, body: &Value) -> Result<Value> {
        self.ask("POST", path, None, body)
    }

    /// Whether the account is still the same.
    pub fn check(&self) -> Result<()> {
        match self.cloud.user_id() {
            Some(now) if now == self.owner => Ok(()),
            _ => Err(Error::AccountChanged),
        }
    }

    /// An answer for another account than the one that asked is never used.
    fn ask(&self, method: &str, path: &str, prefer: Option<&str>, body: &Value) -> Result<Value> {
        let Self { cloud, owner } = self;
        let token = cloud.token()?;
        self.check()?;
        let bearer = format!("Bearer {token}");
        let grants = cloud.grants_of(owner);
        let mut headers = vec![("Authorization", bearer.as_str())];
        if let Some(grants) = &grants {
            headers.push(("x-profile-grants", grants));
        }
        if let Some(prefer) = prefer {
            headers.push(("Prefer", prefer));
        }
        let url = format!("{}/{path}", cloud.url);
        let answer = if method == "GET" {
            cloud.http.get(&url, &headers)
        } else {
            cloud.http.send(method, &url, &headers, body)
        };
        self.check()?;
        let answer = answer.map_err(said)?;
        if answer.is_empty() {
            return Ok(Value::Null);
        }
        serde_json::from_slice(&answer).map_err(|_| refused("invalid_response"))
    }
}

/// For answers that only the caller can judge.
pub fn refused(code: &str) -> Error {
    Error::Refused {
        code: code.into(),
        message: String::new(),
    }
}

pub(crate) fn said(error: http::Error) -> Error {
    let http::Error::Status(status, text) = error else {
        return match error {
            http::Error::Answer(message) => Error::Refused {
                code: "invalid_response".into(),
                message,
            },
            _ => Error::Offline,
        };
    };
    if status == 429 || status >= 500 {
        return Error::Offline;
    }
    let said: Value = serde_json::from_str(&text).unwrap_or_default();
    let code = said["code"].as_str().unwrap_or_default();
    match code {
        "PT403" => Error::Locked,
        "PGRST301" | "PGRST303" => Error::Expired,
        _ => Error::Refused {
            code: if code.is_empty() {
                status.to_string()
            } else {
                code.into()
            },
            message: said["message"].as_str().unwrap_or_default().into(),
        },
    }
}

#[cfg(any(test, feature = "fake"))]
pub mod fake {
    //! A sync server for tests, also those of other crates.

    use std::{
        io::{BufRead, BufReader, Read, Write},
        net::TcpListener,
        sync::Arc,
    };

    use super::*;

    /// Gets "METHOD path", the headers and the body. Gives the status and answer.
    type Answer = dyn FnMut(&str, &HashMap<String, String>, &Value) -> (u16, Value) + Send;

    pub fn serve(
        mut answer: impl FnMut(&str, &HashMap<String, String>, &Value) -> (u16, Value) + Send + 'static,
    ) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}", listener.local_addr().unwrap());
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                one(stream.unwrap(), &mut answer);
            }
        });
        address
    }

    fn one(mut stream: std::net::TcpStream, answer: &mut Answer) {
        let mut reader = BufReader::new(stream.try_clone().unwrap());
        let mut line = String::new();
        if reader.read_line(&mut line).unwrap_or(0) == 0 {
            return;
        }
        let request = line.rsplit_once(" HTTP").unwrap().0.to_owned();
        let mut headers = HashMap::new();
        loop {
            line.clear();
            reader.read_line(&mut line).unwrap();
            let Some((name, value)) = line.trim().split_once(':') else {
                break;
            };
            headers.insert(name.to_lowercase(), value.trim().to_owned());
        }
        let length = headers
            .get("content-length")
            .map_or(0, |length| length.parse().unwrap());
        let mut body = vec![0; length];
        reader.read_exact(&mut body).unwrap();
        let body = serde_json::from_slice(&body).unwrap_or_default();
        let (status, value) = answer(&request, &headers, &body);
        // 0 hangs up, as a broken connection does.
        if status > 0 {
            let text = value.to_string();
            let _ = write!(
                stream,
                "HTTP/1.1 {status} X\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{text}",
                text.len()
            );
        }
    }

    #[derive(Clone)]
    pub struct Person(Arc<Mutex<Option<String>>>);

    impl Person {
        pub fn new(id: &str) -> Self {
            Self(Arc::new(Mutex::new(Some(id.into()))))
        }

        pub fn change(&self, id: Option<&str>) {
            *self.0.lock().unwrap() = id.map(str::to_owned);
        }
    }

    impl Login for Person {
        fn user_id(&self) -> Option<String> {
            self.0.lock().unwrap().clone()
        }

        fn token(&self) -> auth::Result<String> {
            self.user_id()
                .map(|id| format!("token-{id}"))
                .ok_or(auth::Error::SignedOut)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        fake::{Person, serve},
        *,
    };

    #[test]
    fn understands_what_the_server_says() {
        let http = Http::new("test");
        let person = Person::new("a");
        let url = serve(|request, _, _| match request {
            "GET /rows?user_key=eq.a%26b" => (200, json!([{ "n": 1 }])),
            "POST /rpc/locked" => (403, json!({ "code": "PT403", "message": "x" })),
            "POST /rpc/old" => (401, json!({ "code": "PGRST301" })),
            "POST /rpc/busy" => (503, json!({})),
            "POST /rpc/none" => (404, json!({ "code": "PGRST202", "message": "m" })),
            other => panic!("{other}"),
        });
        let cloud = Cloud::new(&http, &person, &url);
        assert_eq!(
            cloud
                .session()
                .unwrap()
                .select("rows", &[("user_key", "eq.a&b")]),
            Ok(vec![json!({ "n": 1 })])
        );
        let call = |name| cloud.call(name, &json!({})).unwrap_err();
        assert_eq!(call("locked"), Error::Locked);
        assert_eq!(call("old"), Error::Expired);
        assert_eq!(call("busy"), Error::Offline);
        assert!(matches!(call("none"), Error::Refused { code, .. } if code == "PGRST202"));
        person.change(None);
        assert_eq!(call("locked"), Error::SignedOut);
    }

    #[test]
    fn an_answer_for_another_account_is_dropped() {
        let http = Http::new("test");
        let person = Person::new("a");
        let other = person.clone();
        let url = serve(move |_, _, _| {
            other.change(Some("b"));
            (200, json!([]))
        });
        let cloud = Cloud::new(&http, &person, &url);
        assert_eq!(
            cloud.session().unwrap().select("rows", &[]),
            Err(Error::AccountChanged)
        );
    }

    #[test]
    fn a_grant_is_sent_for_its_own_account_only() {
        let http = Http::new("test");
        let person = Person::new("a");
        let url = serve(|_, headers, _| (200, json!(headers.get("x-profile-grants"))));
        let cloud = Cloud::new(&http, &person, &url);
        cloud.allow("a", "kid", "t1");
        assert_eq!(
            cloud.call("x", &json!({})).unwrap(),
            json!("{\"kid\":\"t1\"}")
        );
        person.change(Some("b"));
        assert_eq!(cloud.call("x", &json!({})).unwrap(), Value::Null);
        person.change(Some("a"));
        cloud.forbid("a", "kid");
        assert_eq!(cloud.call("x", &json!({})).unwrap(), Value::Null);
    }
}
