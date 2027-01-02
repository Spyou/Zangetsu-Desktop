//! Signing in and staying signed in.
//!
//! Two rules from the Flutter app, learned the hard way:
//! - No internet is never an expired login.
//! - The app never signs a person out by itself. When the server refuses the
//!   login, the library stays and the app asks for the password again.

use std::{
    sync::{Mutex, MutexGuard, PoisonError},
    time::{Duration, Instant},
};

use base::{
    http::{self, Http},
    settings::Settings,
    store::Store,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{secrets::Secrets, server::Server};

/// The long-lived part of the login. The short-lived part is only in memory.
const LOGIN: &str = "login";
/// Who is signed in, without any secrets, so that the app starts offline.
const USER: &str = "auth.user";
const RENEW_EARLY: Duration = Duration::from_secs(60);

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct User {
    pub id: String,
    pub name: String,
    pub email: String,
    pub avatar_path: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum State {
    SignedOut,
    SignedIn {
        user: User,
        /// The server no longer takes this login. Sync waits for the password.
        needs_password: bool,
    },
}

#[derive(Debug, PartialEq, Eq)]
pub enum Error {
    SignedOut,
    Offline,
    /// The saved login was refused: ask for the password.
    Expired,
    WrongPassword,
    EmailNotConfirmed,
    AlreadyRegistered,
    /// What the server said, such as "password too short".
    Refused(String),
    /// The login can't be saved on this PC.
    Storage(String),
}

pub type Result<T> = std::result::Result<T, Error>;

#[derive(Debug, PartialEq, Eq)]
pub enum SignUp {
    SignedIn,
    /// The person has to open the link in the email first.
    ConfirmEmail,
}

struct Session {
    token: String,
    until: Instant,
}

pub struct Auth<'a> {
    http: &'a Http,
    store: &'a Store,
    secrets: &'a dyn Secrets,
    server: Server,
    state: Mutex<State>,
    /// Held while renewing: a login can be renewed only once, so a second try at
    /// the same time would make the server refuse both.
    session: Mutex<Option<Session>>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl<'a> Auth<'a> {
    /// Opens with what this PC knows, without the internet.
    pub fn open(
        http: &'a Http,
        store: &'a Store,
        secrets: &'a dyn Secrets,
        server: Server,
    ) -> Self {
        let state = Settings::new(store)
            .get(USER)
            .map_or(State::SignedOut, |user| State::SignedIn {
                user,
                needs_password: false,
            });
        Self {
            http,
            store,
            secrets,
            server,
            state: Mutex::new(state),
            session: Mutex::new(None),
        }
    }

    pub fn state(&self) -> State {
        lock(&self.state).clone()
    }

    pub fn user(&self) -> Option<User> {
        match self.state() {
            State::SignedIn { user, .. } => Some(user),
            State::SignedOut => None,
        }
    }

    /// A token for the next request, renewed when needed.
    pub fn token(&self) -> Result<String> {
        let mut session = lock(&self.session);
        if let Some(session) = session.as_ref()
            && session.until > Instant::now() + RENEW_EARLY
        {
            return Ok(session.token.clone());
        }
        if self.user().is_none() {
            return Err(Error::SignedOut);
        }
        let saved = self.secrets.get(LOGIN).map_err(storage)?;
        let Some(login) = saved else {
            self.ask_for_password();
            return Err(Error::Expired);
        };
        let answer = self.auth(
            "POST",
            "token?grant_type=refresh_token",
            None,
            &json!({ "refresh_token": login }),
        );
        match answer {
            Ok(answer) => {
                let token = self.keep(&mut session, &answer)?;
                if let State::SignedIn { needs_password, .. } = &mut *lock(&self.state) {
                    *needs_password = false;
                }
                Ok(token)
            }
            // The old token may still work for its last minute.
            Err(Failure::Offline) => session
                .as_ref()
                .filter(|session| session.until > Instant::now())
                .map(|session| session.token.clone())
                .ok_or(Error::Offline),
            Err(Failure::Said { .. }) => {
                *session = None;
                self.ask_for_password();
                Err(Error::Expired)
            }
        }
    }

    fn ask_for_password(&self) {
        if let State::SignedIn { needs_password, .. } = &mut *lock(&self.state) {
            *needs_password = true;
        }
    }

    pub fn sign_in(&self, email: &str, password: &str) -> Result<User> {
        let body = json!({ "email": email.trim(), "password": password });
        let answer = self
            .auth("POST", "token?grant_type=password", None, &body)
            .map_err(|failure| match failure {
                Failure::Said { code, .. } if code == "email_not_confirmed" => {
                    Error::EmailNotConfirmed
                }
                Failure::Said { status: 400, .. } => Error::WrongPassword,
                failure => failure.into(),
            })?;
        self.signed_in(&answer)
    }

    /// Asks for the password of the same account, after the login expired.
    pub fn sign_in_again(&self, password: &str) -> Result<User> {
        let user = self.user().ok_or(Error::SignedOut)?;
        self.sign_in(&user.email, password)
    }

    pub fn sign_up(&self, name: &str, email: &str, password: &str) -> Result<SignUp> {
        let body = json!({ "email": email.trim(), "password": password, "data": { "name": name } });
        let answer = self
            .auth("POST", "signup", None, &body)
            .map_err(|failure| match failure {
                Failure::Said { code, message, .. }
                    if matches!(code.as_str(), "user_already_exists" | "email_exists")
                        || message.to_lowercase().contains("already registered") =>
                {
                    Error::AlreadyRegistered
                }
                failure => failure.into(),
            })?;
        if answer["access_token"].is_string() {
            self.signed_in(&answer)?;
            self.change_profile(&json!({ "display_name": name }))?;
            return Ok(SignUp::SignedIn);
        }
        // To hide who has an account, the server answers a taken email like a
        // new one, only without any way to sign in.
        let account = answer.get("user").unwrap_or(&answer);
        if account["identities"].as_array().is_some_and(Vec::is_empty) {
            return Err(Error::AlreadyRegistered);
        }
        Ok(SignUp::ConfirmEmail)
    }

    pub fn reset_password(&self, email: &str) -> Result<()> {
        self.auth("POST", "recover", None, &json!({ "email": email.trim() }))?;
        Ok(())
    }

    /// Always works, also offline. Sync what is unsaved before this.
    pub fn sign_out(&self) -> Result<()> {
        let mut session = lock(&self.session);
        if let Some(session) = session.take() {
            // Ends the login on the server as well, if it can be reached.
            let _ = self.auth(
                "POST",
                "logout?scope=local",
                Some(&session.token),
                &json!({}),
            );
        }
        self.secrets.delete(LOGIN).map_err(storage)?;
        Settings::new(self.store).remove(USER).map_err(storage)?;
        *lock(&self.state) = State::SignedOut;
        Ok(())
    }

    pub fn change_name(&self, name: &str) -> Result<()> {
        self.change_profile(&json!({ "display_name": name }))?;
        let token = self.token()?;
        self.auth(
            "PUT",
            "user",
            Some(&token),
            &json!({ "data": { "name": name } }),
        )?;
        let mut user = self.user().ok_or(Error::SignedOut)?;
        user.name = name.into();
        self.remember(user)
    }

    /// Reads the name and picture again, as another device may have changed them.
    pub fn refresh_user(&self) -> Result<User> {
        let token = self.token()?;
        let mut user = self.user().ok_or(Error::SignedOut)?;
        let url = format!(
            "{}/rest/v1/profiles?select=*&id=eq.{}",
            self.server.auth, user.id
        );
        let bearer = format!("Bearer {token}");
        let rows: Vec<Value> = self
            .http
            .get_json(&url, &self.headers(&bearer))
            .map_err(Failure::from)?;
        if let Some(row) = rows.first() {
            if let Some(name) = row["display_name"].as_str() {
                user.name = name.into();
            }
            user.avatar_path = row["avatar_path"].as_str().map(str::to_owned);
        }
        self.remember(user.clone())?;
        Ok(user)
    }

    pub fn avatar_url(&self, path: &str) -> String {
        format!(
            "{}/storage/v1/object/public/avatars/{path}",
            self.server.auth
        )
    }

    fn change_profile(&self, change: &Value) -> Result<()> {
        let token = self.token()?;
        let mut row = change.clone();
        row["id"] = self.user().ok_or(Error::SignedOut)?.id.into();
        let bearer = format!("Bearer {token}");
        let mut headers = self.headers(&bearer).to_vec();
        headers.push(("Prefer", "resolution=merge-duplicates"));
        let url = format!("{}/rest/v1/profiles", self.server.auth);
        self.http
            .send("POST", &url, &headers, &row)
            .map_err(Failure::from)?;
        Ok(())
    }

    fn signed_in(&self, answer: &Value) -> Result<User> {
        let account = &answer["user"];
        let text = |value: &Value| value.as_str().unwrap_or_default().to_owned();
        let user = User {
            id: text(&account["id"]),
            name: text(&account["user_metadata"]["name"]),
            email: text(&account["email"]),
            avatar_path: None,
        };
        if user.id.is_empty() {
            return Err(Error::Refused("The server sent no account.".into()));
        }
        self.keep(&mut lock(&self.session), answer)?;
        self.remember(user.clone())?;
        // The name and picture are nice to have. Signing in worked already.
        Ok(self.refresh_user().unwrap_or(user))
    }

    fn remember(&self, user: User) -> Result<()> {
        Settings::new(self.store)
            .set(USER, &user)
            .map_err(storage)?;
        *lock(&self.state) = State::SignedIn {
            user,
            needs_password: false,
        };
        Ok(())
    }

    fn keep(&self, session: &mut Option<Session>, answer: &Value) -> Result<String> {
        let (Some(token), Some(login)) = (
            answer["access_token"].as_str(),
            answer["refresh_token"].as_str(),
        ) else {
            return Err(Error::Refused("The server sent no login.".into()));
        };
        // The old one is used up, so save the new one before anything else.
        self.secrets.set(LOGIN, login).map_err(storage)?;
        let seconds = answer["expires_in"].as_u64().unwrap_or(3600);
        *session = Some(Session {
            token: token.into(),
            until: Instant::now() + Duration::from_secs(seconds),
        });
        Ok(token.into())
    }

    fn headers<'h>(&'h self, bearer: &'h str) -> [(&'h str, &'h str); 2] {
        [
            ("apikey", self.server.public_key.as_str()),
            ("Authorization", bearer),
        ]
    }

    fn auth(
        &self,
        method: &str,
        path: &str,
        token: Option<&str>,
        body: &Value,
    ) -> std::result::Result<Value, Failure> {
        let url = format!("{}/auth/v1/{path}", self.server.auth);
        let bearer = format!("Bearer {}", token.unwrap_or(&self.server.public_key));
        let answer = self.http.send(method, &url, &self.headers(&bearer), body)?;
        Ok(serde_json::from_slice(&answer).unwrap_or(Value::Null))
    }
}

enum Failure {
    /// Nobody answered, or the server has trouble. It says nothing about the login.
    Offline,
    Said {
        status: u16,
        code: String,
        message: String,
    },
}

impl From<http::Error> for Failure {
    fn from(error: http::Error) -> Self {
        match error {
            http::Error::Status(status, text) if !(status == 429 || status >= 500) => {
                let said: Value = serde_json::from_str(&text).unwrap_or_default();
                let first = |names: &[&str]| {
                    names
                        .iter()
                        .find_map(|name| said[*name].as_str())
                        .unwrap_or_default()
                        .to_owned()
                };
                Self::Said {
                    status,
                    code: first(&["error_code", "error"]),
                    message: first(&["msg", "message", "error_description"]),
                }
            }
            _ => Self::Offline,
        }
    }
}

impl From<Failure> for Error {
    fn from(failure: Failure) -> Self {
        match failure {
            Failure::Offline => Self::Offline,
            Failure::Said {
                message, status, ..
            } if message.is_empty() => {
                Self::Refused(format!("The server answered with error {status}."))
            }
            Failure::Said { message, .. } => Self::Refused(message),
        }
    }
}

fn storage(error: impl std::fmt::Display) -> Error {
    Error::Storage(error.to_string())
}

#[cfg(test)]
mod tests {
    use std::{
        io::{BufRead, BufReader, Read, Write},
        net::TcpListener,
        sync::Arc,
    };

    use super::*;
    use crate::secrets::SecretFile;

    /// Plays the server. Every renewal uses the login up, as the real one does.
    #[derive(Default)]
    struct Fake {
        login: u32,
        renewals: u32,
        status: Option<u16>,
        lifetime: u64,
        log: Vec<String>,
    }

    fn answer(fake: &mut Fake, request: &str, body: &Value) -> (u16, Value) {
        if let Some(status) = fake.status {
            return (status, json!({ "msg": "no" }));
        }
        fake.log.push(request.into());
        let account = json!({ "id": "u1", "email": "a@b.c", "user_metadata": { "name": "First" } });
        let session = |fake: &mut Fake| {
            fake.login += 1;
            (
                200,
                json!({ "access_token": format!("token{}", fake.login),
                    "refresh_token": format!("login{}", fake.login),
                    "expires_in": fake.lifetime, "user": account }),
            )
        };
        if request.contains("grant_type=password") {
            return match body["password"].as_str().unwrap() {
                "right" => session(fake),
                "new" => (
                    400,
                    json!({ "error_code": "email_not_confirmed", "msg": "x" }),
                ),
                _ => (
                    400,
                    json!({ "error_code": "invalid_credentials", "msg": "x" }),
                ),
            };
        }
        if request.contains("grant_type=refresh_token") {
            fake.renewals += 1;
            return if body["refresh_token"] == format!("login{}", fake.login) {
                session(fake)
            } else {
                (
                    400,
                    json!({ "error_code": "refresh_token_not_found", "msg": "x" }),
                )
            };
        }
        if request.starts_with("POST /auth/v1/signup") {
            return match body["email"].as_str().unwrap() {
                "taken@b.c" => (200, json!({ "id": "x", "identities": [] })),
                "new@b.c" => (200, json!({ "id": "x", "identities": [{}] })),
                _ => (422, json!({ "msg": "Password is too short" })),
            };
        }
        if request.starts_with("GET /rest/v1/profiles") {
            return (
                200,
                json!([{ "display_name": "Chosen", "avatar_path": "u1/a.png" }]),
            );
        }
        (200, json!({}))
    }

    struct Setup {
        fake: Arc<Mutex<Fake>>,
        server: Server,
        store: Store,
        secrets: SecretFile,
        http: Http,
        _folder: tempfile::TempDir,
    }

    impl Setup {
        fn new(lifetime: u64) -> Self {
            let fake = Arc::new(Mutex::new(Fake {
                lifetime,
                ..Default::default()
            }));
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let address = format!("http://{}", listener.local_addr().unwrap());
            let shared = fake.clone();
            std::thread::spawn(move || {
                for stream in listener.incoming() {
                    let mut stream = stream.unwrap();
                    let mut reader = BufReader::new(stream.try_clone().unwrap());
                    let mut first = String::new();
                    reader.read_line(&mut first).unwrap();
                    let mut length = 0;
                    loop {
                        let mut line = String::new();
                        if reader.read_line(&mut line).unwrap() <= 2 {
                            break;
                        }
                        if let Some(value) = line.to_lowercase().strip_prefix("content-length:") {
                            length = value.trim().parse().unwrap();
                        }
                    }
                    let mut body = vec![0; length];
                    reader.read_exact(&mut body).unwrap();
                    let body = serde_json::from_slice(&body).unwrap_or_default();
                    let (status, answer) = answer(&mut lock(&shared), first.trim(), &body);
                    let answer = answer.to_string();
                    let _ = write!(
                        stream,
                        "HTTP/1.1 {status} X\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{answer}",
                        answer.len()
                    );
                }
            });
            let folder = tempfile::tempdir().unwrap();
            Self {
                fake,
                server: Server {
                    auth: address.clone(),
                    sync: address,
                    public_key: "public".into(),
                },
                store: Store::in_memory().unwrap(),
                secrets: SecretFile::new(folder.path().join("secrets")),
                http: Http::new("test"),
                _folder: folder,
            }
        }

        fn open(&self) -> Auth<'_> {
            Auth::open(&self.http, &self.store, &self.secrets, self.server.clone())
        }
    }

    #[test]
    fn a_login_survives_a_restart() {
        let setup = Setup::new(3600);
        let auth = setup.open();
        assert_eq!(auth.state(), State::SignedOut);
        assert_eq!(auth.token(), Err(Error::SignedOut));
        let user = auth.sign_in(" a@b.c ", "right").unwrap();
        assert_eq!(
            (user.name.as_str(), user.avatar_path.as_deref()),
            ("Chosen", Some("u1/a.png"))
        );
        assert_eq!(auth.token().unwrap(), "token1");
        drop(auth);

        let auth = setup.open();
        assert_eq!(auth.user(), Some(user));
        assert_eq!(auth.token().unwrap(), "token2");
        assert_eq!(auth.token().unwrap(), "token2", "only renewed when needed");
        auth.sign_out().unwrap();
        assert_eq!(setup.open().state(), State::SignedOut);
        assert_eq!(setup.secrets.get(LOGIN).unwrap(), None);
    }

    #[test]
    fn no_internet_and_server_trouble_never_end_a_login() {
        let setup = Setup::new(3600);
        setup.open().sign_in("a@b.c", "right").unwrap();
        let auth = setup.open();
        for status in [500, 503, 429] {
            lock(&setup.fake).status = Some(status);
            assert_eq!(auth.token(), Err(Error::Offline), "{status}");
            assert!(matches!(
                auth.state(),
                State::SignedIn {
                    needs_password: false,
                    ..
                }
            ));
        }
        lock(&setup.fake).status = None;
        assert_eq!(auth.token().unwrap(), "token2");
    }

    #[test]
    fn an_expired_login_asks_for_the_password_and_keeps_the_person() {
        let setup = Setup::new(3600);
        setup.open().sign_in("a@b.c", "right").unwrap();
        lock(&setup.fake).login = 50;
        let auth = setup.open();
        assert_eq!(auth.token(), Err(Error::Expired));
        assert!(matches!(
            auth.state(),
            State::SignedIn {
                needs_password: true,
                ..
            }
        ));
        assert_eq!(auth.sign_in_again("wrong"), Err(Error::WrongPassword));
        assert!(auth.user().is_some());
        auth.sign_in_again("right").unwrap();
        assert!(matches!(
            auth.state(),
            State::SignedIn {
                needs_password: false,
                ..
            }
        ));
    }

    #[test]
    fn many_requests_at_once_renew_the_login_once() {
        let setup = Setup::new(3600);
        setup.open().sign_in("a@b.c", "right").unwrap();
        let auth = setup.open();
        std::thread::scope(|scope| {
            for _ in 0..8 {
                scope.spawn(|| assert_eq!(auth.token().unwrap(), "token2"));
            }
        });
        assert_eq!(lock(&setup.fake).renewals, 1);
    }

    #[test]
    fn says_why_signing_in_or_up_failed() {
        let setup = Setup::new(3600);
        let auth = setup.open();
        assert_eq!(auth.sign_in("a@b.c", "no"), Err(Error::WrongPassword));
        assert_eq!(auth.sign_in("a@b.c", "new"), Err(Error::EmailNotConfirmed));
        assert_eq!(auth.sign_up("N", "new@b.c", "p"), Ok(SignUp::ConfirmEmail));
        assert_eq!(
            auth.sign_up("N", "taken@b.c", "p"),
            Err(Error::AlreadyRegistered)
        );
        assert_eq!(
            auth.sign_up("N", "other@b.c", "p"),
            Err(Error::Refused("Password is too short".into()))
        );
        assert_eq!(auth.state(), State::SignedOut);
    }

    #[test]
    fn passwords_are_never_saved() {
        let setup = Setup::new(3600);
        setup.open().sign_in("a@b.c", "right").unwrap();
        let saved = Settings::new(&setup.store).all("").unwrap();
        let saved = format!("{saved:?}");
        assert!(saved.contains("a@b.c"));
        assert!(!saved.contains("right") && !saved.contains("login1") && !saved.contains("token1"));
    }
}
