//! Small values that outlive the app, such as the theme.

use rusqlite::{OptionalExtension, params};
use serde::{Serialize, de::DeserializeOwned};

use crate::store::{Result, Store};

#[derive(Clone, Copy)]
pub struct Settings<'a>(&'a Store);

impl<'a> Settings<'a> {
    pub fn new(store: &'a Store) -> Self {
        Self(store)
    }

    /// `None` also when the value is of another kind than expected, so that an
    /// odd value never stops the app. The caller then uses its default.
    pub fn get<T: DeserializeOwned>(&self, key: &str) -> Option<T> {
        let value: Option<String> = self
            .0
            .read(|database| {
                database
                    .prepare_cached("SELECT value FROM settings WHERE key = ?")?
                    .query_row([key], |row| row.get(0))
                    .optional()
            })
            .ok()
            .flatten();
        serde_json::from_str(&value?).ok()
    }

    pub fn set<T: Serialize + ?Sized>(&self, key: &str, value: &T) -> Result<()> {
        let value = serde_json::to_string(value)
            .map_err(|error| std::io::Error::other(error.to_string()))?;
        self.0
            .write(|change| {
                change.execute(
                    "INSERT INTO settings VALUES (?, ?)
                     ON CONFLICT (key) DO UPDATE SET value = excluded.value",
                    params![key, value],
                )
            })
            .map(drop)
    }

    pub fn remove(&self, key: &str) -> Result<()> {
        self.0
            .write(|change| change.execute("DELETE FROM settings WHERE key = ?", [key]))
            .map(drop)
    }

    /// For backups: every key that starts with `start`, with its JSON.
    pub fn all(&self, start: &str) -> Result<Vec<(String, String)>> {
        self.0.read(|database| {
            database
                .prepare_cached(
                    "SELECT key, value FROM settings WHERE substr(key, 1, length(?1)) = ?1 ORDER BY key",
                )?
                .query_map([start], |row| Ok((row.get(0)?, row.get(1)?)))?
                .collect()
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_values_of_every_kind() {
        let store = Store::in_memory().unwrap();
        let settings = Settings::new(&store);
        settings.set("player.volume", &80).unwrap();
        settings.set("player.volume", &75).unwrap();
        settings.set("player.langs", &["en", "ja"]).unwrap();
        settings.set("theme", "dark").unwrap();
        assert_eq!(settings.get("player.volume"), Some(75));
        assert_eq!(
            settings.get::<Vec<String>>("player.langs").unwrap(),
            ["en", "ja"]
        );
        assert_eq!(settings.get::<i64>("theme"), None, "another kind");
        assert_eq!(settings.all("player.").unwrap().len(), 2);
        settings.remove("theme").unwrap();
        assert_eq!(settings.get::<String>("theme"), None);
    }
}
