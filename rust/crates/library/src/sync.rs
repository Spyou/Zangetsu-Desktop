//! Sends what waits on this PC, then takes what other devices changed.
//!
//! - My List: the server counts a version up with every change and keeps the
//!   deletions, so only what is new has to be read.
//! - History: the newest entry wins. An entry missing on the server never
//!   deletes one here, because the server may just be new.
//! - Categories and groups: the server's are taken, except for what waits here.

use std::collections::{BTreeMap, HashMap, HashSet};

use account::cloud::{self, Cloud, Session};
use base::{
    models::MediaItem,
    store::{
        self,
        rusqlite::{self, OptionalExtension, Transaction, params},
    },
};
use serde_json::{Value, json};

use crate::{
    Library, all, categories, from_json,
    groups::{self, Group},
    history::{Entry, Kind, Read, Watched},
    list, now_ms, stamp, to_json,
};

const PAGE: usize = 500;
const HISTORY_PAGE: usize = 200;
/// Rows in one request.
const BATCH: usize = 200;

#[derive(Debug)]
pub enum Error {
    /// Try again later, or after the person unlocks or signs in.
    Cloud(cloud::Error),
    Store(store::Error),
}

pub type Result<T> = std::result::Result<T, Error>;

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Cloud(error) => error.fmt(f),
            Self::Store(error) => error.fmt(f),
        }
    }
}

impl std::error::Error for Error {}

impl From<cloud::Error> for Error {
    fn from(error: cloud::Error) -> Self {
        Self::Cloud(error)
    }
}

impl From<store::Error> for Error {
    fn from(error: store::Error) -> Self {
        Self::Store(error)
    }
}

/// One row was refused. The others can still be sent.
fn is_about_one_row(error: &cloud::Error) -> bool {
    matches!(error, cloud::Error::Refused { .. })
}

fn text<'v>(row: &'v Value, name: &str) -> &'v str {
    row[name].as_str().unwrap_or_default()
}

/// Headers come as an object, or as text with JSON inside.
fn headers(row: &Value) -> Value {
    match &row["cover_headers"] {
        Value::String(text) => serde_json::from_str(text).unwrap_or_default(),
        value @ Value::Object(_) => value.clone(),
        _ => Value::Null,
    }
}

/// The server's side of an entry of the history.
trait Row: Entry {
    const TABLE: &'static str;
    const TIME: &'static str;
    fn to_row(&self) -> Value;
    fn from_row(row: &Value) -> Option<Self>;
    /// Keeps what only this PC knows.
    fn keep_local(&mut self, old: &Self);
}

impl Row for Watched {
    const TABLE: &'static str = "history";
    const TIME: &'static str = "updated_at";

    fn to_row(&self) -> Value {
        json!({
            "source_id": self.source_id,
            "show_id": self.show_id,
            "show_title": self.show_title,
            "cover": self.cover,
            "cover_headers": self.cover_headers,
            "show_url": self.show_url,
            "category": self.category,
            "episode_id": self.episode_id,
            "episode_number": self.episode_number,
            "episode_url": self.episode_url,
            "position_ms": self.position_ms,
            "duration_ms": self.duration_ms,
            "updated_at": self.updated_at,
            "mal_id": self.mal_id.map(|id| id.to_string()),
        })
    }

    fn from_row(row: &Value) -> Option<Self> {
        let mal_id = &row["mal_id"];
        Some(Self {
            source_id: row["source_id"].as_str()?.into(),
            show_id: row["show_id"].as_str()?.into(),
            show_title: text(row, "show_title").into(),
            cover: row["cover"].as_str().map(str::to_owned),
            cover_headers: serde_json::from_value(headers(row)).ok().flatten(),
            thumbnail: None,
            show_url: text(row, "show_url").into(),
            category: row["category"].as_str().unwrap_or("sub").into(),
            episode_id: text(row, "episode_id").into(),
            episode_number: row["episode_number"].as_f64(),
            episode_url: text(row, "episode_url").into(),
            position_ms: row["position_ms"].as_i64().unwrap_or(0),
            duration_ms: row["duration_ms"].as_i64().unwrap_or(0),
            updated_at: row["updated_at"].as_i64().unwrap_or(0),
            mal_id: mal_id.as_i64().or_else(|| mal_id.as_str()?.parse().ok()),
        })
    }

    fn keep_local(&mut self, old: &Self) {
        // The picture is of the episode, so it must be the same one.
        if old.episode_id == self.episode_id {
            self.thumbnail.clone_from(&old.thumbnail);
        }
    }
}

impl Row for Read {
    const TABLE: &'static str = "reading_history";
    const TIME: &'static str = "updated_ms";

    fn to_row(&self) -> Value {
        json!({
            "source_id": self.source_id,
            "show_id": self.show_id,
            "title": self.title,
            "cover": self.cover,
            "chapter_id": self.chapter_id,
            "chapter_number": self.chapter_number,
            "chapter_url": self.chapter_url,
            "pos": self.pos,
            "total": self.total,
            "updated_ms": self.updated_ms,
            "type": self.kind,
        })
    }

    fn from_row(row: &Value) -> Option<Self> {
        Some(Self {
            source_id: row["source_id"].as_str()?.into(),
            show_id: row["show_id"].as_str()?.into(),
            show_url: None,
            title: text(row, "title").into(),
            cover: row["cover"].as_str().map(str::to_owned),
            chapter_id: text(row, "chapter_id").into(),
            chapter_number: row["chapter_number"].as_f64(),
            chapter_url: text(row, "chapter_url").into(),
            pos: row["pos"].as_i64().unwrap_or(0),
            total: row["total"].as_i64().unwrap_or(0),
            updated_ms: row["updated_ms"].as_i64().unwrap_or(0),
            kind: serde_json::from_value(row["type"].clone())
                .unwrap_or(base::models::MediaType::Manga),
            mal_id: None,
        })
    }

    fn keep_local(&mut self, old: &Self) {
        self.show_url.clone_from(&old.show_url);
        self.mal_id = old.mal_id;
    }
}

/// One job for one account and profile. Run only one at a time.
pub struct Sync<'c, 'a> {
    library: Library,
    session: Session<'c, 'a>,
}

type Filters = Vec<(&'static str, String)>;

impl<'c, 'a> Sync<'c, 'a> {
    /// `None` when these things belong to a guest or to another account.
    pub fn new(library: &Library, cloud: &'c Cloud<'a>) -> Option<Self> {
        let session = cloud.session().ok()?;
        (session.owner == library.who.owner).then(|| Self {
            library: library.clone(),
            session,
        })
    }

    /// Says whether something here changed.
    pub fn run(&self) -> Result<bool> {
        self.send()?;
        self.fetch()
    }

    fn table(&self, name: &str) -> String {
        if self.library.who.profile == "default" {
            name.into()
        } else {
            format!("profile_{name}")
        }
    }

    fn scope(&self) -> &str {
        match self.library.who.profile.as_str() {
            "default" => "",
            profile => profile,
        }
    }

    fn mine(&self, more: &[(&'static str, &str)]) -> Filters {
        let mut filters = vec![("user_key", format!("eq.{}", self.session.owner))];
        if !self.scope().is_empty() {
            filters.push(("profile_id", format!("eq.{}", self.scope())));
        }
        filters.extend(
            more.iter()
                .map(|(name, value)| (*name, (*value).to_owned())),
        );
        filters
    }

    fn select(&self, table: &str, filters: &Filters) -> cloud::Result<Vec<Value>> {
        self.session.select(table, &borrowed(filters))
    }

    fn row(&self, mut row: Value) -> Value {
        row["user_key"] = self.session.owner.as_str().into();
        if !self.scope().is_empty() {
            row["profile_id"] = self.scope().into();
        }
        row
    }

    /// Sends many rows at once. When the server refuses, it sends them one by
    /// one, so that a single odd row can't hold up the others. Gives the
    /// numbers of the refused ones with the reason.
    fn upsert(&self, table: &str, rows: &[Value]) -> cloud::Result<Vec<(usize, cloud::Error)>> {
        let mut refused = Vec::new();
        for (batch, part) in rows.chunks(BATCH).enumerate() {
            match self.session.upsert(table, &part.into()) {
                Ok(()) => {}
                Err(error) if is_about_one_row(&error) => {
                    for (index, row) in part.iter().enumerate() {
                        match self.session.upsert(table, row) {
                            Ok(()) => {}
                            Err(error) if is_about_one_row(&error) => {
                                refused.push((batch * BATCH + index, error));
                            }
                            Err(error) => return Err(error),
                        }
                    }
                }
                Err(error) => return Err(error),
            }
        }
        Ok(refused)
    }

    pub fn send(&self) -> Result<()> {
        self.send_gone()?;
        self.send_list()?;
        self.send_history::<Watched>()?;
        self.send_history::<Read>()?;
        self.send_categories()?;
        self.send_category_items()?;
        self.send_groups()
    }

    fn send_gone(&self) -> Result<()> {
        type Gone = (String, String, [String; 3], i64);
        let who = &self.library.who;
        let gone: Vec<Gone> = self.library.store.read(|database| {
            all(
                database,
                "SELECT profile, kind, a, b, c, at FROM gone
                 WHERE owner = ? AND profile IN (?, '') ORDER BY at",
                [&who.owner, &who.profile],
                |row| {
                    let names = [row.get(2)?, row.get(3)?, row.get(4)?];
                    Ok((row.get(0)?, row.get(1)?, names, row.get(5)?))
                },
            )
        })?;
        for (profile, kind, [a, b, c], at) in gone {
            let answer = self.delete_row(&kind, [&a, &b, &c], at);
            if let Err(error) = answer {
                if is_about_one_row(&error) {
                    continue;
                }
                return Err(error.into());
            }
            self.library.store.write(|change| {
                change.execute(
                    "DELETE FROM gone WHERE owner = ? AND profile = ? AND kind = ?
                     AND a = ? AND b = ? AND c = ? AND at = ?",
                    params![who.owner, profile, kind, a, b, c, at],
                )
            })?;
        }
        Ok(())
    }

    fn delete_row(&self, kind: &str, [a, b, c]: [&str; 3], at: i64) -> cloud::Result<()> {
        let is = |value: &str| format!("eq.{value}");
        let (table, filters) = match kind {
            list::GONE => (
                self.table("mylist"),
                self.mine(&[("source_id", &is(a)), ("item_id", &is(b))]),
            ),
            categories::GONE => (self.table("list_categories"), self.mine(&[("id", &is(a))])),
            categories::GONE_ITEM => (
                self.table("mylist_categories"),
                self.mine(&[
                    ("category_id", &is(a)),
                    ("source_id", &is(b)),
                    ("item_id", &is(c)),
                ]),
            ),
            groups::GONE => (
                "mylist_series_groups".into(),
                vec![("user_key", is(&self.session.owner)), ("id", is(a))],
            ),
            _ => {
                let (table, time) = if kind == Kind::Watch.gone() {
                    (Watched::TABLE, Watched::TIME)
                } else {
                    (Read::TABLE, Read::TIME)
                };
                // What another device saved after the deletion stays.
                let mut filters = self.mine(&[(time, &format!("lte.{}", at / 1000))]);
                if !a.is_empty() {
                    filters.extend([("source_id", is(a)), ("show_id", is(b))]);
                } else if !c.is_empty() {
                    filters.push(("type", is(c)));
                }
                (self.table(table), filters)
            }
        };
        self.session.delete(&table, &borrowed(&filters))
    }

    /// Marks rows as sent, unless they were changed again meanwhile.
    fn sent(&self, table: &str, keys: &[(Vec<String>, i64)], columns: &[&str]) -> Result<()> {
        let mut sql = format!("UPDATE {table} SET waiting = 0 WHERE owner = ? AND waiting = ?");
        for column in columns {
            sql += &format!(" AND {column} = ?");
        }
        self.library.store.write(|change| {
            let mut update = change.prepare_cached(&sql)?;
            for (key, waiting) in keys {
                let mut values: Vec<&dyn rusqlite::ToSql> = vec![&self.library.who.owner, waiting];
                values.extend(key.iter().map(|part| part as &dyn rusqlite::ToSql));
                update.execute(&values[..])?;
            }
            Ok(())
        })?;
        Ok(())
    }

    fn send_list(&self) -> Result<()> {
        let who = &self.library.who;
        let waiting: Vec<(String, Option<String>, i64)> = self.library.store.read(|database| {
            all(
                database,
                "SELECT data, status, waiting FROM list
                 WHERE owner = ? AND profile = ? AND waiting",
                [&who.owner, &who.profile],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
        })?;
        // Rows of one request need the same columns. One without a status
        // doesn't mention it, so that it can't delete the server's.
        for with_status in [true, false] {
            let (mut rows, mut keys) = (Vec::new(), Vec::new());
            for (data, status, waiting) in &waiting {
                let Some(item) =
                    from_json::<MediaItem>(data).filter(|_| status.is_some() == with_status)
                else {
                    continue;
                };
                let mut row = self.row(json!({
                    "source_id": item.source_id,
                    "item_id": item.id,
                    "title": item.title,
                    "cover": item.cover,
                    "cover_headers": item.cover_headers,
                    "url": item.url,
                    "type": item.kind,
                    "added_at": item.saved_at_ms.unwrap_or_else(now_ms),
                }));
                if with_status {
                    row["status"] = status.as_deref().into();
                }
                rows.push(row);
                keys.push((vec![who.profile.clone(), item.source_id, item.id], *waiting));
            }
            let refused = self.upsert(&self.table("mylist"), &rows)?;
            let keys = without(keys, &refused);
            self.sent("list", &keys, &["profile", "source", "item"])?;
        }
        Ok(())
    }

    fn send_history<E: Row>(&self) -> Result<()> {
        let who = &self.library.who;
        let waiting: Vec<(String, i64)> = self.library.store.read(|database| {
            all(
                database,
                "SELECT data, waiting FROM history
                 WHERE owner = ? AND profile = ? AND kind = ? AND waiting",
                [&who.owner, &who.profile, E::KIND.name()],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
        })?;
        let waiting: Vec<(E, i64)> = waiting
            .into_iter()
            .filter_map(|(data, waiting)| Some((from_json(&data)?, waiting)))
            .collect();
        if waiting.is_empty() {
            return Ok(());
        }
        let times = self.times::<E>(&waiting)?;
        let (mut rows, mut keys) = (Vec::new(), Vec::new());
        for (entry, waiting) in waiting {
            let id = (entry.source().to_owned(), entry.item().to_owned());
            if times.get(&id).is_some_and(|time| *time > entry.updated()) {
                // Another device went on later.
                let filters = self.mine(&[
                    ("source_id", &format!("eq.{}", id.0)),
                    ("show_id", &format!("eq.{}", id.1)),
                ]);
                let newer = self.select(&self.table(E::TABLE), &filters)?;
                self.take_history::<E>(&newer)?;
                continue;
            }
            let mut row = self.row(entry.to_row());
            // This table has whole numbers only, unlike the default profile's.
            if !self.scope().is_empty()
                && row["episode_number"]
                    .as_f64()
                    .is_some_and(|number| number.fract() != 0.0)
            {
                row["episode_number"] = Value::Null;
            } else if let Some(number) = row["episode_number"].as_f64()
                && number.fract() == 0.0
            {
                row["episode_number"] = (number as i64).into();
            }
            rows.push(row);
            keys.push((
                vec![who.profile.clone(), E::KIND.name().into(), id.0, id.1],
                waiting,
            ));
        }
        let refused = self.upsert(&self.table(E::TABLE), &rows)?;
        let keys = without(keys, &refused);
        self.sent("history", &keys, &["profile", "kind", "source", "item"])
    }

    /// When the server's entries were saved.
    fn times<E: Row>(&self, entries: &[(E, i64)]) -> Result<HashMap<(String, String), i64>> {
        let columns = format!("source_id,show_id,{}", E::TIME);
        let mut rows = Vec::new();
        if entries.len() <= 10 {
            for (entry, _) in entries {
                rows.extend(self.select(
                    &self.table(E::TABLE),
                    &self.mine(&[
                        ("select", &columns),
                        ("source_id", &format!("eq.{}", entry.source())),
                        ("show_id", &format!("eq.{}", entry.item())),
                    ]),
                )?);
            }
        } else {
            rows = self.pages(E::TABLE, &columns, "source_id,show_id")?;
        }
        Ok(rows
            .iter()
            .map(|row| {
                let id = (text(row, "source_id").into(), text(row, "show_id").into());
                (id, row[E::TIME].as_i64().unwrap_or(0))
            })
            .collect())
    }

    /// A whole table. Ordered by its key, so that no row is missed.
    fn pages(&self, table: &str, columns: &str, order: &str) -> Result<Vec<Value>> {
        let mut rows = Vec::new();
        loop {
            let page = self.select(
                &self.table(table),
                &self.mine(&[
                    ("select", columns),
                    ("order", order),
                    ("limit", &PAGE.to_string()),
                    ("offset", &rows.len().to_string()),
                ]),
            )?;
            let last = page.len() < PAGE;
            rows.extend(page);
            if last {
                return Ok(rows);
            }
        }
    }

    fn send_categories(&self) -> Result<()> {
        let who = &self.library.who;
        let waiting: Vec<(String, String, i64, i64)> = self.library.store.read(|database| {
            all(
                database,
                "SELECT id, name, position, waiting FROM categories
                 WHERE owner = ? AND profile = ? AND waiting",
                [&who.owner, &who.profile],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
            )
        })?;
        let rows: Vec<Value> = waiting
            .iter()
            .map(|(id, name, position, _)| {
                self.row(json!({ "id": id, "name": name, "position": position }))
            })
            .collect();
        let refused = self.upsert(&self.table("list_categories"), &rows)?;
        for (index, error) in &refused {
            // Another device made one with the same name: use that one.
            if matches!(error, cloud::Error::Refused { code, .. } if code == "23505") {
                let (id, name, ..) = &waiting[*index];
                self.join_category(id, name)?;
            }
        }
        let keys = waiting
            .into_iter()
            .map(|(id, _, _, waiting)| (vec![who.profile.clone(), id], waiting))
            .collect();
        self.sent("categories", &without(keys, &refused), &["profile", "id"])
    }

    fn join_category(&self, old: &str, name: &str) -> Result<()> {
        let who = &self.library.who;
        let rows = self.select(
            &self.table("list_categories"),
            &self.mine(&[("name", &format!("eq.{name}"))]),
        )?;
        let Some(row) = rows.first() else {
            return Ok(());
        };
        let id = text(row, "id");
        if id.is_empty() || id == old {
            return Ok(());
        }
        self.library.store.write(|change| {
            change.execute(
                "INSERT OR IGNORE INTO category_items
                 SELECT owner, profile, ?, source, item, ? FROM category_items
                 WHERE owner = ? AND profile = ? AND category = ?",
                params![id, stamp(), who.owner, who.profile, old],
            )?;
            change.execute(
                "INSERT OR IGNORE INTO categories
                 SELECT owner, profile, ?, name, ?, kind, 0 FROM categories
                 WHERE owner = ? AND profile = ? AND id = ?",
                params![
                    id,
                    row["position"].as_i64().unwrap_or(0),
                    who.owner,
                    who.profile,
                    old
                ],
            )?;
            self.library.drop_category(change, old)
        })?;
        Ok(())
    }

    fn send_category_items(&self) -> Result<()> {
        let who = &self.library.who;
        // Only those whose category the server has.
        let waiting: Vec<([String; 3], i64)> = self.library.store.read(|database| {
            all(
                database,
                "SELECT i.category, i.source, i.item, i.waiting FROM category_items AS i
                 JOIN categories AS c ON c.owner = i.owner AND c.profile = i.profile
                     AND c.id = i.category AND c.waiting = 0
                 WHERE i.owner = ? AND i.profile = ? AND i.waiting",
                [&who.owner, &who.profile],
                |row| Ok(([row.get(0)?, row.get(1)?, row.get(2)?], row.get(3)?)),
            )
        })?;
        let rows: Vec<Value> = waiting
            .iter()
            .map(|([category, source, item], _)| {
                self.row(json!({
                    "category_id": category, "source_id": source, "item_id": item,
                }))
            })
            .collect();
        let refused = self.upsert(&self.table("mylist_categories"), &rows)?;
        let keys = waiting
            .into_iter()
            .map(|(names, waiting)| {
                let mut key = vec![who.profile.clone()];
                key.extend(names);
                (key, waiting)
            })
            .collect();
        self.sent(
            "category_items",
            &without(keys, &refused),
            &["profile", "category", "source", "item"],
        )
    }

    fn send_groups(&self) -> Result<()> {
        let waiting: Vec<(String, i64)> = self.library.store.read(|database| {
            all(
                database,
                "SELECT data, waiting FROM series_groups WHERE owner = ? AND waiting",
                [&self.library.who.owner],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
        })?;
        let (mut rows, mut keys) = (Vec::new(), Vec::new());
        for (data, waiting) in waiting {
            let Some(group) = from_json::<Group>(&data) else {
                continue;
            };
            let mut row = json!(group);
            row["user_key"] = self.session.owner.as_str().into();
            rows.push(row);
            keys.push((vec![group.id], waiting));
        }
        let refused = self.upsert("mylist_series_groups", &rows)?;
        self.sent("series_groups", &without(keys, &refused), &["id"])
    }

    /// Says whether something here changed.
    pub fn fetch(&self) -> Result<bool> {
        let mut changed = self.fetch_list()?;
        changed |= self.fetch_history::<Watched>()?;
        changed |= self.fetch_history::<Read>()?;
        changed |= self.fetch_categories()?;
        changed |= self.fetch_groups()?;
        self.set("fetched", now_ms())?;
        Ok(changed)
    }

    /// Milliseconds since 1970, for "only when it is old" and the settings.
    pub fn last_fetch(&self) -> Option<i64> {
        self.get("fetched").ok().flatten()
    }

    fn get(&self, key: &str) -> Result<Option<i64>> {
        let who = &self.library.who;
        Ok(self.library.store.read(|database| {
            database
                .query_row(
                    "SELECT value FROM sync WHERE owner = ? AND profile = ? AND key = ?",
                    [&who.owner, &who.profile, key],
                    |row| row.get(0),
                )
                .optional()
        })?)
    }

    fn set(&self, key: &str, value: i64) -> Result<()> {
        let who = &self.library.who;
        self.library.store.write(|change| {
            change.execute(
                "INSERT OR REPLACE INTO sync VALUES (?, ?, ?, ?)",
                params![who.owner, who.profile, key, value],
            )
        })?;
        Ok(())
    }

    /// The server counts this up with every change of the list.
    fn list_version(&self) -> cloud::Result<i64> {
        let rows = self.select(
            "mylist_sync_clock",
            &vec![
                ("select", "version".into()),
                ("user_key", format!("eq.{}", self.session.owner)),
                ("profile_scope", format!("eq.{}", self.scope())),
            ],
        )?;
        Ok(rows
            .first()
            .and_then(|row| row["version"].as_i64())
            .unwrap_or(0))
    }

    /// Rows with `column` after `after`, up to and with `until`.
    fn range(
        &self,
        table: &str,
        mut filters: Filters,
        column: &'static str,
        mut after: i64,
        until: i64,
    ) -> cloud::Result<Vec<Value>> {
        filters.extend([
            ("order", column.to_owned()),
            ("limit", PAGE.to_string()),
            (column, format!("lte.{until}")),
        ]);
        let mut rows = Vec::new();
        loop {
            let mut filters = filters.clone();
            filters.push((column, format!("gt.{after}")));
            let page = self.select(table, &filters)?;
            let last = page.len() < PAGE;
            after = page
                .last()
                .and_then(|row| row[column].as_i64())
                .unwrap_or(after);
            rows.extend(page);
            if last {
                return Ok(rows);
            }
        }
    }

    /// The server's changes after one version, the oldest first. A deletion is
    /// a row without a title.
    fn list_changes(&self, after: i64, until: i64) -> cloud::Result<Vec<Value>> {
        if until <= after {
            return Ok(Vec::new());
        }
        let mut changes = self.range(
            &self.table("mylist"),
            self.mine(&[]),
            "sync_version",
            after,
            until,
        )?;
        let gone: Filters = vec![
            ("user_key", format!("eq.{}", self.session.owner)),
            ("profile_scope", format!("eq.{}", self.scope())),
        ];
        changes.extend(self.range("mylist_sync_tombstones", gone, "sync_version", after, until)?);
        changes.sort_by_key(|row| row["sync_version"].as_i64());
        Ok(changes)
    }

    fn fetch_list(&self) -> Result<bool> {
        let known = self.get("list")?;
        let version = self.list_version()?;
        if known == Some(version) {
            return Ok(false);
        }
        if let Some(known) = known.filter(|known| *known < version) {
            let changes = self.list_changes(known, version)?;
            self.take_list(&changes, false, version)?;
            return Ok(true);
        }
        // The first time, or the server started over: read everything.
        let newest = self.select(
            &self.table("mylist"),
            &self.mine(&[
                ("select", "sync_id"),
                ("order", "sync_id.desc"),
                ("limit", "1"),
            ]),
        )?;
        let newest = newest.first().and_then(|row| row["sync_id"].as_i64());
        let mut rows = self.range(
            &self.table("mylist"),
            self.mine(&[]),
            "sync_id",
            0,
            newest.unwrap_or(0),
        )?;
        // What changed while reading.
        let until = self.list_version()?;
        rows.extend(self.list_changes(version, until)?);
        rows.sort_by_key(|row| row["sync_version"].as_i64());
        self.take_list(&rows, true, until)?;
        Ok(true)
    }

    fn take_list(&self, rows: &[Value], everything: bool, version: i64) -> Result<()> {
        let who = self.library.who.clone();
        self.session.check()?;
        self.library.store.write(|change| {
            let mut last: BTreeMap<(&str, &str), &Value> = BTreeMap::new();
            for row in rows {
                last.insert((text(row, "source_id"), text(row, "item_id")), row);
            }
            last.retain(|_, row| row["title"].is_string());
            for row in rows {
                let (source, item) = (text(row, "source_id"), text(row, "item_id"));
                if !last.contains_key(&(source, item)) {
                    change.execute(
                        "DELETE FROM list WHERE owner = ? AND profile = ? AND source = ?
                         AND item = ? AND waiting = 0",
                        [&who.owner, &who.profile, source, item],
                    )?;
                }
            }
            for ((source, item), row) in &last {
                self.take_item(change, source, item, row)?;
            }
            if everything {
                let here: Vec<(String, String)> = all(
                    change,
                    "SELECT source, item FROM list WHERE owner = ? AND profile = ? AND waiting = 0",
                    [&who.owner, &who.profile],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )?;
                for (source, item) in here {
                    if !last.contains_key(&(source.as_str(), item.as_str())) {
                        change.execute(
                            "DELETE FROM list WHERE owner = ? AND profile = ? AND source = ?
                             AND item = ?",
                            [&who.owner, &who.profile, &source, &item],
                        )?;
                    }
                }
            }
            change
                .execute(
                    "INSERT OR REPLACE INTO sync VALUES (?, ?, 'list', ?)",
                    params![who.owner, who.profile, version],
                )
                .map(drop)
        })?;
        Ok(())
    }

    fn take_item(
        &self,
        change: &Transaction<'_>,
        source: &str,
        item: &str,
        row: &Value,
    ) -> rusqlite::Result<()> {
        let who = &self.library.who;
        if self
            .library
            .is_gone(change, list::GONE, [source, item, ""])?
            .is_some()
        {
            return Ok(());
        }
        let old: Option<(String, Option<String>, i64)> = change
            .prepare_cached(
                "SELECT data, status, waiting FROM list
                 WHERE owner = ? AND profile = ? AND source = ? AND item = ?",
            )?
            .query_row([&who.owner, &who.profile, source, item], |row| {
                Ok((row.get(0)?, row.get(1)?, row.get(2)?))
            })
            .optional()?;
        if old.as_ref().is_some_and(|(.., waiting)| *waiting != 0) {
            return Ok(());
        }
        // Keep what the server doesn't store, such as the score.
        let mut data: Value = old
            .as_ref()
            .and_then(|(data, ..)| from_json(data))
            .unwrap_or_else(|| json!({}));
        for (name, column) in [
            ("id", "item_id"),
            ("sourceId", "source_id"),
            ("title", "title"),
            ("cover", "cover"),
            ("url", "url"),
            ("type", "type"),
        ] {
            data[name] = row[column].clone();
        }
        data["coverHeaders"] = headers(row);
        if data["savedAtMs"].is_null() {
            data["savedAtMs"] = row["added_at"].as_i64().filter(|time| *time != 0).into();
        }
        let status = row["status"].as_str();
        let here = old.and_then(|(_, status, _)| status);
        // The server never heard of this one's status.
        let waiting = if status.is_none() && here.is_some() {
            stamp()
        } else {
            0
        };
        change
            .execute(
                "INSERT OR REPLACE INTO list VALUES (?, ?, ?, ?, ?, ?, ?)",
                params![
                    who.owner,
                    who.profile,
                    source,
                    item,
                    to_json(&data)?,
                    status.or(here.as_deref()),
                    waiting
                ],
            )
            .map(drop)
    }

    fn fetch_history<E: Row>(&self) -> Result<bool> {
        let (rows, changed) = self.history_page::<E>(0)?;
        let key = format!("{}.read", E::TABLE);
        let before = self.get(&key)?.unwrap_or(0);
        self.set(&key, before.max(rows as i64))?;
        Ok(changed)
    }

    /// Reads older entries, when the person scrolls to the end of the history.
    /// Says whether there may be more.
    pub fn fetch_older(&self, kind: Kind) -> Result<bool> {
        match kind {
            Kind::Watch => self.older::<Watched>(),
            Kind::Read => self.older::<Read>(),
        }
    }

    fn older<E: Row>(&self) -> Result<bool> {
        let key = format!("{}.read", E::TABLE);
        let before = self.get(&key)?.unwrap_or(0);
        let (rows, _) = self.history_page::<E>(before)?;
        self.set(&key, before + rows as i64)?;
        Ok(rows == HISTORY_PAGE)
    }

    fn history_page<E: Row>(&self, offset: i64) -> Result<(usize, bool)> {
        let rows = self.select(
            &self.table(E::TABLE),
            &self.mine(&[
                ("order", &format!("{}.desc,source_id,show_id", E::TIME)),
                ("limit", &HISTORY_PAGE.to_string()),
                ("offset", &offset.to_string()),
            ]),
        )?;
        Ok((rows.len(), self.take_history::<E>(&rows)?))
    }

    fn take_history<E: Row>(&self, rows: &[Value]) -> Result<bool> {
        let who = &self.library.who;
        self.session.check()?;
        Ok(self.library.store.write(|change| {
            let mut changed = false;
            for mut entry in rows.iter().filter_map(E::from_row) {
                let names = [entry.source(), entry.item(), ""];
                let gone = self.library.is_gone(change, E::KIND.gone(), names)?;
                if gone.is_some_and(|at| at / 1000 >= entry.updated()) {
                    continue;
                }
                let old: Option<(String, i64)> = change
                    .prepare_cached(
                        "SELECT data, updated FROM history WHERE owner = ? AND profile = ?
                         AND kind = ? AND source = ? AND item = ?",
                    )?
                    .query_row(
                        [
                            &who.owner,
                            &who.profile,
                            E::KIND.name(),
                            entry.source(),
                            entry.item(),
                        ],
                        |row| Ok((row.get(0)?, row.get(1)?)),
                    )
                    .optional()?;
                if let Some((data, updated)) = old {
                    if updated >= entry.updated() {
                        continue;
                    }
                    if let Some(old) = from_json(&data) {
                        entry.keep_local(&old);
                    }
                }
                self.library.put_history(change, &entry, 0)?;
                changed = true;
            }
            Ok(changed)
        })?)
    }

    fn fetch_categories(&self) -> Result<bool> {
        let who = &self.library.who;
        let categories = self.pages("list_categories", "id,name,position", "id")?;
        let items = self.pages(
            "mylist_categories",
            "category_id,source_id,item_id",
            "category_id,source_id,item_id",
        )?;
        self.session.check()?;
        let before = (self.library.categories()?, self.library.category_items()?);
        self.library.store.write(|change| {
            let mut known = HashSet::new();
            for row in &categories {
                let (id, name) = (text(row, "id"), text(row, "name"));
                let gone = self
                    .library
                    .is_gone(change, categories::GONE, [id, "", ""])?;
                if id.is_empty() || name.is_empty() || gone.is_some() {
                    continue;
                }
                known.insert(id);
                change.execute(
                    "INSERT INTO categories VALUES (?, ?, ?, ?, ?, NULL, 0)
                     ON CONFLICT DO UPDATE SET name = excluded.name, position = excluded.position
                     WHERE waiting = 0",
                    params![
                        who.owner,
                        who.profile,
                        id,
                        name,
                        row["position"].as_i64().unwrap_or(0)
                    ],
                )?;
            }
            let here: Vec<String> = all(
                change,
                "SELECT id FROM categories WHERE owner = ? AND profile = ? AND waiting = 0",
                [&who.owner, &who.profile],
                |row| row.get(0),
            )?;
            for id in here.iter().filter(|id| !known.contains(id.as_str())) {
                self.library.drop_category(change, id)?;
            }
            change.execute(
                "DELETE FROM category_items WHERE owner = ? AND profile = ? AND waiting = 0",
                [&who.owner, &who.profile],
            )?;
            for row in &items {
                let names = [
                    text(row, "category_id"),
                    text(row, "source_id"),
                    text(row, "item_id"),
                ];
                if !known.contains(names[0])
                    || self
                        .library
                        .is_gone(change, categories::GONE_ITEM, names)?
                        .is_some()
                {
                    continue;
                }
                change.execute(
                    "INSERT OR IGNORE INTO category_items VALUES (?, ?, ?, ?, ?, 0)",
                    [&who.owner, &who.profile, names[0], names[1], names[2]],
                )?;
            }
            Ok(())
        })?;
        Ok(before != (self.library.categories()?, self.library.category_items()?))
    }

    fn fetch_groups(&self) -> Result<bool> {
        let rows = match self.select(
            "mylist_series_groups",
            &vec![("user_key", format!("eq.{}", self.session.owner))],
        ) {
            Ok(rows) => rows,
            // An older server doesn't have this table. Keep ours.
            Err(cloud::Error::Refused { .. }) => return Ok(false),
            Err(error) => return Err(error.into()),
        };
        self.session.check()?;
        let owner = &self.library.who.owner;
        let before = self.library.groups()?;
        self.library.store.write(|change| {
            change.execute(
                "DELETE FROM series_groups WHERE owner = ? AND waiting = 0",
                [owner],
            )?;
            for row in rows {
                let Ok(group) = serde_json::from_value::<Group>(row) else {
                    continue;
                };
                let skip: bool = change.query_row(
                    "SELECT EXISTS (SELECT 1 FROM series_groups WHERE owner = ?1 AND id = ?2)
                         OR EXISTS (SELECT 1 FROM gone WHERE owner = ?1 AND kind = ?3 AND a = ?2)",
                    [owner, &group.id, groups::GONE],
                    |row| row.get(0),
                )?;
                if !skip {
                    self.library.put_group(change, &group, 0)?;
                }
            }
            Ok(())
        })?;
        Ok(before != self.library.groups()?)
    }
}

fn borrowed(filters: &Filters) -> Vec<(&str, &str)> {
    filters
        .iter()
        .map(|(name, value)| (*name, value.as_str()))
        .collect()
}

fn without<T>(mut keys: Vec<T>, refused: &[(usize, cloud::Error)]) -> Vec<T> {
    for (index, _) in refused.iter().rev() {
        keys.remove(*index);
    }
    keys
}

#[cfg(test)]
mod tests;
