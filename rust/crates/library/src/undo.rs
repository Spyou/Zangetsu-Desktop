//! Goes back to what an account had before a restore.

use std::collections::HashMap;

use base::store::{
    Store,
    rusqlite::{self, Connection, Transaction, params, types::Value},
};

use crate::{Result, categories, groups, history::Kind, list, stamp};

/// The tables, with the columns that name a row after the owner. The last one
/// says whether the server has to hear about changes.
const TABLES: [(&str, &[&str], bool); 6] = [
    ("list", &["profile", "source", "item"], true),
    ("history", &["profile", "kind", "source", "item"], true),
    (
        "marks",
        &["profile", "kind", "source", "item", "part"],
        false,
    ),
    ("categories", &["profile", "id"], true),
    (
        "category_items",
        &["profile", "category", "source", "item"],
        true,
    ),
    ("series_groups", &["id"], true),
];

type Rows = HashMap<Vec<String>, Vec<(String, Value)>>;

pub struct Before {
    owner: String,
    tables: Vec<Rows>,
}

fn rows(database: &Connection, table: &str, key: &[&str], owner: &str) -> rusqlite::Result<Rows> {
    let mut query = database.prepare(&format!("SELECT * FROM {table} WHERE owner = ?"))?;
    let names: Vec<String> = query.column_names().map(str::to_owned).collect();
    query
        .query_map([owner], |row| {
            let id = key
                .iter()
                .map(|column| row.get(*column))
                .collect::<rusqlite::Result<_>>()?;
            let values = names
                .iter()
                .map(|name| Ok((name.clone(), row.get(name.as_str())?)))
                .collect::<rusqlite::Result<_>>()?;
            Ok((id, values))
        })?
        .collect()
}

/// Whether both are the same, apart from what still has to be sent.
fn same(left: &[(String, Value)], right: &[(String, Value)]) -> bool {
    left.iter()
        .zip(right)
        .all(|(left, right)| left == right || left.0 == "waiting")
}

impl Before {
    pub fn remember(store: &Store, owner: &str) -> Result<Self> {
        store.read(|database| {
            Ok(Self {
                owner: owner.into(),
                tables: TABLES
                    .iter()
                    .map(|(table, key, _)| rows(database, table, key, owner))
                    .collect::<rusqlite::Result<_>>()?,
            })
        })
    }

    /// Sync may have sent what was restored, so its removal is sent as well.
    pub fn go_back(&self, store: &Store) -> Result<()> {
        store.write(|change| {
            for ((table, key, synced), before) in TABLES.iter().zip(&self.tables) {
                let now = rows(change, table, key, &self.owner)?;
                for id in now.keys().filter(|id| !before.contains_key(*id)) {
                    self.delete(change, table, key, id)?;
                }
                for (id, row) in before {
                    if !now.get(id).is_some_and(|now| same(now, row)) {
                        put(change, table, row, *synced)?;
                    }
                }
            }
            Ok(())
        })
    }

    fn delete(
        &self,
        change: &Transaction<'_>,
        table: &str,
        key: &[&str],
        id: &[String],
    ) -> rusqlite::Result<()> {
        let columns: String = key
            .iter()
            .map(|column| format!(" AND {column} = ?"))
            .collect();
        let values = std::iter::once(&self.owner).chain(id);
        change.execute(
            &format!("DELETE FROM {table} WHERE owner = ?{columns}"),
            rusqlite::params_from_iter(values),
        )?;
        let (kind, names) = match table {
            "list" => (list::GONE, [&id[1], &id[2], ""]),
            "history" if id[1] == Kind::Watch.name() => (Kind::Watch.gone(), [&id[2], &id[3], ""]),
            "history" => (Kind::Read.gone(), [&id[2], &id[3], ""]),
            "categories" => (categories::GONE, [id[1].as_str(), "", ""]),
            "category_items" => (categories::GONE_ITEM, [&*id[1], &id[2], &id[3]]),
            "series_groups" => (groups::GONE, [id[0].as_str(), "", ""]),
            _ => return Ok(()),
        };
        let profile = if table == "series_groups" { "" } else { &id[0] };
        change
            .execute(
                "INSERT OR REPLACE INTO gone VALUES (?, ?, ?, ?, ?, ?, ?)",
                params![
                    self.owner,
                    profile,
                    kind,
                    names[0],
                    names[1],
                    names[2],
                    stamp()
                ],
            )
            .map(drop)
    }
}

fn put(
    change: &Transaction<'_>,
    table: &str,
    row: &[(String, Value)],
    synced: bool,
) -> rusqlite::Result<()> {
    let names: Vec<&str> = row.iter().map(|(name, _)| name.as_str()).collect();
    let marks = vec!["?"; names.len()].join(", ");
    let values = row.iter().map(|(name, value)| {
        if synced && name == "waiting" {
            Value::Integer(stamp())
        } else {
            value.clone()
        }
    });
    change
        .execute(
            &format!(
                "INSERT OR REPLACE INTO {table} ({}) VALUES ({marks})",
                names.join(", ")
            ),
            rusqlite::params_from_iter(values),
        )
        .map(drop)
}

#[cfg(test)]
mod tests {
    use base::models::{MediaItem, MediaType, WatchStatus};

    use super::*;
    use crate::test_library;

    #[test]
    fn goes_back_to_exactly_what_was_there() {
        let library = test_library("me");
        let add = |id: &str, status| {
            let item = MediaItem::new("s", MediaType::Anime, id, id);
            library.add_to_list(&item, status).unwrap();
        };
        add("a", Some(WatchStatus::Watching));
        add("b", None);
        let category = library.add_category("A", None).unwrap().unwrap().id;
        library.put_in_category(&category, "s", "a", true).unwrap();
        let (list, categories) = (library.list().unwrap(), library.category_items().unwrap());
        let before = Before::remember(&library.store, "me").unwrap();
        add("a", Some(WatchStatus::Dropped));
        add("c", None);
        library.remove_from_list(&[("s", "a")]).unwrap();
        library.add_category("B", None).unwrap();
        before.go_back(&library.store).unwrap();
        assert_eq!(library.list().unwrap(), list);
        assert_eq!(library.category_items().unwrap(), categories);
        assert_eq!(library.categories().unwrap().len(), 1);
        let gone = library
            .store
            .read(|database| library.is_gone(database, list::GONE, ["s", "c", ""]));
        assert!(gone.unwrap().is_some(), "the server may have it already");
    }
}
