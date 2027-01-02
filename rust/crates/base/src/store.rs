//! The app's database: one SQLite file.
//!
//! The rule that matters most: a damaged file is moved aside, never deleted. An
//! early Flutter build deleted such files, and people lost their whole library.

use std::{
    path::{Path, PathBuf},
    sync::{Mutex, MutexGuard, PoisonError},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use rusqlite::{Connection, ErrorCode, Transaction};

pub use rusqlite;

const NAME: &str = "zangetsu.db";

/// Each step is run once, in order. Never change one that was released: add
/// another one below it.
const STEPS: &[&str] = &[
    // 1: settings, as JSON.
    "CREATE TABLE settings (key TEXT PRIMARY KEY, value TEXT NOT NULL) WITHOUT ROWID;",
    // 2: what people save. `owner` is the account, `waiting` is 0 when the
    // server has the row, and `gone` holds deletions that it doesn't know yet.
    "CREATE TABLE list (
         owner TEXT NOT NULL, profile TEXT NOT NULL, source TEXT NOT NULL, item TEXT NOT NULL,
         data TEXT NOT NULL, status TEXT, waiting INTEGER NOT NULL DEFAULT 0,
         PRIMARY KEY (owner, profile, source, item)
     ) WITHOUT ROWID;
     CREATE TABLE history (
         owner TEXT NOT NULL, profile TEXT NOT NULL, kind TEXT NOT NULL,
         source TEXT NOT NULL, item TEXT NOT NULL,
         data TEXT NOT NULL, updated INTEGER NOT NULL, waiting INTEGER NOT NULL DEFAULT 0,
         PRIMARY KEY (owner, profile, kind, source, item)
     ) WITHOUT ROWID;
     CREATE INDEX history_newest ON history (owner, profile, kind, updated DESC);
     CREATE TABLE marks (
         owner TEXT NOT NULL, profile TEXT NOT NULL, kind TEXT NOT NULL,
         source TEXT NOT NULL, item TEXT NOT NULL, part TEXT NOT NULL,
         at INTEGER NOT NULL, length INTEGER NOT NULL, done INTEGER NOT NULL DEFAULT 0,
         sentence INTEGER,
         PRIMARY KEY (owner, profile, kind, source, item, part)
     ) WITHOUT ROWID;
     CREATE TABLE categories (
         owner TEXT NOT NULL, profile TEXT NOT NULL, id TEXT NOT NULL,
         name TEXT NOT NULL, position INTEGER NOT NULL, kind TEXT,
         waiting INTEGER NOT NULL DEFAULT 0,
         PRIMARY KEY (owner, profile, id)
     ) WITHOUT ROWID;
     CREATE TABLE category_items (
         owner TEXT NOT NULL, profile TEXT NOT NULL, category TEXT NOT NULL,
         source TEXT NOT NULL, item TEXT NOT NULL,
         waiting INTEGER NOT NULL DEFAULT 0,
         PRIMARY KEY (owner, profile, category, source, item)
     ) WITHOUT ROWID;
     CREATE TABLE series_groups (
         owner TEXT NOT NULL, id TEXT NOT NULL, data TEXT NOT NULL,
         waiting INTEGER NOT NULL DEFAULT 0,
         PRIMARY KEY (owner, id)
     ) WITHOUT ROWID;
     CREATE TABLE gone (
         owner TEXT NOT NULL, profile TEXT NOT NULL, kind TEXT NOT NULL,
         a TEXT NOT NULL, b TEXT NOT NULL, c TEXT NOT NULL, at INTEGER NOT NULL,
         PRIMARY KEY (owner, profile, kind, a, b, c)
     ) WITHOUT ROWID;
     CREATE TABLE sync (
         owner TEXT NOT NULL, profile TEXT NOT NULL, key TEXT NOT NULL, value INTEGER NOT NULL,
         PRIMARY KEY (owner, profile, key)
     ) WITHOUT ROWID;",
    // 3: installed sources and their repos. They are on the PC once, and
    // `source_users` says which profiles have them, as in the mobile app.
    "CREATE TABLE repos (
         kind TEXT NOT NULL, url TEXT NOT NULL, data TEXT NOT NULL,
         own_name TEXT, fetched INTEGER NOT NULL,
         PRIMARY KEY (kind, url)
     ) WITHOUT ROWID;
     CREATE TABLE sources (
         kind TEXT NOT NULL, repo TEXT NOT NULL, id TEXT NOT NULL, data TEXT NOT NULL,
         PRIMARY KEY (kind, repo, id)
     ) WITHOUT ROWID;
     CREATE TABLE source_users (
         who TEXT NOT NULL, kind TEXT NOT NULL, repo TEXT NOT NULL, id TEXT NOT NULL,
         off INTEGER NOT NULL DEFAULT 0,
         PRIMARY KEY (who, kind, repo, id)
     ) WITHOUT ROWID;",
    // 4: what websites answered, to show it again at once. Can go at any time.
    "CREATE TABLE answers (
         key TEXT PRIMARY KEY, at INTEGER NOT NULL, data TEXT NOT NULL
     ) WITHOUT ROWID;
     CREATE INDEX answers_age ON answers (at);",
];

#[derive(Debug)]
pub enum Error {
    Sql(rusqlite::Error),
    Io(std::io::Error),
    /// The file is from a newer version of the app.
    TooNew,
}

pub type Result<T> = std::result::Result<T, Error>;

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Sql(error) => write!(f, "The database failed: {error}"),
            Self::Io(error) => write!(f, "The database file failed: {error}"),
            Self::TooNew => {
                f.write_str("This data is from a newer version of the app. Please update the app.")
            }
        }
    }
}

impl std::error::Error for Error {}

impl From<rusqlite::Error> for Error {
    fn from(error: rusqlite::Error) -> Self {
        Self::Sql(error)
    }
}

impl From<std::io::Error> for Error {
    fn from(error: std::io::Error) -> Self {
        Self::Io(error)
    }
}

pub struct Store {
    database: Mutex<Connection>,
    /// Where a damaged file was kept in this start. Sync then has to fetch
    /// everything again, and the person should be told.
    pub damaged: Option<PathBuf>,
}

impl Store {
    pub fn open(folder: &Path) -> Result<Self> {
        std::fs::create_dir_all(folder)?;
        let path = folder.join(NAME);
        let (database, damaged) = match connect(&path) {
            Ok(database) => (database, None),
            Err(Error::Sql(error)) if is_damage(&error) => {
                let kept = set_aside(&path)?;
                (connect(&path)?, Some(kept))
            }
            // A locked file, a full disk or a newer version is no damage.
            Err(error) => return Err(error),
        };
        Ok(Self {
            database: Mutex::new(database),
            damaged,
        })
    }

    /// For tests: a database that is gone afterwards.
    pub fn in_memory() -> Result<Self> {
        let mut database = Connection::open_in_memory()?;
        prepare(&mut database)?;
        Ok(Self {
            database: Mutex::new(database),
            damaged: None,
        })
    }

    pub fn read<T>(&self, read: impl FnOnce(&Connection) -> rusqlite::Result<T>) -> Result<T> {
        Ok(read(&self.lock())?)
    }

    /// Everything in `write` is saved together, or nothing is.
    pub fn write<T>(
        &self,
        write: impl FnOnce(&Transaction<'_>) -> rusqlite::Result<T>,
    ) -> Result<T> {
        let mut database = self.lock();
        let transaction = database.transaction()?;
        let answer = write(&transaction)?;
        transaction.commit()?;
        Ok(answer)
    }

    /// Deletes what a viewer profile saved on this PC: its rows in every table
    /// that has the columns `owner` and `profile`.
    pub fn forget_profile(&self, owner: &str, profile: &str) -> Result<()> {
        self.write(|change| {
            let tables: Vec<String> = change
                .prepare(
                    "SELECT name FROM sqlite_schema AS t WHERE type = 'table' AND 2 =
                     (SELECT count(*) FROM pragma_table_info(t.name) WHERE name IN ('owner', 'profile'))",
                )?
                .query_map([], |row| row.get(0))?
                .collect::<rusqlite::Result<_>>()?;
            for table in tables {
                change.execute(
                    &format!("DELETE FROM \"{table}\" WHERE owner = ? AND profile = ?"),
                    [owner, profile],
                )?;
            }
            Ok(())
        })
    }

    fn lock(&self) -> MutexGuard<'_, Connection> {
        // A panic can't leave half a change: its transaction is rolled back.
        self.database.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

fn connect(path: &Path) -> Result<Connection> {
    let mut database = Connection::open(path)?;
    database.busy_timeout(Duration::from_secs(5))?;
    let check: String = database.query_row("PRAGMA quick_check(1)", [], |row| row.get(0))?;
    if check != "ok" {
        return Err(Error::Sql(rusqlite::Error::SqliteFailure(
            rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_CORRUPT),
            Some(check),
        )));
    }
    database.pragma_update(None, "journal_mode", "WAL")?;
    // Slower than NORMAL, but nothing saved is lost when the power goes.
    database.pragma_update(None, "synchronous", "FULL")?;
    prepare(&mut database)?;
    Ok(database)
}

fn prepare(database: &mut Connection) -> Result<()> {
    database.pragma_update(None, "foreign_keys", true)?;
    let done: u32 = database.query_row("PRAGMA user_version", [], |row| row.get(0))?;
    if done as usize > STEPS.len() {
        return Err(Error::TooNew);
    }
    for (step, number) in STEPS.iter().zip(1_u32..).skip(done as usize) {
        let transaction = database.transaction()?;
        transaction.execute_batch(step)?;
        transaction.pragma_update(None, "user_version", number)?;
        transaction.commit()?;
    }
    Ok(())
}

fn is_damage(error: &rusqlite::Error) -> bool {
    matches!(
        error.sqlite_error_code(),
        Some(ErrorCode::DatabaseCorrupt | ErrorCode::NotADatabase)
    )
}

/// Moves the file and what belongs to it away, without replacing an older one.
fn set_aside(path: &Path) -> std::io::Result<PathBuf> {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |time| time.as_millis());
    let kept = (0..)
        .map(|count| path.with_file_name(format!("zangetsu-damaged-{now}-{count}.db")))
        .find(|kept| !kept.exists())
        .unwrap_or_else(|| path.with_extension("damaged"));
    std::fs::rename(path, &kept)?;
    for end in ["-wal", "-shm"] {
        let with_end = |path: &Path| {
            let mut name = path.as_os_str().to_owned();
            name.push(end);
            PathBuf::from(name)
        };
        let part = with_end(path);
        if part.exists() {
            std::fs::rename(part, with_end(&kept))?;
        }
    }
    Ok(kept)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::Settings;

    #[test]
    fn damaged_data_is_kept_and_reported() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join(NAME);
        let broken = b"this is not a database, but it was somebody's library".repeat(40);
        for _ in 0..2 {
            std::fs::write(&path, &broken).unwrap();
            let store = Store::open(folder.path()).unwrap();
            let kept = store.damaged.clone().unwrap();
            assert_eq!(std::fs::read(kept).unwrap(), broken);
            Settings::new(&store).set("works", &true).unwrap();
        }
        let kept = std::fs::read_dir(&folder).unwrap().flatten();
        let kept = kept.filter(|file| file.file_name().to_string_lossy().contains("damaged"));
        assert_eq!(kept.count(), 2);
        // The next start is a normal one.
        let store = Store::open(folder.path()).unwrap();
        assert!(store.damaged.is_none());
        assert_eq!(Settings::new(&store).get("works"), Some(true));
    }

    #[test]
    fn damage_in_the_middle_is_found() {
        let folder = tempfile::tempdir().unwrap();
        let store = Store::open(folder.path()).unwrap();
        for index in 0..500 {
            let value = "x".repeat(200);
            Settings::new(&store)
                .set(&index.to_string(), &value)
                .unwrap();
        }
        drop(store);
        let path = folder.path().join(NAME);
        let mut bytes = std::fs::read(&path).unwrap();
        let middle = bytes.len() / 2 / 4096 * 4096;
        bytes[middle..middle + 4096].fill(0xff);
        std::fs::write(&path, bytes).unwrap();
        assert!(Store::open(folder.path()).unwrap().damaged.is_some());
    }

    #[test]
    fn data_from_a_newer_app_is_left_alone() {
        let folder = tempfile::tempdir().unwrap();
        let store = Store::open(folder.path()).unwrap();
        store
            .read(|database| database.pragma_update(None, "user_version", 999))
            .unwrap();
        drop(store);
        assert!(matches!(Store::open(folder.path()), Err(Error::TooNew)));
        assert!(folder.path().join(NAME).exists());
    }

    #[test]
    fn forgetting_a_profile_leaves_the_others() {
        let store = Store::in_memory().unwrap();
        let left = store.write(|change| {
            change.execute_batch(
                "CREATE TABLE a (owner TEXT, profile TEXT);
                 CREATE TABLE b (profile TEXT);
                 INSERT INTO a VALUES ('me', 'kid'), ('me', 'default'), ('you', 'kid');
                 INSERT INTO b VALUES ('kid');",
            )
        });
        left.unwrap();
        store.forget_profile("me", "kid").unwrap();
        let count = |table: &str| -> i64 {
            let sql = format!("SELECT count(*) FROM {table}");
            store
                .read(|data| data.query_row(&sql, [], |row| row.get(0)))
                .unwrap()
        };
        assert_eq!((count("a"), count("b")), (2, 1));
    }

    #[test]
    fn a_failed_change_leaves_nothing_behind() {
        let store = Store::in_memory().unwrap();
        let failed = store.write(|change| {
            change.execute("INSERT INTO settings VALUES ('a', '1')", [])?;
            change.execute("INSERT INTO nothing VALUES (1)", [])
        });
        assert!(failed.is_err());
        assert_eq!(Settings::new(&store).get::<i64>("a"), None);
    }
}
