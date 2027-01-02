//! The PIN of a viewer profile.
//!
//! The server checks it, and gives a pass that lets this PC read and write what
//! the profile saved there. Without the internet, a PIN that was right on this
//! PC before still opens what is saved here.

use std::{
    collections::{HashMap, HashSet},
    sync::{Mutex, MutexGuard, PoisonError},
    time::Duration,
};

use base::{settings::Settings, store::Store};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{
    cloud::{self, Cloud},
    pin::{self, Check, Pins},
    secrets::Secrets,
};

#[derive(Debug, PartialEq, Eq)]
pub enum Error {
    SignedOut,
    /// The account's password is needed again.
    Expired,
    Offline,
    /// Offline, and this PC never saw this PIN. Connect once to unlock.
    NotKnownHere,
    WrongPin,
    /// A new PIN needs 4 or 6 digits.
    InvalidPin,
    /// Too many tries.
    Wait(Duration),
    /// A profile has to be unlocked first.
    Locked,
    ProfileGone,
    AccountChanged,
    Refused(String),
    Storage(String),
}

pub type Result<T> = std::result::Result<T, Error>;

impl From<cloud::Error> for Error {
    fn from(error: cloud::Error) -> Self {
        match error {
            cloud::Error::SignedOut => Self::SignedOut,
            cloud::Error::Offline => Self::Offline,
            cloud::Error::Expired => Self::Expired,
            cloud::Error::Locked => Self::Locked,
            cloud::Error::AccountChanged => Self::AccountChanged,
            cloud::Error::Refused { code, .. } => Self::Refused(code),
        }
    }
}

fn storage(error: impl std::fmt::Display) -> Error {
    Error::Storage(error.to_string())
}

/// What the server said last about a profile.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Status {
    locked: bool,
    /// Another one for every new PIN.
    version: Option<i64>,
}

impl Status {
    fn from_answer(answer: &Value) -> Result<Self> {
        let status = answer["locked"].as_bool().map(|locked| Self {
            locked,
            version: answer["version"].as_i64(),
        });
        status
            .filter(|status| !status.locked || status.version.is_some())
            .ok_or_else(|| Error::Refused("invalid_response".into()))
    }
}

/// The recovery code opens the profile when the PIN is forgotten. Show it once.
#[derive(Debug, PartialEq, Eq)]
pub struct Recovery(pub String);

pub struct Locks<'a> {
    store: &'a Store,
    cloud: &'a Cloud<'a>,
    pins: Pins<'a>,
    /// Opened without the internet since the app started, with the version.
    opened: Mutex<HashMap<(String, String), i64>>,
}

impl<'a> Locks<'a> {
    pub fn new(store: &'a Store, secrets: &'a dyn Secrets, cloud: &'a Cloud<'a>) -> Self {
        Self {
            store,
            cloud,
            pins: Pins::new(secrets),
            opened: Mutex::default(),
        }
    }

    fn owner(&self) -> Result<String> {
        self.cloud.user_id().ok_or(Error::SignedOut)
    }

    fn opened(&self) -> MutexGuard<'_, HashMap<(String, String), i64>> {
        self.opened.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn key(owner: &str, profile: &str) -> String {
        format!("locks.{owner}.{profile}")
    }

    fn known(&self, owner: &str, profile: &str) -> Option<Status> {
        Settings::new(self.store).get(&Self::key(owner, profile))
    }

    /// Keeps the newest status, and drops what belonged to an older PIN.
    fn keep(&self, owner: &str, profile: &str, status: Status) -> Result<()> {
        if self.known(owner, profile) != Some(status) {
            self.close(owner, profile);
            Settings::new(self.store)
                .set(&Self::key(owner, profile), &status)
                .map_err(storage)?;
        }
        if !status.locked {
            self.close(owner, profile);
            self.pins.forget(owner, profile).map_err(storage)?;
        }
        Ok(())
    }

    fn close(&self, owner: &str, profile: &str) {
        self.cloud.forbid(owner, profile);
        self.opened().remove(&(owner.into(), profile.into()));
    }

    fn ask(&self, action: &str, profile: Option<&str>, more: &[(&str, &str)]) -> Result<Value> {
        let mut arguments = json!({
            "p_action": action, "p_profile_id": profile,
            "p_pin": null, "p_new_pin": null, "p_secret": null,
        });
        for (name, value) in more {
            arguments[*name] = (*value).into();
        }
        let answer = self.cloud.call("profile_lock", &arguments)?;
        if answer["ok"] == true {
            return Ok(answer);
        }
        let wait = answer["retry_after"].as_u64().unwrap_or(60);
        Err(
            match answer["error"].as_str().unwrap_or("invalid_response") {
                "verification_failed" => Error::WrongPin,
                "invalid_pin" => Error::InvalidPin,
                "rate_limited" => Error::Wait(Duration::from_secs(wait)),
                "sign_in_required" => Error::Expired,
                "profile_not_found" => Error::ProfileGone,
                code => Error::Refused(code.into()),
            },
        )
    }

    /// Whether to ask for a PIN. Unknown is an error, never a "no".
    pub fn is_locked(&self, profile: &str) -> Result<bool> {
        let Ok(owner) = self.owner() else {
            return Ok(false);
        };
        match self.ask("status", Some(profile), &[]) {
            Ok(answer) => {
                let status = Status::from_answer(&answer)?;
                self.keep(&owner, profile, status)?;
                Ok(status.locked)
            }
            Err(Error::Offline) => self
                .known(&owner, profile)
                .map(|status| status.locked)
                .ok_or(Error::NotKnownHere),
            Err(error) => Err(error),
        }
    }

    /// The profiles that show a lock. Only for the picture of it: use
    /// [`Self::is_locked`] before opening one.
    pub fn badges(&self, profiles: &[&str]) -> HashSet<String> {
        let Ok(owner) = self.owner() else {
            return HashSet::new();
        };
        if let Ok(answer) = self.ask("status", None, &[]) {
            for about in answer["profiles"].as_array().into_iter().flatten() {
                if let (Some(profile), Ok(status)) =
                    (about["profile_id"].as_str(), Status::from_answer(about))
                {
                    let _ = self.keep(&owner, profile, status);
                }
            }
        }
        profiles
            .iter()
            .filter(|profile| {
                self.known(&owner, profile)
                    .is_some_and(|status| status.locked)
            })
            .map(|profile| (*profile).to_owned())
            .collect()
    }

    /// Whether the PIN was given since the app started.
    pub fn is_open(&self, profile: &str) -> bool {
        let Ok(owner) = self.owner() else {
            return true;
        };
        let Some(status) = self.known(&owner, profile) else {
            return false;
        };
        let offline = self.opened().get(&(owner.clone(), profile.into())).copied();
        !status.locked
            || self.cloud.is_allowed(&owner, profile)
            || (offline.is_some() && offline == status.version)
    }

    /// How many digits to ask for, if this PC knows it.
    pub fn digits(&self, profile: &str) -> Option<usize> {
        let owner = self.owner().ok()?;
        let version = self.known(&owner, profile)?.version?;
        self.pins.length(&owner, profile, version)
    }

    /// Ask for the PIN again next time.
    pub fn lock(&self, profile: &str) {
        if let Ok(owner) = self.owner() {
            self.close(&owner, profile);
        }
    }

    pub fn unlock(&self, profile: &str, pin: &str) -> Result<()> {
        let owner = self.owner()?;
        match self.ask("unlock", Some(profile), &[("p_pin", pin)]) {
            Ok(answer) if answer["locked"] == false => {
                // Taken away on another device.
                self.keep(&owner, profile, Status::from_answer(&answer)?)
            }
            Ok(answer) => self.accept(&owner, profile, pin, &answer),
            // Only without an answer. A "no" of the server always counts.
            Err(Error::Offline) => self.unlock_offline(&owner, profile, pin),
            Err(error) => Err(error),
        }
    }

    fn unlock_offline(&self, owner: &str, profile: &str, pin: &str) -> Result<()> {
        let known = self.known(owner, profile);
        let version = known
            .filter(|status| status.locked)
            .and_then(|status| status.version)
            .ok_or(Error::NotKnownHere)?;
        let check = self.pins.check(owner, profile, pin, version);
        match check.map_err(storage)? {
            Check::Right => {}
            Check::Wrong { .. } => return Err(Error::WrongPin),
            Check::Wait(time) => return Err(Error::Wait(time)),
            Check::Unknown => return Err(Error::NotKnownHere),
        }
        // Checking takes a moment: the account or the PIN may be another now.
        if self.cloud.user_id().as_deref() != Some(owner) || self.known(owner, profile) != known {
            return Err(Error::AccountChanged);
        }
        self.opened()
            .insert((owner.into(), profile.into()), version);
        Ok(())
    }

    fn accept(&self, owner: &str, profile: &str, pin: &str, answer: &Value) -> Result<()> {
        let status = Status::from_answer(answer)?;
        let pass = answer["grant_token"].as_str().filter(|pass| {
            pass.len() == 64
                && pass
                    .bytes()
                    .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
        });
        let (Some(pass), Some(version)) = (pass, status.version) else {
            return Err(Error::Refused("invalid_response".into()));
        };
        self.keep(owner, profile, status)?;
        self.cloud.allow(owner, profile, pass);
        // Without it, only opening the profile offline doesn't work.
        let _ = self.pins.save(owner, profile, pin, version);
        Ok(())
    }

    /// Sets the first PIN, or another one with the `current` one.
    pub fn set(&self, profile: &str, new: &str, current: Option<&str>) -> Result<Recovery> {
        let mut more = vec![("p_new_pin", new)];
        more.extend(current.map(|current| ("p_pin", current)));
        self.change("set", profile, new, &more)
    }

    /// Sets a new PIN with the recovery code of the old one.
    pub fn recover(&self, profile: &str, code: &str, new: &str) -> Result<Recovery> {
        let code = code.trim().to_lowercase();
        let more = [("p_new_pin", new), ("p_secret", code.as_str())];
        self.change("recover", profile, new, &more)
    }

    fn change(
        &self,
        action: &str,
        profile: &str,
        new: &str,
        more: &[(&str, &str)],
    ) -> Result<Recovery> {
        if !pin::is_valid(new) {
            return Err(Error::InvalidPin);
        }
        let owner = self.owner()?;
        let answer = self.ask(action, Some(profile), more)?;
        self.accept(&owner, profile, new, &answer)?;
        let code = answer["recovery_code"].as_str().unwrap_or_default();
        Ok(Recovery(code.into()))
    }

    pub fn remove(&self, profile: &str, pin: &str) -> Result<()> {
        let owner = self.owner()?;
        self.ask("remove", Some(profile), &[("p_pin", pin)])?;
        let open = Status {
            locked: false,
            version: None,
        };
        self.keep(&owner, profile, open)
    }

    /// A full backup holds every profile, so every locked one has to be opened
    /// first. Needs the server: an old status could be wrong by now.
    pub fn check_backup(&self) -> Result<()> {
        match self.ask("backup_access", None, &[]) {
            Err(Error::SignedOut) => Ok(()),
            answer => answer.map(drop),
        }
    }

    /// After the profile was deleted.
    pub fn forget(&self, owner: &str, profile: &str) -> Result<()> {
        self.close(owner, profile);
        self.pins.forget(owner, profile).map_err(storage)?;
        Settings::new(self.store)
            .remove(&Self::key(owner, profile))
            .map_err(storage)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use base::http::Http;

    use super::*;
    use crate::{
        cloud::fake::{Person, serve},
        secrets::SecretFile,
    };

    /// Plays the server's `profile_lock` for the profile "kid".
    #[derive(Default)]
    struct Fake {
        pin: Option<String>,
        version: i64,
        offline: bool,
        refuse: Option<&'static str>,
        asked: u32,
    }

    impl Fake {
        fn answer(&mut self, body: &Value) -> (u16, Value) {
            self.asked += 1;
            if self.offline {
                return (503, json!({}));
            }
            if let Some(code) = self.refuse {
                return (401, json!({ "code": code }));
            }
            let text = |name: &str| body[name].as_str().map(str::to_owned);
            let no = |error: &str| (200, json!({ "ok": false, "error": error }));
            let right = self.pin == text("p_pin");
            match body["p_action"].as_str().unwrap() {
                "status" if body["p_profile_id"].is_null() => (
                    200,
                    json!({ "ok": true, "profiles": [
                        { "profile_id": "default", "locked": false, "version": null },
                        { "profile_id": "kid", "locked": self.pin.is_some(), "version": self.version },
                    ] }),
                ),
                "status" => (
                    200,
                    json!({ "ok": true, "locked": self.pin.is_some(), "version": self.version }),
                ),
                "unlock" if self.pin.is_none() => (200, json!({ "ok": true, "locked": false })),
                "set" if self.pin.is_some() && !right => no("verification_failed"),
                "recover" if text("p_secret").as_deref() != Some("code1") => {
                    no("verification_failed")
                }
                "unlock" | "remove" if !right => no("verification_failed"),
                "remove" => {
                    self.pin = None;
                    (200, json!({ "ok": true, "locked": false }))
                }
                "backup_access" => (403, json!({ "code": "PT403" })),
                action => {
                    let mut answer =
                        json!({ "ok": true, "locked": true, "grant_token": "a".repeat(64) });
                    if action != "unlock" {
                        self.pin = text("p_new_pin");
                        self.version += 1;
                        answer["recovery_code"] = format!("code{}", self.version).into();
                    }
                    answer["version"] = self.version.into();
                    (200, answer)
                }
            }
        }
    }

    struct Setup {
        fake: Arc<Mutex<Fake>>,
        store: Store,
        secrets: SecretFile,
        http: Http,
        person: Person,
        url: String,
        _folder: tempfile::TempDir,
    }

    impl Setup {
        fn new() -> Self {
            let fake = Arc::new(Mutex::new(Fake {
                pin: Some("1234".into()),
                version: 7,
                ..Default::default()
            }));
            let shared = fake.clone();
            let folder = tempfile::tempdir().unwrap();
            Self {
                fake,
                store: Store::in_memory().unwrap(),
                secrets: SecretFile::new(folder.path().join("secrets")),
                http: Http::new("test"),
                person: Person::new("me"),
                url: serve(move |_, _, body| shared.lock().unwrap().answer(body)),
                _folder: folder,
            }
        }

        /// A new one is the same as starting the app again.
        fn with<T>(&self, test: impl FnOnce(&Locks<'_>, &Cloud<'_>) -> T) -> T {
            let cloud = Cloud::new(&self.http, &self.person, &self.url);
            test(&Locks::new(&self.store, &self.secrets, &cloud), &cloud)
        }

        fn fake(&self) -> MutexGuard<'_, Fake> {
            self.fake.lock().unwrap()
        }
    }

    #[test]
    fn the_right_pin_opens_it_online_and_later_offline() {
        let setup = Setup::new();
        setup.with(|locks, cloud| {
            assert_eq!(locks.is_locked("kid"), Ok(true));
            assert!(!locks.is_open("kid"));
            assert_eq!(locks.unlock("kid", "0000"), Err(Error::WrongPin));
            assert_eq!(locks.unlock("kid", "1234"), Ok(()));
            assert!(locks.is_open("kid") && cloud.is_allowed("me", "kid"));
            assert_eq!(locks.digits("kid"), Some(4));
            locks.lock("kid");
            assert!(!locks.is_open("kid"));
        });
        setup.fake().offline = true;
        setup.with(|locks, cloud| {
            assert!(!locks.is_open("kid"), "closed again after a restart");
            assert_eq!(locks.is_locked("kid"), Ok(true));
            assert_eq!(locks.unlock("kid", "0000"), Err(Error::WrongPin));
            assert_eq!(locks.unlock("kid", "1234"), Ok(()));
            assert!(locks.is_open("kid"));
            // The server never heard of it, so there is no pass for its data.
            assert!(!cloud.is_allowed("me", "kid"));
        });
    }

    #[test]
    fn offline_tries_stay_limited_after_a_restart() {
        let setup = Setup::new();
        setup.with(|locks, _| locks.unlock("kid", "1234").unwrap());
        setup.fake().offline = true;
        for _ in 0..4 {
            let answer = setup.with(|locks, _| locks.unlock("kid", "0000"));
            assert_eq!(answer, Err(Error::WrongPin));
        }
        setup.with(|locks, _| {
            assert!(matches!(locks.unlock("kid", "0000"), Err(Error::Wait(_))));
            assert!(matches!(locks.unlock("kid", "1234"), Err(Error::Wait(_))));
        });
    }

    #[test]
    fn unknown_is_never_open() {
        let setup = Setup::new();
        setup.fake().offline = true;
        setup.with(|locks, _| {
            assert_eq!(locks.is_locked("kid"), Err(Error::NotKnownHere));
            assert!(!locks.is_open("kid"));
            assert_eq!(locks.unlock("kid", "1234"), Err(Error::NotKnownHere));
        });
        setup.fake().offline = false;
        setup.with(|locks, _| locks.unlock("kid", "1234").unwrap());
        // Another account on this PC has its own PINs.
        setup.person.change(Some("you"));
        setup.fake().offline = true;
        setup.with(|locks, _| {
            assert!(!locks.is_open("kid"));
            assert_eq!(locks.unlock("kid", "1234"), Err(Error::NotKnownHere));
        });
        // A guest has no locks, and no data of an account either.
        setup.person.change(None);
        setup.with(|locks, _| assert_eq!(locks.is_locked("default"), Ok(false)));
    }

    #[test]
    fn a_no_of_the_server_never_falls_back_to_the_saved_pin() {
        let setup = Setup::new();
        setup.with(|locks, _| locks.unlock("kid", "1234").unwrap());
        setup.fake().refuse = Some("PGRST301");
        setup.with(|locks, _| {
            assert_eq!(locks.unlock("kid", "1234"), Err(Error::Expired));
            assert!(!locks.is_open("kid"));
        });
    }

    #[test]
    fn a_pin_changed_on_another_device_closes_it_here() {
        let setup = Setup::new();
        setup.with(|locks, cloud| {
            locks.unlock("kid", "1234").unwrap();
            {
                let mut fake = setup.fake();
                fake.pin = Some("567890".into());
                fake.version += 1;
            }
            let all = ["default", "kid"];
            assert_eq!(locks.badges(&all), HashSet::from(["kid".to_owned()]));
            assert!(!locks.is_open("kid") && !cloud.is_allowed("me", "kid"));
            setup.fake().offline = true;
            assert_eq!(locks.badges(&all).len(), 1);
            assert_eq!(locks.unlock("kid", "1234"), Err(Error::NotKnownHere));
            // Taken away there: open here as well.
            {
                let mut fake = setup.fake();
                fake.offline = false;
                fake.pin = None;
            }
            assert_eq!(locks.unlock("kid", "1234"), Ok(()));
            assert!(locks.is_open("kid"));
            assert!(locks.badges(&all).is_empty());
        });
    }

    #[test]
    fn sets_changes_recovers_and_removes_a_pin() {
        let setup = Setup::new();
        setup.fake().pin = None;
        setup.fake().version = 0;
        setup.with(|locks, _| {
            assert_eq!(locks.set("kid", "12345", None), Err(Error::InvalidPin));
            assert_eq!(locks.set("kid", "1111", None), Ok(Recovery("code1".into())));
            assert!(locks.is_open("kid"));
            assert_eq!(locks.set("kid", "2222", Some("9999")), Err(Error::WrongPin));
            assert_eq!(locks.recover("kid", "nope", "2222"), Err(Error::WrongPin));
            assert_eq!(
                locks.recover("kid", " CODE1 ", "222222"),
                Ok(Recovery("code2".into()))
            );
            assert_eq!(locks.digits("kid"), Some(6));
            assert_eq!(locks.check_backup(), Err(Error::Locked));
            assert_eq!(locks.remove("kid", "0000"), Err(Error::WrongPin));
            locks.remove("kid", "222222").unwrap();
            assert_eq!(locks.is_locked("kid"), Ok(false));
            locks.forget("me", "kid").unwrap();
            assert!(!locks.is_open("kid"));
        });
    }
}
