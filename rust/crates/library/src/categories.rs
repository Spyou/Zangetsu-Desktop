//! A person's own categories for My List.

use std::collections::{HashMap, HashSet};

use account::profiles::new_id;
use base::store::{
    self,
    rusqlite::{self, Transaction, params},
};

use crate::{Library, Result, all, stamp};

pub(crate) const GONE: &str = "category";
pub(crate) const GONE_ITEM: &str = "category.item";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Category {
    pub id: String,
    pub name: String,
    pub position: i64,
    /// Which kind of titles it was made for. Only on this PC.
    pub kind: Option<String>,
}

fn same(left: &str, right: &str) -> bool {
    left.to_lowercase() == right.to_lowercase()
}

impl Library {
    pub fn categories(&self) -> Result<Vec<Category>> {
        let mut categories = self.store.read(|database| {
            all(
                database,
                "SELECT id, name, position, kind FROM categories WHERE owner = ? AND profile = ?",
                [&self.who.owner, &self.who.profile],
                |row| {
                    Ok(Category {
                        id: row.get(0)?,
                        name: row.get(1)?,
                        position: row.get(2)?,
                        kind: row.get(3)?,
                    })
                },
            )
        })?;
        categories.sort_by_cached_key(|category| (category.position, category.name.to_lowercase()));
        Ok(categories)
    }

    /// `None` when the name is empty or taken.
    pub fn add_category(&self, name: &str, kind: Option<&str>) -> Result<Option<Category>> {
        let name = name.trim();
        let others = self.categories()?;
        if name.is_empty() || others.iter().any(|other| same(&other.name, name)) {
            return Ok(None);
        }
        let id = new_id().map_err(|error| {
            store::Error::Io(std::io::Error::other(format!("no random id: {error:?}")))
        })?;
        let category = Category {
            id,
            name: name.into(),
            position: others.last().map_or(0, |last| last.position + 1),
            kind: kind.map(str::to_owned),
        };
        self.store.write(|change| {
            change.execute(
                "INSERT INTO categories VALUES (?, ?, ?, ?, ?, ?, ?)",
                params![
                    self.who.owner,
                    self.who.profile,
                    category.id,
                    category.name,
                    category.position,
                    category.kind,
                    stamp()
                ],
            )
        })?;
        Ok(Some(category))
    }

    /// Says whether it worked: the name may be empty or taken.
    pub fn rename_category(&self, id: &str, name: &str) -> Result<bool> {
        let name = name.trim();
        let all = self.categories()?;
        let taken = all
            .iter()
            .any(|other| other.id != id && same(&other.name, name));
        if name.is_empty() || taken {
            return Ok(false);
        }
        let changed = self.store.write(|change| {
            change.execute(
                "UPDATE categories SET name = ?, waiting = ?
                 WHERE owner = ? AND profile = ? AND id = ?",
                params![name, stamp(), self.who.owner, self.who.profile, id],
            )
        })?;
        Ok(changed > 0)
    }

    pub fn delete_category(&self, id: &str) -> Result<()> {
        self.store.write(|change| {
            self.drop_category(change, id)?;
            self.note_gone(change, GONE, [id, "", ""])
        })
    }

    pub(crate) fn drop_category(&self, change: &Transaction<'_>, id: &str) -> rusqlite::Result<()> {
        for (table, column) in [("categories", "id"), ("category_items", "category")] {
            change.execute(
                &format!("DELETE FROM {table} WHERE owner = ? AND profile = ? AND {column} = ?"),
                [&self.who.owner, &self.who.profile, id],
            )?;
        }
        Ok(())
    }

    /// Those that aren't in `ids` come after them.
    pub fn sort_categories(&self, ids: &[&str]) -> Result<()> {
        let mut categories = self.categories()?;
        categories.sort_by_key(|category| {
            ids.iter()
                .position(|id| *id == category.id)
                .unwrap_or(ids.len())
        });
        self.store.write(|change| {
            for (position, category) in categories.iter().enumerate() {
                change.execute(
                    "UPDATE categories SET position = ?1, waiting = ?2
                     WHERE owner = ?3 AND profile = ?4 AND id = ?5 AND position <> ?1",
                    params![
                        position as i64,
                        stamp(),
                        self.who.owner,
                        self.who.profile,
                        category.id
                    ],
                )?;
            }
            Ok(())
        })
    }

    /// The categories of every title, by source and title.
    pub fn category_items(&self) -> Result<HashMap<(String, String), HashSet<String>>> {
        let rows: Vec<(String, String, String)> = self.store.read(|database| {
            all(
                database,
                "SELECT source, item, category FROM category_items
                 WHERE owner = ? AND profile = ?",
                [&self.who.owner, &self.who.profile],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
        })?;
        let mut items: HashMap<_, HashSet<String>> = HashMap::new();
        for (source, item, category) in rows {
            items.entry((source, item)).or_default().insert(category);
        }
        Ok(items)
    }

    pub fn put_in_category(
        &self,
        category: &str,
        source: &str,
        item: &str,
        member: bool,
    ) -> Result<()> {
        self.store.write(|change| {
            let names = [category, source, item];
            if member {
                change.execute(
                    "INSERT OR IGNORE INTO category_items VALUES (?, ?, ?, ?, ?, ?)",
                    params![
                        self.who.owner,
                        self.who.profile,
                        category,
                        source,
                        item,
                        stamp()
                    ],
                )?;
                return self.take_gone_back(change, GONE_ITEM, names);
            }
            let deleted = change.execute(
                "DELETE FROM category_items WHERE owner = ? AND profile = ?
                 AND category = ? AND source = ? AND item = ?",
                [&self.who.owner, &self.who.profile, category, source, item],
            )?;
            if deleted > 0 {
                self.note_gone(change, GONE_ITEM, names)?;
            }
            Ok(())
        })
    }

    pub(crate) fn leave_categories(
        &self,
        change: &Transaction<'_>,
        source: &str,
        item: &str,
    ) -> rusqlite::Result<()> {
        let ids: Vec<String> = all(
            change,
            "DELETE FROM category_items WHERE owner = ? AND profile = ?
             AND source = ? AND item = ? RETURNING category",
            [&self.who.owner, &self.who.profile, source, item],
            |row| row.get(0),
        )?;
        for id in ids {
            self.note_gone(change, GONE_ITEM, [&id, source, item])?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use crate::test_library;

    #[test]
    fn names_are_taken_once_in_any_case() {
        let library = test_library("me");
        let first = library.add_category(" Best ", None).unwrap().unwrap();
        assert_eq!(first.name, "Best");
        assert_eq!(library.add_category("BEST", None).unwrap(), None);
        assert_eq!(library.add_category("  ", None).unwrap(), None);
        let second = library.add_category("Later", None).unwrap().unwrap();
        assert!(!library.rename_category(&second.id, "best").unwrap());
        assert!(library.rename_category(&first.id, "best").unwrap());
        library.sort_categories(&[&second.id]).unwrap();
        let names: Vec<String> = library
            .categories()
            .unwrap()
            .into_iter()
            .map(|category| category.name)
            .collect();
        assert_eq!(names, ["Later", "best"]);
    }

    #[test]
    fn a_title_can_be_in_many_and_leaves_all_with_the_list() {
        let library = test_library("me");
        let a = library.add_category("A", None).unwrap().unwrap().id;
        let b = library.add_category("B", None).unwrap().unwrap().id;
        for id in [&a, &b] {
            library.put_in_category(id, "s", "1", true).unwrap();
        }
        library.put_in_category(&a, "s", "2", true).unwrap();
        let items = library.category_items().unwrap();
        assert_eq!(items[&("s".into(), "1".into())].len(), 2);
        library.remove_from_list(&[("s", "1")]).unwrap();
        assert_eq!(library.category_items().unwrap().len(), 1);
        library.delete_category(&a).unwrap();
        assert!(library.category_items().unwrap().is_empty());
        assert_eq!(library.categories().unwrap().len(), 1);
    }
}
