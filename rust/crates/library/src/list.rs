//! My List, with the status of each title.

use base::{
    models::{MediaItem, WatchStatus},
    store::rusqlite::{self, OptionalExtension, Transaction, params},
};
use md5::{Digest, Md5};

use crate::{Library, Result, all, from_json, now_ms, stamp, to_json};

pub(crate) const GONE: &str = "list";

#[derive(Clone, Debug, PartialEq)]
pub struct Saved {
    pub item: MediaItem,
    pub status: Option<WatchStatus>,
}

/// The name of a title that series groups on the phones use.
pub fn key(profile: &str, source: &str, item: &str) -> String {
    scoped(profile, &format!("{source}::{item}"))
}

/// A name of the phones' database. They shorten long ones.
pub fn scoped(profile: &str, name: &str) -> String {
    // Twice: first alone, then behind the profile.
    let name = short(name, 255);
    if profile == "default" {
        return name;
    }
    let start = scope(profile);
    let most = 255 - start.len();
    format!("{start}{}", short(&name, most))
}

/// The start of every name of a profile, except for the default one.
pub fn scope(profile: &str) -> String {
    format!("p:{}::", short(profile, 96))
}

pub fn short(name: &str, most: usize) -> String {
    if name.len() <= most {
        return name.into();
    }
    let hash = Md5::digest(name.as_bytes());
    let hash: String = hash.iter().map(|byte| format!("{byte:02x}")).collect();
    format!("h:{hash}")
}

impl Library {
    /// In the order they were added, the newest first.
    pub fn list(&self) -> Result<Vec<Saved>> {
        let rows = self.store.read(|database| {
            all(
                database,
                "SELECT data, status FROM list WHERE owner = ? AND profile = ?",
                [&self.who.owner, &self.who.profile],
                |row| Ok((row.get::<_, String>(0)?, row.get::<_, Option<String>>(1)?)),
            )
        })?;
        let mut saved: Vec<Saved> = rows
            .into_iter()
            .filter_map(|(data, status)| {
                Some(Saved {
                    item: from_json(&data)?,
                    status: status.as_deref().and_then(WatchStatus::from_name),
                })
            })
            .collect();
        saved.sort_by_key(|saved| std::cmp::Reverse(saved.item.saved_at_ms));
        Ok(saved)
    }

    pub fn is_in_list(&self, source: &str, item: &str) -> Result<bool> {
        self.store.read(|database| {
            database
                .prepare_cached(
                    "SELECT 1 FROM list WHERE owner = ? AND profile = ? AND source = ? AND item = ?",
                )?
                .exists([&self.who.owner, &self.who.profile, source, item])
        })
    }

    pub fn status(&self, source: &str, item: &str) -> Result<Option<WatchStatus>> {
        let status: Option<Option<String>> = self.store.read(|database| {
            database
                .prepare_cached(
                    "SELECT status FROM list WHERE owner = ? AND profile = ? AND source = ? AND item = ?",
                )?
                .query_row([&self.who.owner, &self.who.profile, source, item], |row| {
                    row.get(0)
                })
                .optional()
        })?;
        Ok(status.flatten().as_deref().and_then(WatchStatus::from_name))
    }

    /// Adds it, or changes the status of one that is there. Without a status, an
    /// existing one stays.
    pub fn add_to_list(&self, item: &MediaItem, status: Option<WatchStatus>) -> Result<()> {
        self.store.write(|change| self.add_in(change, item, status))
    }

    fn add_in(
        &self,
        change: &Transaction<'_>,
        item: &MediaItem,
        status: Option<WatchStatus>,
    ) -> rusqlite::Result<()> {
        let mut item = item.clone();
        item.saved_at_ms = item.saved_at_ms.or_else(|| Some(now_ms()));
        change.execute(
            "INSERT INTO list VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
             ON CONFLICT DO UPDATE SET status = ifnull(excluded.status, status),
                 waiting = CASE WHEN ifnull(excluded.status, status) IS status
                     THEN waiting ELSE excluded.waiting END",
            params![
                self.who.owner,
                self.who.profile,
                item.source_id,
                item.id,
                to_json(&item)?,
                status.map(WatchStatus::name),
                stamp()
            ],
        )?;
        self.take_gone_back(change, GONE, [&item.source_id, &item.id, ""])
    }

    /// Also takes them out of their categories and series groups.
    pub fn remove_from_list(&self, items: &[(&str, &str)]) -> Result<()> {
        self.store.write(|change| {
            for (source, item) in items {
                let deleted = change.execute(
                    "DELETE FROM list WHERE owner = ? AND profile = ? AND source = ? AND item = ?",
                    [&self.who.owner, &self.who.profile, *source, *item],
                )?;
                if deleted > 0 {
                    self.note_gone(change, GONE, [source, item, ""])?;
                }
                self.leave_categories(change, source, item)?;
                self.leave_groups(change, &key(&self.who.profile, source, item))?;
            }
            Ok(())
        })
    }
}

#[cfg(test)]
mod tests {
    use base::models::MediaType;

    use super::*;
    use crate::test_library;

    fn item(url: &str) -> MediaItem {
        MediaItem::new("src", MediaType::Anime, url, format!("Title {url}"))
    }

    #[test]
    fn adds_changes_and_removes() {
        let library = test_library("me");
        library.add_to_list(&item("1"), None).unwrap();
        library
            .add_to_list(&item("2"), Some(WatchStatus::Watching))
            .unwrap();
        // Adding it again keeps the status and the time.
        let before = library.list().unwrap();
        library.add_to_list(&item("2"), None).unwrap();
        assert_eq!(library.list().unwrap(), before);
        library
            .add_to_list(&item("1"), Some(WatchStatus::Dropped))
            .unwrap();
        assert_eq!(
            library.status("src", "1").unwrap(),
            Some(WatchStatus::Dropped)
        );
        library
            .remove_from_list(&[("src", "1"), ("src", "2")])
            .unwrap();
        assert!(library.list().unwrap().is_empty());
        assert!(library.is_waiting().unwrap(), "the server has to know");
    }

    #[test]
    fn one_unreadable_title_never_hides_the_others() {
        let library = test_library("me");
        library.add_to_list(&item("1"), None).unwrap();
        let broken = library.store.write(|change| {
            change.execute(
                "INSERT INTO list VALUES ('me', 'default', 's', 'x', '{\"type\":\"future\"}', NULL, 0)",
                [],
            )
        });
        broken.unwrap();
        assert_eq!(library.list().unwrap().len(), 1);
    }

    #[test]
    fn keys_are_the_same_as_on_the_phones() {
        assert_eq!(key("default", "a", "b"), "a::b");
        assert_eq!(key("kid", "a", "b"), "p:kid::a::b");
        let long = "x".repeat(300);
        let short = key("default", "a", &long);
        assert!(short.starts_with("h:") && short.len() == 34);
        assert!(key("kid", "a", &"ü".repeat(126)).len() <= 255);
    }
}
