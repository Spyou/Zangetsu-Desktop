//! Series groups: titles of My List shown as one, such as all seasons of a
//! show. They belong to the account, not to a profile, and name their titles
//! with [`crate::list::key`].

use account::profiles::new_id;
use base::store::{
    self,
    rusqlite::{self, Transaction, params},
};
use serde::{Deserialize, Serialize};

use crate::{Library, Result, all, from_json, stamp, to_json};

pub(crate) const GONE: &str = "group";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Cover {
    /// Of the first title.
    #[default]
    Auto,
    /// Of `cover_member_key`.
    Entry,
    Custom,
}

/// The JSON is a row of the server.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Group {
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub position: i64,
    #[serde(default)]
    pub member_keys: Vec<String>,
    #[serde(default)]
    pub cover_mode: Cover,
    pub cover_member_key: Option<String>,
}

impl Group {
    fn leave(&mut self, key: &str) -> bool {
        let before = self.member_keys.len();
        self.member_keys.retain(|member| member != key);
        if self.cover_member_key.as_deref() == Some(key) {
            self.cover_member_key = None;
            self.cover_mode = Cover::Auto;
        }
        self.member_keys.len() != before
    }
}

fn read_groups(change: &rusqlite::Connection, owner: &str) -> rusqlite::Result<Vec<Group>> {
    let rows = all(
        change,
        "SELECT data FROM series_groups WHERE owner = ?",
        [owner],
        |row| row.get::<_, String>(0),
    )?;
    let mut groups: Vec<Group> = rows.iter().filter_map(|data| from_json(data)).collect();
    groups.sort_by_cached_key(|group| (group.position, group.title.to_lowercase()));
    Ok(groups)
}

impl Library {
    pub fn groups(&self) -> Result<Vec<Group>> {
        self.store
            .read(|database| read_groups(database, &self.who.owner))
    }

    pub(crate) fn put_group(
        &self,
        change: &Transaction<'_>,
        group: &Group,
        waiting: i64,
    ) -> rusqlite::Result<()> {
        change
            .execute(
                "INSERT OR REPLACE INTO series_groups VALUES (?, ?, ?, ?)",
                params![self.who.owner, group.id, to_json(group)?, waiting],
            )
            .map(drop)
    }

    pub fn add_group(&self, title: &str) -> Result<Option<Group>> {
        let title = title.trim();
        if title.is_empty() {
            return Ok(None);
        }
        let id = new_id().map_err(|error| {
            store::Error::Io(std::io::Error::other(format!("no random id: {error:?}")))
        })?;
        self.store.write(|change| {
            let last = read_groups(change, &self.who.owner)?;
            let group = Group {
                id,
                title: title.into(),
                position: last.last().map_or(0, |last| last.position + 1),
                member_keys: Vec::new(),
                cover_mode: Cover::Auto,
                cover_member_key: None,
            };
            self.put_group(change, &group, stamp())?;
            Ok(Some(group))
        })
    }

    /// Such as another title, order or cover. Says whether the group is there.
    /// A title is in one group only, so new members leave their old group.
    pub fn change_group(&self, id: &str, edit: impl FnOnce(&mut Group)) -> Result<bool> {
        self.store.write(|change| {
            let mut groups = read_groups(change, &self.who.owner)?;
            let Some(index) = groups.iter().position(|group| group.id == id) else {
                return Ok(false);
            };
            let mut group = groups.remove(index);
            let old = group.clone();
            edit(&mut group);
            group.id = old.id.clone();
            group.title = group.title.trim().into();
            if group.title.is_empty() {
                group.title = old.title.clone();
            }
            let mut seen = std::collections::HashSet::new();
            group.member_keys.retain(|key| seen.insert(key.clone()));
            if group
                .cover_member_key
                .as_ref()
                .is_some_and(|key| !seen.contains(key))
            {
                group.cover_member_key = None;
                group.cover_mode = Cover::Auto;
            }
            if group == old {
                return Ok(true);
            }
            self.put_group(change, &group, stamp())?;
            for other in &mut groups {
                let mut left = false;
                for key in &group.member_keys {
                    left |= other.leave(key);
                }
                if left {
                    self.put_group(change, other, stamp())?;
                }
            }
            Ok(true)
        })
    }

    pub fn delete_group(&self, id: &str) -> Result<()> {
        self.store.write(|change| self.drop_group(change, id))
    }

    fn drop_group(&self, change: &Transaction<'_>, id: &str) -> rusqlite::Result<()> {
        change.execute(
            "DELETE FROM series_groups WHERE owner = ? AND id = ?",
            [&self.who.owner, id],
        )?;
        // No profile: another one may send it.
        change
            .execute(
                "INSERT OR REPLACE INTO gone VALUES (?, '', ?, ?, '', '', ?)",
                params![self.who.owner, GONE, id, stamp()],
            )
            .map(drop)
    }

    /// An empty group goes as well.
    pub(crate) fn leave_groups(&self, change: &Transaction<'_>, key: &str) -> rusqlite::Result<()> {
        for mut group in read_groups(change, &self.who.owner)? {
            if !group.leave(key) {
                continue;
            }
            if group.member_keys.is_empty() {
                self.drop_group(change, &group.id)?;
            } else {
                self.put_group(change, &group, stamp())?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_library;

    #[test]
    fn a_title_is_in_one_group_only() {
        let library = test_library("me");
        let a = library.add_group("A").unwrap().unwrap().id;
        let b = library.add_group(" B ").unwrap().unwrap().id;
        let join = |id: &str, key: &str| {
            library
                .change_group(id, |group| group.member_keys.push(key.into()))
                .unwrap()
        };
        assert!(join(&a, "s::1") && join(&a, "s::2"));
        library
            .change_group(&a, |group| {
                group.cover_mode = Cover::Entry;
                group.cover_member_key = Some("s::1".into());
            })
            .unwrap();
        join(&b, "s::1");
        let groups = library.groups().unwrap();
        assert_eq!(groups[0].member_keys, ["s::2"]);
        assert_eq!(groups[0].cover_mode, Cover::Auto);
        assert_eq!((groups[1].title.as_str(), groups[1].position), ("B", 1));
        // The last title takes its group along.
        library.remove_from_list(&[("s", "1")]).unwrap();
        assert_eq!(library.groups().unwrap().len(), 1);
        assert!(!join(&b, "x"));
    }
}
