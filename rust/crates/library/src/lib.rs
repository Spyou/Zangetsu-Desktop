//! What a person saves: My List, history, categories and series groups
//! (task 12).
//!
//! Every change is saved on this PC first, in one step with a mark that the
//! server doesn't have it. [`sync::Sync`] sends those marks later, so nothing is
//! lost without the internet or when the app ends. The rules for what wins are
//! the mobile app's.

use std::{
    sync::{
        Arc,
        atomic::{AtomicI64, Ordering::SeqCst},
    },
    time::{SystemTime, UNIX_EPOCH},
};

use base::store::{self, Store, rusqlite};
use rusqlite::{Connection, OptionalExtension, Row, Transaction, params};

pub mod categories;
pub mod groups;
pub mod history;
pub mod list;
pub mod marks;
pub mod sync;
pub mod undo;

pub use store::Result;

/// Whose things these are.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Who {
    /// The account's id, or `account::profiles::GUEST`.
    pub owner: String,
    pub profile: String,
}

#[derive(Clone)]
pub struct Library {
    store: Arc<Store>,
    who: Who,
}

pub fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |time| time.as_millis() as i64)
}

/// Another number for every change, so that a change made while an older one is
/// being sent still counts as waiting.
pub fn stamp() -> i64 {
    static LAST: AtomicI64 = AtomicI64::new(0);
    let now = now_ms() * 1000;
    let last = LAST
        .try_update(SeqCst, SeqCst, |last| Some(now.max(last + 1)))
        .unwrap_or_default();
    now.max(last + 1)
}

/// JSON in a column. Another version may have written it, so what can't be read
/// is left out, and never stops the rest.
fn from_json<T: serde::de::DeserializeOwned>(text: &str) -> Option<T> {
    serde_json::from_str(text).ok()
}

fn to_json(value: &impl serde::Serialize) -> rusqlite::Result<String> {
    serde_json::to_string(value)
        .map_err(|error| rusqlite::Error::ToSqlConversionFailure(error.into()))
}

fn all<T>(
    database: &Connection,
    sql: &str,
    values: impl rusqlite::Params,
    read: impl FnMut(&Row<'_>) -> rusqlite::Result<T>,
) -> rusqlite::Result<Vec<T>> {
    database
        .prepare_cached(sql)?
        .query_map(values, read)?
        .collect()
}

impl Library {
    pub fn new(store: Arc<Store>, who: Who) -> Self {
        Self { store, who }
    }

    pub fn who(&self) -> &Who {
        &self.who
    }

    /// What a guest saved goes along with the first account on this PC. When the
    /// account has something here already, both stay apart.
    pub fn adopt_guest(store: &Store, guest: &str, owner: &str) -> Result<bool> {
        store.write(|change| {
            let used: bool = change.query_row(
                "SELECT EXISTS (SELECT 1 FROM list WHERE owner = ?1)
                     OR EXISTS (SELECT 1 FROM history WHERE owner = ?1)
                     OR EXISTS (SELECT 1 FROM marks WHERE owner = ?1)
                     OR EXISTS (SELECT 1 FROM sync WHERE owner = ?1)",
                [owner],
                |row| row.get(0),
            )?;
            if used {
                return Ok(false);
            }
            let stamp = stamp();
            // Only the first profile: the others have no place in the account.
            for table in ["list", "history", "categories", "category_items"] {
                change.execute(
                    &format!(
                        "UPDATE {table} SET owner = ?1, waiting = ?2
                         WHERE owner = ?3 AND profile = 'default'"
                    ),
                    params![owner, stamp, guest],
                )?;
            }
            change.execute(
                "UPDATE marks SET owner = ?1 WHERE owner = ?2 AND profile = 'default'",
                [owner, guest],
            )?;
            change.execute(
                "UPDATE series_groups SET owner = ?1, waiting = ?2 WHERE owner = ?3",
                params![owner, stamp, guest],
            )?;
            change.execute("DELETE FROM gone WHERE owner = ?", [guest])?;
            Ok(true)
        })
    }

    /// Whether something still has to be sent, from any profile.
    pub fn is_waiting(&self) -> Result<bool> {
        let owner = &self.who.owner;
        self.store.read(|database| {
            database.query_row(
                "SELECT EXISTS (SELECT 1 FROM list WHERE owner = ?1 AND waiting)
                     OR EXISTS (SELECT 1 FROM history WHERE owner = ?1 AND waiting)
                     OR EXISTS (SELECT 1 FROM categories WHERE owner = ?1 AND waiting)
                     OR EXISTS (SELECT 1 FROM category_items WHERE owner = ?1 AND waiting)
                     OR EXISTS (SELECT 1 FROM series_groups WHERE owner = ?1 AND waiting)
                     OR EXISTS (SELECT 1 FROM gone WHERE owner = ?1)",
                [owner],
                |row| row.get(0),
            )
        })
    }

    /// Notes a deletion that the server has to hear about.
    fn note_gone(
        &self,
        change: &Transaction<'_>,
        kind: &str,
        [a, b, c]: [&str; 3],
    ) -> rusqlite::Result<()> {
        change
            .execute(
                "INSERT OR REPLACE INTO gone VALUES (?, ?, ?, ?, ?, ?, ?)",
                params![self.who.owner, self.who.profile, kind, a, b, c, stamp()],
            )
            .map(drop)
    }

    fn take_gone_back(
        &self,
        change: &Transaction<'_>,
        kind: &str,
        [a, b, c]: [&str; 3],
    ) -> rusqlite::Result<()> {
        change
            .execute(
                "DELETE FROM gone WHERE owner = ? AND profile = ? AND kind = ?
                 AND a = ? AND b = ? AND c = ?",
                [&self.who.owner, &self.who.profile, kind, a, b, c],
            )
            .map(drop)
    }

    fn is_gone(
        &self,
        database: &Connection,
        kind: &str,
        [a, b, c]: [&str; 3],
    ) -> rusqlite::Result<Option<i64>> {
        database
            .prepare_cached(
                "SELECT at FROM gone WHERE owner = ? AND profile = ? AND kind = ?
                 AND a = ? AND b = ? AND c = ?",
            )?
            .query_row([&self.who.owner, &self.who.profile, kind, a, b, c], |row| {
                row.get(0)
            })
            .optional()
    }
}

#[cfg(test)]
pub(crate) fn test_library(owner: &str) -> Library {
    let who = Who {
        owner: owner.into(),
        profile: "default".into(),
    };
    Library::new(Arc::new(Store::in_memory().unwrap()), who)
}

#[cfg(test)]
mod tests {
    use base::models::{MediaItem, MediaType};

    use super::*;

    #[test]
    fn a_guests_things_go_to_the_first_account_only() {
        let guest = test_library("local");
        let item = MediaItem::new("s", MediaType::Anime, "u", "T");
        guest.add_to_list(&item, None).unwrap();
        let as_owner = |owner: &str| {
            let who = Who {
                owner: owner.into(),
                profile: "default".into(),
            };
            Library::new(guest.store.clone(), who)
        };
        assert!(Library::adopt_guest(&guest.store, "local", "a").unwrap());
        assert!(as_owner("a").is_in_list("s", "u").unwrap());
        assert!(as_owner("a").is_waiting().unwrap());
        assert!(!guest.is_in_list("s", "u").unwrap());
        // Later guests keep theirs, and the account isn't changed any more.
        guest.add_to_list(&item, None).unwrap();
        assert!(!Library::adopt_guest(&guest.store, "local", "a").unwrap());
        assert!(guest.is_in_list("s", "u").unwrap());
    }

    #[test]
    fn stamps_never_repeat() {
        let first = stamp();
        assert!(stamp() > first);
    }
}
