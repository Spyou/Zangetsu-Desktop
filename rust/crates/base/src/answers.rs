//! What websites answered before. The screens show it at once, also without a
//! connection, while the new answer is on its way.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use rusqlite::{OptionalExtension, params};
use serde::{Serialize, de::DeserializeOwned};

use crate::store::{Result, Store};

/// The oldest go first.
const MOST: i64 = 3000;

#[derive(Clone, Copy)]
pub struct Answers<'a>(&'a Store);

fn now_ms() -> i64 {
    let now = SystemTime::now().duration_since(UNIX_EPOCH);
    now.map_or(0, |now| i64::try_from(now.as_millis()).unwrap_or(0))
}

impl<'a> Answers<'a> {
    pub fn new(store: &'a Store) -> Self {
        Self(store)
    }

    /// With how old it is.
    pub fn get<T: DeserializeOwned>(&self, key: &str) -> Option<(T, Duration)> {
        let row: Option<(i64, String)> = self
            .0
            .read(|database| {
                database
                    .prepare_cached("SELECT at, data FROM answers WHERE key = ?")?
                    .query_row([key], |row| Ok((row.get(0)?, row.get(1)?)))
                    .optional()
            })
            .ok()
            .flatten();
        let (at, data) = row?;
        // A clock that was set back makes it old, not new for ever.
        let age = u64::try_from(now_ms() - at).map_or(Duration::MAX, Duration::from_millis);
        Some((serde_json::from_str(&data).ok()?, age))
    }

    /// `None` when it is older than `limit`.
    pub fn fresh<T: DeserializeOwned>(&self, key: &str, limit: Duration) -> Option<T> {
        let (value, age) = self.get(key)?;
        (age < limit).then_some(value)
    }

    pub fn put(&self, key: &str, value: &impl Serialize) -> Result<()> {
        let data = serde_json::to_string(value)
            .map_err(|error| std::io::Error::other(error.to_string()))?;
        self.0
            .write(|change| {
                change.execute(
                    "INSERT INTO answers VALUES (?1, ?2, ?3)
                     ON CONFLICT (key) DO UPDATE SET at = excluded.at, data = excluded.data",
                    params![key, now_ms(), data],
                )?;
                change.execute(
                    "DELETE FROM answers WHERE at < (
                         SELECT at FROM answers ORDER BY at DESC LIMIT 1 OFFSET ?
                     )",
                    [MOST],
                )
            })
            .map(drop)
    }

    pub fn clear(&self) -> Result<()> {
        self.0
            .write(|change| change.execute("DELETE FROM answers", []))
            .map(drop)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_the_newest_answers() {
        let store = Store::in_memory().unwrap();
        let answers = Answers::new(&store);
        answers.put("home", &["a"]).unwrap();
        answers.put("home", &["b"]).unwrap();
        let (rows, age) = answers.get::<Vec<String>>("home").unwrap();
        assert!(rows == ["b"] && age < Duration::from_secs(60));
        assert!(
            answers
                .fresh::<Vec<String>>("home", Duration::ZERO)
                .is_none()
        );
        store
            .write(|change| change.execute("UPDATE answers SET at = 1", []))
            .unwrap();
        for number in 0..=MOST {
            answers.put(&number.to_string(), &number).unwrap();
        }
        assert!(answers.get::<Vec<String>>("home").is_none());
        assert!(answers.get::<i64>(&MOST.to_string()).is_some());
    }
}
