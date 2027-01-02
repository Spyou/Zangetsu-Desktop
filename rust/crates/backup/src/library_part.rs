//! My List, history, positions and categories, as the phones save them: by a
//! name such as `source::title`, with `p:profile::` in front.

use std::collections::HashMap;

use base::{
    settings::Settings,
    store::{
        Store,
        rusqlite::{Connection, OptionalExtension, Result as Sql, Transaction, params},
    },
};
use library::{
    list::{scope, scoped, short},
    stamp,
};
use serde_json::{Map, Value, json};

use crate::{Result, join, kept_key};

pub(crate) const CATEGORIES: &str = "__categories__";
/// Kept as they came, until the app uses them.
const KEPT: [&str; 4] = [
    "trackerBindings",
    "readerOverrides",
    "statsActivity",
    "readPositions",
];

/// A file of this PC means nothing on another device.
fn is_local(name: &str) -> bool {
    ["local:file", "local:manga", "local:novel"]
        .iter()
        .any(|start| name.starts_with(start) || name.contains(&format!(":{start}")))
}

fn json_of(text: &str) -> Value {
    serde_json::from_str(text).unwrap_or_default()
}

fn whole(value: &Value) -> i64 {
    value
        .as_i64()
        .or_else(|| value.as_f64().map(|number| number as i64))
        .unwrap_or(0)
}

pub(crate) fn make(store: &Store, owner: &str) -> Result<Value> {
    let mut library = store.read(|database| make_from(database, owner))?;
    for name in KEPT {
        let kept: Option<Value> = Settings::new(store).get(&kept_key(owner, name));
        if let Some(kept) = kept {
            if library[name].is_null() {
                library[name] = json!({});
            }
            join(&mut library[name], &kept);
        }
    }
    Ok(library)
}

fn make_from(database: &Connection, owner: &str) -> Sql<Value> {
    let text =
        |index: usize| move |row: &base::store::rusqlite::Row<'_>| row.get::<_, String>(index);
    let mut sections: HashMap<&str, Value> = HashMap::new();
    for name in ["myList", "history"] {
        sections.insert(name, json!([]));
    }
    for name in [
        "profileMyList",
        "profileHistory",
        "readHistory",
        "readPositions",
        "listStatus",
        "listCategories",
        "resumePositions",
    ] {
        sections.insert(name, json!({}));
    }
    let mut put = |default: &'static str, other: &'static str, profile: &str, name: &str, value| {
        if profile == "default"
            && let Some(Value::Array(rows)) = sections.get_mut(default)
        {
            rows.push(value);
        } else if let Some(section) = sections.get_mut(other) {
            section[scoped(profile, name)] = value;
        }
    };

    let mut query =
        database.prepare("SELECT profile, source, item, data, status FROM list WHERE owner = ?")?;
    let mut rows = query.query([owner])?;
    while let Some(row) = rows.next()? {
        let (profile, source, item) = (text(0)(row)?, text(1)(row)?, text(2)(row)?);
        let name = format!("{source}::{item}");
        put(
            "myList",
            "profileMyList",
            &profile,
            &name,
            json_of(&text(3)(row)?),
        );
        if let Some(status) = row.get::<_, Option<String>>(4)? {
            put("", "listStatus", &profile, &name, status.into());
        }
    }

    let mut query = database
        .prepare("SELECT profile, source, item, data, kind FROM history WHERE owner = ?")?;
    let mut rows = query.query([owner])?;
    while let Some(row) = rows.next()? {
        let (profile, source, item) = (text(0)(row)?, text(1)(row)?, text(2)(row)?);
        let name = format!("{source}::{item}");
        let (default, other) = match text(4)(row)?.as_str() {
            "watch" => ("history", "profileHistory"),
            _ => ("", "readHistory"),
        };
        put(default, other, &profile, &name, json_of(&text(3)(row)?));
    }

    let mut query = database.prepare(
        "SELECT profile, source, item, part, kind, at, length, done, sentence FROM marks WHERE owner = ?",
    )?;
    let mut rows = query.query([owner])?;
    while let Some(row) = rows.next()? {
        let (profile, source, item, part) =
            (text(0)(row)?, text(1)(row)?, text(2)(row)?, text(3)(row)?);
        if is_local(&source) {
            continue;
        }
        // It came from a phone that had only a short name.
        let name = if source.is_empty() {
            part
        } else {
            format!("{source}::{item}::{part}")
        };
        let (at, length, done): (i64, i64, bool) = (row.get(5)?, row.get(6)?, row.get(7)?);
        if text(4)(row)? == "watch" {
            let mut value = json!({ "positionMs": at, "durationMs": length });
            if done {
                value["markedWatched"] = true.into();
            }
            put("", "resumePositions", &profile, &name, value);
        } else {
            let mut value = json!({ "pos": at, "total": length });
            if done {
                value["read"] = true.into();
            }
            if let Some(sentence) = row.get::<_, Option<i64>>(8)? {
                value["sentenceIndex"] = sentence.into();
            }
            put("", "readPositions", &profile, &name, value);
        }
    }

    let mut categories: HashMap<String, Vec<Value>> = HashMap::new();
    let mut query = database
        .prepare("SELECT profile, id, name, position, kind FROM categories WHERE owner = ?")?;
    let mut rows = query.query([owner])?;
    while let Some(row) = rows.next()? {
        let mut value = json!({
            "id": text(1)(row)?, "name": text(2)(row)?, "position": row.get::<_, i64>(3)?,
        });
        if let Some(kind) = row.get::<_, Option<String>>(4)? {
            value["kind"] = kind.into();
        }
        categories.entry(text(0)(row)?).or_default().push(value);
    }
    for (profile, rows) in categories {
        put("", "listCategories", &profile, CATEGORIES, rows.into());
    }
    let mut items: HashMap<(String, String), Vec<Value>> = HashMap::new();
    let mut query = database
        .prepare("SELECT profile, source, item, category FROM category_items WHERE owner = ?")?;
    let mut rows = query.query([owner])?;
    while let Some(row) = rows.next()? {
        let name = format!("{}::{}", text(1)(row)?, text(2)(row)?);
        items
            .entry((text(0)(row)?, name))
            .or_default()
            .push(text(3)(row)?.into());
    }
    for ((profile, name), ids) in items {
        put("", "listCategories", &profile, &name, ids.into());
    }
    Ok(sections
        .into_iter()
        .map(|(name, value)| (name.to_owned(), value))
        .collect::<Map<_, _>>()
        .into())
}

/// Splits `p:profile::name`. Names without it belong to the default profile.
fn profile_of(name: &str) -> (&str, &str) {
    name.strip_prefix("p:")
        .and_then(|rest| rest.split_once("::"))
        .unwrap_or(("default", name))
}

/// The titles of a backup, to find them again by their short names.
#[derive(Default)]
struct Titles(HashMap<String, (String, String)>);

impl Titles {
    fn add(&mut self, profile: &str, source: &str, item: &str) {
        let name = format!("{source}::{item}");
        let title = (source.to_owned(), item.to_owned());
        // A long one has another short name in every profile.
        let most = 255 - scope(profile).len();
        self.0
            .insert(short(&short(&name, 255), most), title.clone());
        self.0.insert(name, title);
    }

    fn find(&self, name: &str) -> Option<(String, String)> {
        self.0.get(name).cloned().or_else(|| {
            let (source, item) = name.split_once("::")?;
            Some((source.into(), item.into()))
        })
    }

    /// The source, title and episode. Without them for a short name.
    fn find_part(&self, name: &str) -> (String, String, String) {
        let known = name.rmatch_indices("::").find_map(|(at, _)| {
            let (source, item) = self.0.get(&name[..at])?;
            Some((source.clone(), item.clone(), name[at + 2..].to_owned()))
        });
        known.unwrap_or_else(|| {
            let mut parts = name.splitn(3, "::");
            match (parts.next(), parts.next(), parts.next()) {
                (Some(source), Some(item), Some(part)) => (source.into(), item.into(), part.into()),
                _ => (String::new(), String::new(), name.into()),
            }
        })
    }
}

/// Both forms of a section: a list for the default profile, and the others by
/// name.
fn rows<'v>(library: &'v Value, default: &str, others: &str) -> Vec<(String, &'v Value)> {
    let list = library[default].as_array().into_iter().flatten();
    let named = library[others].as_object().into_iter().flatten();
    list.map(|row| ("default".to_owned(), row))
        .chain(named.map(|(name, row)| (profile_of(name).0.to_owned(), row)))
        .filter(|(_, row)| row.is_object())
        .collect()
}

pub(crate) fn restore(store: &Store, owner: &str, library: &Value) -> Result<()> {
    let mut titles = Titles::default();
    let list = rows(library, "myList", "profileMyList");
    let history = rows(library, "history", "profileHistory");
    let reading = rows(library, "", "readHistory");
    let text = |row: &Value, name: &str| row[name].as_str().unwrap_or_default().to_owned();
    for (rows, item) in [(&list, "id"), (&history, "showId"), (&reading, "showId")] {
        for (profile, row) in rows {
            titles.add(profile, &text(row, "sourceId"), &text(row, item));
        }
    }
    let mut odd = json!({});
    store.write(|change| {
        for (profile, row) in &list {
            let (source, item) = (text(row, "sourceId"), text(row, "id"));
            if source.is_empty() || item.is_empty() {
                continue;
            }
            change.execute(
                "INSERT OR IGNORE INTO list VALUES (?, ?, ?, ?, ?, NULL, ?)",
                params![owner, profile, source, item, row.to_string(), stamp()],
            )?;
            change.execute(
                "DELETE FROM gone WHERE owner = ? AND profile = ? AND kind = 'list' AND a = ? AND b = ?",
                [owner, profile, &source, &item],
            )?;
        }
        for (name, status) in library["listStatus"].as_object().into_iter().flatten() {
            let (profile, name) = profile_of(name);
            if let (Some((source, item)), Some(status)) = (titles.find(name), status.as_str()) {
                change.execute(
                    "UPDATE list SET status = ?, waiting = ? WHERE owner = ? AND profile = ?
                     AND source = ? AND item = ? AND status IS NULL",
                    params![status, stamp(), owner, profile, source, item],
                )?;
            }
        }
        for (rows, kind, time) in [
            (&history, "watch", "updatedAt"),
            (&reading, "read", "updatedMs"),
        ] {
            for (profile, row) in rows {
                let names = (text(row, "sourceId"), text(row, "showId"));
                restore_history(change, [owner, profile, kind], names, row, whole(&row[time]))?;
            }
        }
        for (section, kind) in [("resumePositions", "watch"), ("readPositions", "read")] {
            for (name, value) in library[section].as_object().into_iter().flatten() {
                let (profile, short_name) = profile_of(name);
                let is_mark = value["positionMs"].is_number()
                    || value["pos"].is_number()
                    || value["read"].is_boolean()
                    || value["markedWatched"].is_boolean();
                if !is_mark || short_name.starts_with("bookmark:") || short_name.starts_with("pagemark:") {
                    // Bookmarks are in the same place. They come with task 22.
                    if kind == "read" {
                        odd[name.as_str()] = value.clone();
                    }
                    continue;
                }
                let (source, item, part) = titles.find_part(short_name);
                change.execute(
                    "INSERT OR IGNORE INTO marks VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
                    params![
                        owner,
                        profile,
                        kind,
                        source,
                        item,
                        part,
                        whole(&value["positionMs"]).max(whole(&value["pos"])),
                        whole(&value["durationMs"]).max(whole(&value["total"])),
                        value["markedWatched"] == true || value["read"] == true,
                        value["sentenceIndex"].as_i64()
                    ],
                )?;
            }
        }
        restore_categories(change, owner, &library["listCategories"], &titles)
    })?;
    for name in KEPT {
        let new = if name == "readPositions" {
            &odd
        } else {
            &library[name]
        };
        if crate::len(new) == 0 {
            continue;
        }
        let settings = Settings::new(store);
        let key = kept_key(owner, name);
        let mut kept: Value = settings.get(&key).unwrap_or_else(|| json!({}));
        if name == "statsActivity" {
            join_days(&mut kept, new);
        } else {
            join(&mut kept, new);
        }
        settings.set(&key, &kept)?;
    }
    Ok(())
}

/// The fuller day wins. Adding both would count the same episodes twice.
fn join_days(old: &mut Value, new: &Value) {
    let finished = |day: &Value| whole(&day["e"]) + whole(&day["c"]);
    for (day, value) in new.as_object().into_iter().flatten() {
        if old[day].is_null() || finished(value) > finished(&old[day]) {
            old[day] = value.clone();
        }
    }
}

fn restore_history(
    change: &Transaction<'_>,
    [owner, profile, kind]: [&str; 3],
    (source, item): (String, String),
    row: &Value,
    updated: i64,
) -> Sql<()> {
    if source.is_empty() || item.is_empty() {
        return Ok(());
    }
    change.execute(
        "INSERT INTO history VALUES (?, ?, ?, ?, ?, ?, ?, ?)
             ON CONFLICT DO UPDATE SET data = excluded.data, updated = excluded.updated,
                 waiting = excluded.waiting WHERE excluded.updated > updated",
        params![
            owner,
            profile,
            kind,
            source,
            item,
            row.to_string(),
            updated,
            stamp()
        ],
    )?;
    change
        .execute(
            "DELETE FROM gone WHERE owner = ? AND profile = ? AND kind = 'history.' || ?
             AND a = ? AND b = ?",
            [owner, profile, kind, &source, &item],
        )
        .map(drop)
}

fn restore_categories(
    change: &Transaction<'_>,
    owner: &str,
    saved: &Value,
    titles: &Titles,
) -> Sql<()> {
    let saved = || saved.as_object().into_iter().flatten();
    // A category that is here with the same name takes the titles of the saved one.
    let mut here: HashMap<(String, String), String> = HashMap::new();
    for (name, rows) in saved() {
        let (profile, name) = profile_of(name);
        if name != CATEGORIES {
            continue;
        }
        for row in rows.as_array().into_iter().flatten() {
            let (Some(id), Some(name)) = (row["id"].as_str(), row["name"].as_str()) else {
                continue;
            };
            let same: Option<String> = change
                .query_row(
                    "SELECT id FROM categories WHERE owner = ?1 AND profile = ?2
                     AND (id = ?3 OR lower(name) = lower(?4)) ORDER BY id = ?3 DESC",
                    [owner, profile, id, name],
                    |row| row.get(0),
                )
                .optional()?;
            if same.is_none() {
                change.execute(
                    "INSERT INTO categories VALUES (?, ?, ?, ?, ?, ?, ?)",
                    params![
                        owner,
                        profile,
                        id,
                        name,
                        whole(&row["position"]),
                        row["kind"].as_str(),
                        stamp()
                    ],
                )?;
                change.execute(
                    "DELETE FROM gone WHERE owner = ? AND profile = ? AND kind = 'category' AND a = ?",
                    [owner, profile, id],
                )?;
            }
            here.insert(
                (profile.into(), id.into()),
                same.unwrap_or_else(|| id.into()),
            );
        }
    }
    for (name, ids) in saved() {
        let (profile, name) = profile_of(name);
        let Some((source, item)) = titles.find(name).filter(|_| name != CATEGORIES) else {
            continue;
        };
        for id in ids
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
        {
            let Some(id) = here.get(&(profile.to_owned(), id.to_owned())) else {
                continue;
            };
            change.execute(
                "INSERT OR IGNORE INTO category_items VALUES (?, ?, ?, ?, ?, ?)",
                params![owner, profile, id, source, item, stamp()],
            )?;
            change.execute(
                "DELETE FROM gone WHERE owner = ? AND profile = ? AND kind = 'category.item'
                 AND a = ? AND b = ? AND c = ?",
                [owner, profile, id, &source, &item],
            )?;
        }
    }
    Ok(())
}
