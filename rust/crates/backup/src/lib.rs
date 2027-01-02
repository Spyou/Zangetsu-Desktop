//! Backups (task 13): the same file as the mobile app and the Flutter app
//! write, so that people can move between all of them.
//!
//! Restoring only ever adds, and never replaces something newer. What this
//! version doesn't use yet is kept as it came, and goes into the next backup.

use std::collections::BTreeSet;

use account::{locks, profiles::Profiles};
use base::{
    settings::Settings,
    store::{self, Store},
};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

pub mod cipher;
pub mod cloud;
pub mod files;
pub mod library_part;
pub mod settings_part;

const APP: &str = "zangetsu";
const VERSION: i64 = 1;
/// The look of the app. Phones don't read it, so they keep their own.
const LOOK: &str = "windowsAppearance";

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Part {
    Sources,
    Library,
    Settings,
    Notifications,
}

impl Part {
    pub const ALL: [Self; 4] = [
        Self::Sources,
        Self::Library,
        Self::Settings,
        Self::Notifications,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Sources => "sources",
            Self::Library => "library",
            Self::Settings => "settings",
            Self::Notifications => "notifications",
        }
    }
}

#[derive(Debug)]
pub enum Error {
    /// Not JSON, or a file of something else.
    NotABackup,
    /// Made by a newer version of the app.
    TooNew,
    /// A locked profile has to be unlocked first.
    Lock(locks::Error),
    Password,
    Store(store::Error),
    File(std::io::Error),
    Cloud(account::cloud::Error),
}

pub type Result<T> = std::result::Result<T, Error>;

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotABackup => f.write_str("This isn't a Zangetsu backup"),
            Self::TooNew => f.write_str("This backup is from a newer version of Zangetsu"),
            Self::Lock(error) => write!(f, "Unlock every profile first: {error:?}"),
            Self::Password => f.write_str("Wrong password, or the backup is damaged"),
            Self::Store(error) => error.fmt(f),
            Self::File(error) => error.fmt(f),
            Self::Cloud(error) => error.fmt(f),
        }
    }
}

impl std::error::Error for Error {}

impl From<store::Error> for Error {
    fn from(error: store::Error) -> Self {
        Self::Store(error)
    }
}

impl From<std::io::Error> for Error {
    fn from(error: std::io::Error) -> Self {
        Self::File(error)
    }
}

impl From<account::cloud::Error> for Error {
    fn from(error: account::cloud::Error) -> Self {
        Self::Cloud(error)
    }
}

/// A backup that was read or made.
#[derive(Clone, Debug, PartialEq)]
pub struct Backup(Value);

/// What the person sees before restoring.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Counts {
    pub sources: usize,
    pub repos: usize,
    pub list: usize,
    pub history: usize,
    pub reading: usize,
    pub categories: usize,
    pub positions: usize,
    pub settings: usize,
    pub matches: usize,
    pub followed: usize,
    pub notifications: usize,
}

pub(crate) fn len(value: &Value) -> usize {
    match value {
        Value::Array(values) => values.len(),
        Value::Object(values) => values.len(),
        _ => 0,
    }
}

impl Backup {
    pub fn read(text: &[u8]) -> Result<Self> {
        // Some editors put this mark at the start of a file.
        let text = text.strip_prefix(b"\xef\xbb\xbf").unwrap_or(text);
        let value: Value = serde_json::from_slice(text).map_err(|_| Error::NotABackup)?;
        if value["app"] != APP || !value["bundles"].is_object() {
            return Err(Error::NotABackup);
        }
        if value["version"].as_f64().unwrap_or(0.0) > VERSION as f64 {
            return Err(Error::TooNew);
        }
        Ok(Self(value))
    }

    pub fn text(&self) -> String {
        self.0.to_string()
    }

    /// When it was made, as RFC 3339.
    pub fn created(&self) -> Option<&str> {
        self.0["createdAt"].as_str()
    }

    /// "windows", "mac" or "linux". Phones don't say.
    pub fn device(&self) -> Option<&str> {
        self.0["device"].as_str()
    }

    pub fn part(&self, part: Part) -> &Value {
        &self.0["bundles"][part.name()]
    }

    /// What the person can choose.
    pub fn parts(&self) -> BTreeSet<Part> {
        let parts = Part::ALL.into_iter();
        parts.filter(|part| self.part(*part).is_object()).collect()
    }

    pub fn counts(&self) -> Counts {
        let sources = self.part(Part::Sources);
        let library = self.part(Part::Library);
        let settings = self.part(Part::Settings);
        let sum = |part: &Value, names: &[&str]| -> usize {
            names.iter().map(|name| len(&part[*name])).sum()
        };
        let categories = library["listCategories"].as_object();
        let matches = settings[settings_part::MATCHES].as_object();
        Counts {
            sources: sum(
                sources,
                &[
                    "providers",
                    "csPlugins",
                    "aniyomiPkgs",
                    "mihonPkgs",
                    "lnreaderPkgs",
                    "mangayomiSourceKeys",
                ],
            ),
            repos: sum(
                sources,
                &[
                    "jsRepoUrls",
                    "csRepoUrls",
                    "aniyomiRepoUrls",
                    "mihonRepoUrls",
                    "lnreaderRepoUrls",
                    "mangayomiRepoUrls",
                ],
            ),
            list: sum(library, &["myList", "profileMyList"]),
            history: sum(library, &["history", "profileHistory"]),
            reading: len(&library["readHistory"]),
            categories: categories.map_or(0, |rows| {
                rows.iter()
                    .filter(|(key, _)| key.ends_with(library_part::CATEGORIES))
                    .map(|(_, value)| len(value))
                    .sum()
            }),
            positions: len(&library["resumePositions"]),
            settings: len(settings) + len(&self.0[LOOK]) - usize::from(matches.is_some()),
            matches: matches.map_or(0, |rows| {
                rows.keys().filter(|key| !key.starts_with("label:")).count()
            }),
            followed: len(&self.part(Part::Notifications)["subscriptions"]),
            notifications: len(&self.part(Part::Notifications)["notifications"]),
        }
    }
}

/// Everything a backup is made of and restored to. The caller has to check the
/// PINs with [`account::locks::Locks::check_backup`] before both.
pub struct Backups<'a> {
    pub store: std::sync::Arc<Store>,
    pub profiles: &'a Profiles<'a>,
}

impl Backups<'_> {
    /// `sources` is what `All::backup` of the sources gives.
    pub fn make(&self, parts: &BTreeSet<Part>, sources: &Value) -> Result<Backup> {
        let owner = self.profiles.owner();
        let mut bundles = Map::new();
        let mut look = Value::Null;
        for part in parts {
            let value = match part {
                Part::Library => library_part::make(&self.store, &owner)?,
                Part::Settings => {
                    let (settings, own_look) = settings_part::make(&self.store, self.profiles)?;
                    look = own_look;
                    settings
                }
                Part::Sources => {
                    let mut value = self.kept(&owner, part.name());
                    if sources.is_object() {
                        join(&mut value, sources);
                    }
                    value
                }
                Part::Notifications => self.kept(&owner, part.name()),
            };
            bundles.insert(part.name().into(), value);
        }
        let mut backup = json!({
            "app": APP,
            "version": VERSION,
            "createdAt": jiff::Timestamp::now().to_string(),
            "device": if cfg!(windows) { "windows" } else if cfg!(target_os = "macos") { "mac" } else { "linux" },
            "bundles": bundles,
        });
        if len(&look) > 0 {
            backup[LOOK] = look;
        }
        Ok(Backup(backup))
    }

    /// `look` also takes the colours, fonts and rows of a computer's backup.
    pub fn restore(&self, backup: &Backup, parts: &BTreeSet<Part>, look: bool) -> Result<()> {
        let owner = self.profiles.owner();
        for part in parts {
            let value = backup.part(*part);
            if !value.is_object() {
                continue;
            }
            match part {
                Part::Library => library_part::restore(&self.store, &owner, value)?,
                Part::Settings => {
                    settings_part::restore(
                        &self.store,
                        self.profiles,
                        value,
                        &backup.0[LOOK],
                        look,
                    )?;
                }
                Part::Sources | Part::Notifications => {
                    let mut kept = self.kept(&owner, part.name());
                    join(&mut kept, value);
                    Settings::new(&self.store).set(&kept_key(&owner, part.name()), &kept)?;
                }
            }
        }
        Ok(())
    }

    /// What was restored for a part of the app that can't use it yet.
    fn kept(&self, owner: &str, name: &str) -> Value {
        Settings::new(&self.store)
            .get(&kept_key(owner, name))
            .unwrap_or_else(|| json!({}))
    }

    /// The sources of restored backups that aren't installed yet, for
    /// `All::restore` of the sources.
    pub fn waiting_sources(&self) -> Value {
        self.kept(&self.profiles.owner(), Part::Sources.name())
    }

    /// Call it when they are installed, or the person doesn't want them.
    pub fn sources_done(&self) -> Result<()> {
        let mut waiting = self.waiting_sources();
        if let Some(waiting) = waiting.as_object_mut() {
            // Novel plugins come with task 23.
            waiting.retain(|name, _| name.starts_with("lnreader"));
        }
        let key = kept_key(&self.profiles.owner(), Part::Sources.name());
        Ok(Settings::new(&self.store).set(&key, &waiting)?)
    }
}

pub(crate) fn kept_key(owner: &str, name: &str) -> String {
    format!("kept.{owner}.{name}")
}

/// Adds what is missing, and changes nothing that is there.
pub(crate) fn join(old: &mut Value, new: &Value) {
    match (old, new) {
        (Value::Object(old), Value::Object(new)) => {
            for (key, value) in new {
                match old.get_mut(key) {
                    Some(old) => join(old, value),
                    None => drop(old.insert(key.clone(), value.clone())),
                }
            }
        }
        (Value::Array(old), Value::Array(new)) => {
            for value in new {
                if !old.contains(value) {
                    old.push(value.clone());
                }
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests;
