//! Which server to sign in to. The addresses are fixed, and only the public key
//! can be replaced from afar, so that it can change without an app update.

use base::{http::Http, settings::Settings};
use base64::{Engine, prelude::BASE64_URL_SAFE_NO_PAD};
use serde::{Deserialize, Serialize};

pub const AUTH: &str = "https://sb.zangetsu.online";
pub const SYNC: &str = "https://sync.zangetsu.online";
/// Made to be public: it only says "this is the app", and the server checks
/// the person's own login for everything else.
const PUBLIC_KEY: &str = "eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9.eyJyb2xlIjoiYW5vbiIsImlzcyI6InN1cGFiYXNlIiwiaWF0IjoxNzk0ODIwNzM3LCJleHAiOjIxMTAxODA3Mzd9.S8o9Tc1kJ3P2Af7rWDrjI6XghG21J7y_XINgB9iAg3w";
const SAVED: &str = "auth.route";

#[derive(Clone, Debug, PartialEq)]
pub struct Server {
    pub auth: String,
    pub sync: String,
    pub public_key: String,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Route {
    schema: u32,
    generation: u64,
    authority: String,
    anon_key: String,
}

impl Route {
    fn read(text: &[u8]) -> Option<Self> {
        let route: Self = serde_json::from_slice(text).ok()?;
        let fits = route.schema == 1
            && route.generation > 0
            && route.authority == "vps"
            && is_public(&route.anon_key);
        fits.then_some(route)
    }
}

/// Never use a key with more rights, even if the server sent one by mistake.
fn is_public(key: &str) -> bool {
    if key.len() > 8192 || key.contains(char::is_whitespace) {
        return false;
    }
    if key.starts_with("sb_publishable_") {
        return key.len() > 20;
    }
    let mut parts = key.split('.');
    let (Some(_), Some(about), Some(_), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return false;
    };
    BASE64_URL_SAFE_NO_PAD
        .decode(about.trim_end_matches('='))
        .ok()
        .and_then(|about| serde_json::from_slice::<serde_json::Value>(&about).ok())
        .is_some_and(|about| about["role"] == "anon")
}

impl Server {
    /// The newest key this PC knows. Doesn't need the internet.
    pub fn known(settings: Settings<'_>) -> Self {
        let saved = settings
            .get::<String>(SAVED)
            .and_then(|saved| Route::read(saved.as_bytes()));
        Self {
            auth: AUTH.into(),
            sync: SYNC.into(),
            public_key: saved.map_or_else(|| PUBLIC_KEY.into(), |route| route.anon_key),
        }
    }

    /// Asks for a newer key, and keeps it for the next start.
    pub fn refresh(&self, http: &Http, settings: Settings<'_>) {
        let url = format!("{}/auth-routing/v1.json", self.sync);
        let newest = settings
            .get::<String>(SAVED)
            .and_then(|saved| Route::read(saved.as_bytes()))
            .map_or(0, |route| route.generation);
        if let Ok(answer) = http.get(&url, &[])
            && let Some(route) = Route::read(&answer)
            && route.generation > newest
            && let Ok(text) = serde_json::to_string(&route)
        {
            let _ = settings.set(SAVED, &text);
        }
    }
}

#[cfg(test)]
mod tests {
    use base::store::Store;
    use serde_json::json;

    use super::*;

    fn key(role: &str) -> String {
        let about = BASE64_URL_SAFE_NO_PAD.encode(json!({ "role": role }).to_string());
        format!("a.{about}.c")
    }

    #[test]
    fn takes_public_keys_only() {
        assert!(is_public(PUBLIC_KEY));
        assert!(is_public(&key("anon")));
        for wrong in [
            &key("service_role"),
            "a.b",
            "",
            "sb_secret_0123456789abcdef",
        ] {
            assert!(!is_public(wrong), "{wrong}");
        }
    }

    #[test]
    fn a_wrong_or_foreign_route_is_ignored() {
        let store = Store::in_memory().unwrap();
        let settings = Settings::new(&store);
        let route = |authority: &str, key: &str| json!({ "schema": 1, "generation": 3, "authority": authority, "anonKey": key });
        for wrong in [
            route("cloud", &key("anon")),
            route("vps", &key("service_role")),
            json!({ "schema": 1, "generation": 3, "authority": "vps", "anonKey": key("anon"), "url": "https://evil" }),
        ] {
            settings.set(SAVED, &wrong.to_string()).unwrap();
            assert_eq!(Server::known(settings).public_key, PUBLIC_KEY);
        }
        let good = route("vps", &key("anon"));
        settings.set(SAVED, &good.to_string()).unwrap();
        let server = Server::known(settings);
        assert_eq!(
            (server.public_key, server.auth.as_str()),
            (key("anon"), AUTH)
        );
    }
}
