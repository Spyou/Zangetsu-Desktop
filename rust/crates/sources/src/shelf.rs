//! What is installed, and which profile has it.
//!
//! A file is on the PC once. Each profile has its own list, or uses the one of
//! the main profile and then can't change it.

use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

use base::{
    settings::Settings,
    store::{
        Store,
        rusqlite::{self, OptionalExtension, Row, params},
    },
};
use ring::digest;
use serde::{Serialize, de::DeserializeOwned};

use crate::{Error, Result};

pub const MAIN: &str = "default";
/// The engines only take files with the right ending.
const ENDINGS: [(&str, &str); 3] = [("cloudstream", "cs3"), ("aniyomi", "apk"), ("mihon", "apk")];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    Zangetsu,
    Nuvio,
    Stremio,
    Mangayomi,
    CloudStream,
    Aniyomi,
    Mihon,
    LnReader,
}

impl Kind {
    pub fn name(self) -> &'static str {
        match self {
            Self::Zangetsu => "zangetsu",
            Self::Nuvio => "nuvio",
            Self::Stremio => "stremio",
            Self::Mangayomi => "mangayomi",
            Self::CloudStream => "cloudstream",
            Self::Aniyomi => "aniyomi",
            Self::Mihon => "mihon",
            Self::LnReader => "lnreader",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Repo<T> {
    pub url: String,
    /// The person's own name for it.
    pub own_name: Option<String>,
    /// Milliseconds since 1970.
    pub fetched: i64,
    pub data: T,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Installed<T> {
    pub repo: String,
    pub id: String,
    pub on: bool,
    pub data: T,
}

pub(crate) struct User {
    pub who: String,
    pub repo: String,
    pub id: String,
    pub on: bool,
}

#[derive(Clone)]
pub struct Shelf {
    store: Arc<Store>,
    folder: PathBuf,
}

fn json<T: DeserializeOwned>(row: &Row<'_>, column: &str) -> rusqlite::Result<Option<T>> {
    // Written by another version, perhaps: then it is left out.
    Ok(serde_json::from_str(&row.get::<_, String>(column)?).ok())
}

fn text(value: &impl Serialize) -> rusqlite::Result<String> {
    serde_json::to_string(value)
        .map_err(|error| rusqlite::Error::ToSqlConversionFailure(error.into()))
}

fn shared_key(profile: &str) -> String {
    format!("sources.shared.{profile}")
}

/// A name for a file that any id and link fit into.
pub(crate) fn hash(text: &str) -> String {
    let hash = digest::digest(&digest::SHA256, text.as_bytes());
    hash.as_ref()[..16]
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

impl Shelf {
    /// `folder` holds the files of the sources.
    pub fn new(store: Arc<Store>, folder: PathBuf) -> Self {
        Self { store, folder }
    }

    pub fn store(&self) -> &Store {
        &self.store
    }

    #[cfg(test)]
    pub(crate) fn shared_store(&self) -> Arc<Store> {
        self.store.clone()
    }

    pub fn uses_main(&self, profile: &str) -> bool {
        let key = shared_key(profile);
        profile != MAIN && Settings::new(&self.store).get(&key).unwrap_or(false)
    }

    pub fn set_uses_main(&self, profile: &str, shared: bool) -> Result<()> {
        Ok(Settings::new(&self.store).set(&shared_key(profile), &shared)?)
    }

    /// Whose list this profile sees.
    fn list_of<'p>(&self, profile: &'p str) -> &'p str {
        if self.uses_main(profile) {
            MAIN
        } else {
            profile
        }
    }

    /// Fails for a profile that only looks at the list of the main one.
    pub fn check_own(&self, profile: &str) -> Result<()> {
        if self.uses_main(profile) {
            return Err(Error::Shared);
        }
        Ok(())
    }

    pub fn repos<T: DeserializeOwned>(&self, profile: &str, kind: Kind) -> Result<Vec<Repo<T>>> {
        let who = self.list_of(profile);
        let rows = self.store.read(|database| {
            database
                .prepare_cached(
                    "SELECT r.* FROM repos AS r JOIN source_users AS u
                     ON u.kind = r.kind AND u.repo = r.url AND u.id = ''
                     WHERE u.who = ? AND r.kind = ? ORDER BY r.url",
                )?
                .query_map([who, kind.name()], |row| {
                    Ok(json(row, "data")?.map(|data| Repo {
                        url: row.get("url").unwrap_or_default(),
                        own_name: row.get("own_name").unwrap_or_default(),
                        fetched: row.get("fetched").unwrap_or_default(),
                        data,
                    }))
                })?
                .collect::<rusqlite::Result<Vec<_>>>()
        })?;
        Ok(rows.into_iter().flatten().collect())
    }

    /// Adds a repo to the profile's list, or saves what is new in it.
    pub fn put_repo(
        &self,
        profile: &str,
        kind: Kind,
        url: &str,
        data: &impl Serialize,
    ) -> Result<()> {
        self.check_own(profile)?;
        self.store.write(|change| {
            change.execute(
                "INSERT INTO repos VALUES (?, ?, ?, NULL, ?)
                 ON CONFLICT DO UPDATE SET data = excluded.data, fetched = excluded.fetched",
                params![kind.name(), url, text(data)?, now()],
            )?;
            own(change, profile, kind, url, "")
        })?;
        Ok(())
    }

    /// Saves what is new in a repo that somebody has, for all who have it.
    pub fn refresh_repo(&self, kind: Kind, url: &str, data: &impl Serialize) -> Result<()> {
        self.store.write(|change| {
            change.execute(
                "UPDATE repos SET data = ?, fetched = ? WHERE kind = ? AND url = ?",
                params![text(data)?, now(), kind.name(), url],
            )
        })?;
        Ok(())
    }

    pub fn rename_repo(&self, kind: Kind, url: &str, name: &str) -> Result<()> {
        let name = Some(name.trim()).filter(|name| !name.is_empty());
        self.store.write(|change| {
            change.execute(
                "UPDATE repos SET own_name = ? WHERE kind = ? AND url = ?",
                params![name, kind.name(), url],
            )
        })?;
        Ok(())
    }

    /// Its sources stay installed.
    pub fn remove_repo(&self, profile: &str, kind: Kind, url: &str) -> Result<()> {
        self.disown(profile, kind, url, "")?;
        self.sweep()
    }

    pub fn sources<T: DeserializeOwned>(
        &self,
        profile: &str,
        kind: Kind,
    ) -> Result<Vec<Installed<T>>> {
        let who = self.list_of(profile);
        let rows = self.store.read(|database| {
            database
                .prepare_cached(
                    "SELECT s.repo, s.id, s.data, u.off
                     FROM sources AS s JOIN source_users AS u
                     ON u.kind = s.kind AND u.repo = s.repo AND u.id = s.id
                     WHERE u.who = ? AND s.kind = ? ORDER BY s.repo, s.id",
                )?
                .query_map([who, kind.name()], |row| {
                    Ok(json(row, "data")?.map(|data| Installed {
                        repo: row.get("repo").unwrap_or_default(),
                        id: row.get("id").unwrap_or_default(),
                        on: !row.get::<_, bool>("off").unwrap_or_default(),
                        data,
                    }))
                })?
                .collect::<rusqlite::Result<Vec<_>>>()
        })?;
        Ok(rows.into_iter().flatten().collect())
    }

    /// Of any profile.
    pub fn source<T: DeserializeOwned>(
        &self,
        kind: Kind,
        repo: &str,
        id: &str,
    ) -> Result<Option<T>> {
        let data = self.store.read(|database| {
            database
                .query_row(
                    "SELECT data FROM sources WHERE kind = ? AND repo = ? AND id = ?",
                    [kind.name(), repo, id],
                    |row| json(row, "data"),
                )
                .optional()
        })?;
        Ok(data.flatten())
    }

    /// Everything on this PC, for updates.
    pub fn all_sources<T: DeserializeOwned>(&self, kind: Kind) -> Result<Vec<Installed<T>>> {
        let rows = self.store.read(|database| {
            database
                .prepare_cached("SELECT repo, id, data FROM sources WHERE kind = ?")?
                .query_map([kind.name()], |row| {
                    Ok(json(row, "data")?.map(|data| Installed {
                        repo: row.get("repo").unwrap_or_default(),
                        id: row.get("id").unwrap_or_default(),
                        on: true,
                        data,
                    }))
                })?
                .collect::<rusqlite::Result<Vec<_>>>()
        })?;
        Ok(rows.into_iter().flatten().collect())
    }

    /// Adds a source to the profile's list, switched on.
    pub fn put_source(
        &self,
        profile: &str,
        kind: Kind,
        repo: &str,
        id: &str,
        data: &impl Serialize,
    ) -> Result<()> {
        self.check_own(profile)?;
        self.store.write(|change| {
            save_source(change, kind, repo, id, data)?;
            own(change, profile, kind, repo, id)
        })?;
        Ok(())
    }

    /// An update. Who has it, and who switched it off, stays.
    pub fn update_source(
        &self,
        kind: Kind,
        repo: &str,
        id: &str,
        data: &impl Serialize,
    ) -> Result<()> {
        self.store
            .write(|change| save_source(change, kind, repo, id, data))?;
        Ok(())
    }

    /// The file goes when no profile has it any more.
    pub fn remove_source(&self, profile: &str, kind: Kind, repo: &str, id: &str) -> Result<()> {
        self.disown(profile, kind, repo, id)?;
        self.sweep()
    }

    pub fn set_on(&self, profile: &str, kind: Kind, repo: &str, id: &str, on: bool) -> Result<()> {
        self.check_own(profile)?;
        self.store.write(|change| {
            change.execute(
                "UPDATE source_users SET off = ? WHERE who = ? AND kind = ? AND repo = ? AND id = ?",
                params![!on, profile, kind.name(), repo, id],
            )
        })?;
        Ok(())
    }

    /// Of every profile, for backups.
    pub(crate) fn all_repos<T: DeserializeOwned>(&self, kind: Kind) -> Result<Vec<Repo<T>>> {
        let rows = self.store.read(|database| {
            database
                .prepare_cached("SELECT * FROM repos WHERE kind = ? ORDER BY url")?
                .query_map([kind.name()], |row| {
                    Ok(json(row, "data")?.map(|data| Repo {
                        url: row.get("url").unwrap_or_default(),
                        own_name: row.get("own_name").unwrap_or_default(),
                        fetched: row.get("fetched").unwrap_or_default(),
                        data,
                    }))
                })?
                .collect::<rusqlite::Result<Vec<_>>>()
        })?;
        Ok(rows.into_iter().flatten().collect())
    }

    /// Who has what. The `id` of a repo is empty.
    pub(crate) fn all_users(&self, kind: Kind) -> Result<Vec<User>> {
        Ok(self.store.read(|database| {
            database
                .prepare_cached(
                    "SELECT who, repo, id, off FROM source_users WHERE kind = ?
                     ORDER BY repo, id, who",
                )?
                .query_map([kind.name()], |row| {
                    Ok(User {
                        who: row.get(0)?,
                        repo: row.get(1)?,
                        id: row.get(2)?,
                        on: !row.get::<_, bool>(3)?,
                    })
                })?
                .collect()
        })?)
    }

    /// Gives a profile something that is on this PC already.
    pub(crate) fn give(&self, who: &str, kind: Kind, repo: &str, id: &str) -> Result<()> {
        self.check_own(who)?;
        self.store.write(|change| {
            change.execute(
                "INSERT OR IGNORE INTO source_users VALUES (?, ?, ?, ?, 0)",
                [who, kind.name(), repo, id],
            )
        })?;
        Ok(())
    }

    /// Which profiles said whether they use the list of the main one.
    pub(crate) fn all_shared(&self) -> Result<Vec<(String, bool)>> {
        let start = shared_key("");
        let rows = Settings::new(&self.store).all(&start)?.into_iter();
        Ok(rows
            .filter_map(|(key, value)| {
                let who = key.strip_prefix(&start)?.to_owned();
                Some((who, value == "true"))
            })
            .collect())
    }

    /// The profiles that have a repo.
    pub(crate) fn users(&self, kind: Kind, repo: &str) -> Result<Vec<String>> {
        Ok(self.store.read(|database| {
            database
                .prepare_cached(
                    "SELECT who FROM source_users WHERE kind = ? AND repo = ? AND id = ''",
                )?
                .query_map([kind.name(), repo], |row| row.get(0))?
                .collect()
        })?)
    }

    /// Takes a source away from everybody, because its repo no longer has it.
    pub(crate) fn drop_source(&self, kind: Kind, repo: &str, id: &str) -> Result<()> {
        self.store.write(|change| {
            change.execute(
                "DELETE FROM source_users WHERE kind = ? AND repo = ? AND id = ?",
                [kind.name(), repo, id],
            )
        })?;
        self.sweep()
    }

    /// After a profile was deleted.
    pub fn forget_profile(&self, profile: &str) -> Result<()> {
        if profile == MAIN {
            return Ok(());
        }
        Settings::new(&self.store).remove(&shared_key(profile))?;
        self.store
            .write(|change| change.execute("DELETE FROM source_users WHERE who = ?", [profile]))?;
        self.sweep()
    }

    fn disown(&self, profile: &str, kind: Kind, repo: &str, id: &str) -> Result<()> {
        self.check_own(profile)?;
        self.store.write(|change| {
            change.execute(
                "DELETE FROM source_users WHERE who = ? AND kind = ? AND repo = ? AND id = ?",
                [profile, kind.name(), repo, id],
            )
        })?;
        Ok(())
    }

    /// Removes what nobody has.
    fn sweep(&self) -> Result<()> {
        let gone: Vec<(String, String, String)> = self.store.write(|change| {
            change.execute(
                "DELETE FROM repos WHERE NOT EXISTS (SELECT 1 FROM source_users AS u
                 WHERE u.kind = repos.kind AND u.repo = repos.url AND u.id = '')",
                [],
            )?;
            change
                .prepare(
                    "DELETE FROM sources WHERE NOT EXISTS (SELECT 1 FROM source_users AS u
                     WHERE u.kind = sources.kind AND u.repo = sources.repo AND u.id = sources.id)
                     RETURNING kind, repo, id",
                )?
                .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?
                .collect()
        })?;
        for (kind, repo, id) in gone {
            let file = self.file(&kind, &repo, &id);
            // The extension engine puts what it made of an `.apk` beside it.
            for file in [file.with_extension("jar"), file] {
                match std::fs::remove_file(file) {
                    Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
                        return Err(error.into());
                    }
                    _ => {}
                }
            }
        }
        Ok(())
    }

    fn file(&self, kind: &str, repo: &str, id: &str) -> PathBuf {
        let name = hash(&format!("{repo}\n{id}"));
        let ending = ENDINGS.iter().find(|(name, _)| *name == kind);
        let name = match ending {
            Some((_, ending)) => format!("{name}.{ending}"),
            None => name,
        };
        self.folder.join(kind).join(name)
    }

    /// For the engines, which read the file themselves.
    pub(crate) fn path(&self, kind: Kind, repo: &str, id: &str) -> PathBuf {
        self.file(kind.name(), repo, id)
    }

    /// Where all files of a kind are.
    pub(crate) fn folder(&self, kind: Kind) -> PathBuf {
        self.folder.join(kind.name())
    }

    pub fn read_code(&self, kind: Kind, repo: &str, id: &str) -> Result<String> {
        match std::fs::read_to_string(self.file(kind.name(), repo, id)) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Err(Error::NotInstalled),
            code => Ok(code?),
        }
    }

    pub fn write_code(&self, kind: Kind, repo: &str, id: &str, code: &str) -> Result<()> {
        let file = self.file(kind.name(), repo, id);
        write_whole(&file, code.as_bytes())?;
        Ok(())
    }
}

/// Written beside it first, so that a crash can't leave half a file.
pub(crate) fn write_whole(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(folder) = path.parent() {
        std::fs::create_dir_all(folder)?;
    }
    let part = path.with_extension("part");
    std::fs::write(&part, bytes)?;
    std::fs::rename(part, path)
}

fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |time| time.as_millis() as i64)
}

fn own(
    change: &rusqlite::Transaction<'_>,
    profile: &str,
    kind: Kind,
    repo: &str,
    id: &str,
) -> rusqlite::Result<()> {
    change
        .execute(
            "INSERT OR REPLACE INTO source_users VALUES (?, ?, ?, ?, 0)",
            [profile, kind.name(), repo, id],
        )
        .map(drop)
}

fn save_source(
    change: &rusqlite::Transaction<'_>,
    kind: Kind,
    repo: &str,
    id: &str,
    data: &impl Serialize,
) -> rusqlite::Result<()> {
    change
        .execute(
            "INSERT OR REPLACE INTO sources VALUES (?, ?, ?, ?)",
            params![kind.name(), repo, id, text(data)?],
        )
        .map(drop)
}

#[cfg(test)]
pub(crate) fn test_shelf() -> (Shelf, tempfile::TempDir) {
    let folder = tempfile::tempdir().unwrap();
    let store = Arc::new(Store::in_memory().unwrap());
    (Shelf::new(store, folder.path().join("sources")), folder)
}

#[cfg(test)]
mod tests {
    use super::*;

    const KIND: Kind = Kind::Zangetsu;

    #[test]
    fn a_file_stays_as_long_as_one_profile_has_it() {
        let (shelf, _folder) = test_shelf();
        for profile in [MAIN, "kid"] {
            shelf.put_source(profile, KIND, "r", "s", &1).unwrap();
        }
        shelf.write_code(KIND, "r", "s", "code").unwrap();
        shelf.set_on("kid", KIND, "r", "s", false).unwrap();
        let on = |profile: &str| -> Vec<bool> {
            let sources = shelf.sources::<i32>(profile, KIND).unwrap();
            sources.into_iter().map(|source| source.on).collect()
        };
        assert_eq!(
            (on(MAIN), on("kid"), on("new")),
            (vec![true], vec![false], vec![])
        );
        // An update turns nothing on.
        shelf.update_source(KIND, "r", "s", &2).unwrap();
        assert_eq!(on("kid"), [false]);
        shelf.remove_source(MAIN, KIND, "r", "s").unwrap();
        assert_eq!(shelf.read_code(KIND, "r", "s").unwrap(), "code");
        shelf.forget_profile("kid").unwrap();
        assert!(matches!(
            shelf.read_code(KIND, "r", "s"),
            Err(Error::NotInstalled)
        ));
        assert!(shelf.all_sources::<i32>(KIND).unwrap().is_empty());
    }

    #[test]
    fn a_profile_can_use_the_main_ones_list_but_not_change_it() {
        let (shelf, _folder) = test_shelf();
        shelf.put_repo(MAIN, KIND, "r", &"data").unwrap();
        shelf.put_source(MAIN, KIND, "r", "s", &1).unwrap();
        shelf.set_uses_main("kid", true).unwrap();
        assert_eq!(shelf.sources::<i32>("kid", KIND).unwrap().len(), 1);
        assert_eq!(shelf.repos::<String>("kid", KIND).unwrap().len(), 1);
        assert!(matches!(
            shelf.set_on("kid", KIND, "r", "s", false),
            Err(Error::Shared)
        ));
        assert!(matches!(
            shelf.remove_source("kid", KIND, "r", "s"),
            Err(Error::Shared)
        ));
        shelf.set_uses_main("kid", false).unwrap();
        assert!(shelf.sources::<i32>("kid", KIND).unwrap().is_empty());
    }

    #[test]
    fn a_repo_keeps_its_own_name_when_it_is_read_again() {
        let (shelf, _folder) = test_shelf();
        shelf.put_repo(MAIN, KIND, "r", &"old").unwrap();
        shelf.rename_repo(KIND, "r", " Mine ").unwrap();
        shelf.refresh_repo(KIND, "r", &"new").unwrap();
        let repos = shelf.repos::<String>(MAIN, KIND).unwrap();
        assert_eq!(repos[0].own_name.as_deref(), Some("Mine"));
        assert_eq!(repos[0].data, "new");
        shelf.remove_repo(MAIN, KIND, "r").unwrap();
        assert!(shelf.repos::<String>(MAIN, KIND).unwrap().is_empty());
    }
}
