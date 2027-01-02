//! What was watched and read last, one entry for each title.

use base::{
    models::{Headers, MediaType},
    store::rusqlite::{self, Transaction, params},
};
use serde::{Deserialize, Serialize, de::DeserializeOwned};

use crate::{Library, Result, all, from_json, marks::is_finished, now_ms, stamp, to_json};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    Watch,
    Read,
}

impl Kind {
    pub fn name(self) -> &'static str {
        match self {
            Self::Watch => "watch",
            Self::Read => "read",
        }
    }

    /// The note for a deletion.
    pub(crate) fn gone(self) -> &'static str {
        match self {
            Self::Watch => "history.watch",
            Self::Read => "history.read",
        }
    }
}

/// An entry of either kind. The JSON is the same as in the mobile app.
pub trait Entry: Clone + Serialize + DeserializeOwned {
    const KIND: Kind;
    fn source(&self) -> &str;
    fn item(&self) -> &str;
    /// Milliseconds since 1970, from the device that saved it.
    fn updated(&self) -> i64;
    fn is_finished(&self) -> bool;
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Watched {
    pub source_id: String,
    pub show_id: String,
    #[serde(default)]
    pub show_title: String,
    pub cover: Option<String>,
    pub cover_headers: Option<Headers>,
    /// Only on this PC.
    pub thumbnail: Option<String>,
    #[serde(default)]
    pub show_url: String,
    /// "sub", "dub" and so on.
    #[serde(default)]
    pub category: String,
    #[serde(default)]
    pub episode_id: String,
    pub episode_number: Option<f64>,
    #[serde(default)]
    pub episode_url: String,
    #[serde(default)]
    pub position_ms: i64,
    #[serde(default)]
    pub duration_ms: i64,
    #[serde(default)]
    pub updated_at: i64,
    pub mal_id: Option<i64>,
}

impl Entry for Watched {
    const KIND: Kind = Kind::Watch;

    fn source(&self) -> &str {
        &self.source_id
    }

    fn item(&self) -> &str {
        &self.show_id
    }

    fn updated(&self) -> i64 {
        self.updated_at
    }

    fn is_finished(&self) -> bool {
        is_finished(Kind::Watch, self.position_ms, self.duration_ms)
    }
}

fn manga() -> MediaType {
    MediaType::Manga
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Read {
    pub source_id: String,
    pub show_id: String,
    /// Only on this PC.
    pub show_url: Option<String>,
    #[serde(default)]
    pub title: String,
    pub cover: Option<String>,
    #[serde(default)]
    pub chapter_id: String,
    pub chapter_number: Option<f64>,
    #[serde(default)]
    pub chapter_url: String,
    #[serde(default)]
    pub pos: i64,
    #[serde(default)]
    pub total: i64,
    #[serde(default)]
    pub updated_ms: i64,
    /// Manga or novel: which reader opens it.
    #[serde(rename = "type", default = "manga")]
    pub kind: MediaType,
    pub mal_id: Option<i64>,
}

impl Entry for Read {
    const KIND: Kind = Kind::Read;

    fn source(&self) -> &str {
        &self.source_id
    }

    fn item(&self) -> &str {
        &self.show_id
    }

    fn updated(&self) -> i64 {
        self.updated_ms
    }

    fn is_finished(&self) -> bool {
        is_finished(Kind::Read, self.pos, self.total)
    }
}

impl Library {
    /// Everything, the newest first.
    pub fn history<E: Entry>(&self) -> Result<Vec<E>> {
        let rows = self.store.read(|database| {
            all(
                database,
                "SELECT data FROM history WHERE owner = ? AND profile = ? AND kind = ?
                 ORDER BY updated DESC",
                [&self.who.owner, &self.who.profile, E::KIND.name()],
                |row| row.get::<_, String>(0),
            )
        })?;
        Ok(rows.iter().filter_map(|data| from_json(data)).collect())
    }

    /// For "Continue watching" and "Continue reading".
    pub fn unfinished<E: Entry>(&self, most: usize) -> Result<Vec<E>> {
        let mut entries = self.history::<E>()?;
        entries.retain(|entry| !entry.is_finished());
        entries.truncate(most);
        Ok(entries)
    }

    /// Call nothing of this while incognito is on. Also brings back an entry
    /// that was removed just now.
    pub fn save_history<E: Entry>(&self, entry: &E) -> Result<()> {
        self.store.write(|change| {
            self.put_history(change, entry, stamp())?;
            self.take_gone_back(change, E::KIND.gone(), [entry.source(), entry.item(), ""])
        })
    }

    pub(crate) fn put_history<E: Entry>(
        &self,
        change: &Transaction<'_>,
        entry: &E,
        waiting: i64,
    ) -> rusqlite::Result<()> {
        change
            .execute(
                "INSERT OR REPLACE INTO history VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
                params![
                    self.who.owner,
                    self.who.profile,
                    E::KIND.name(),
                    entry.source(),
                    entry.item(),
                    to_json(entry)?,
                    entry.updated(),
                    waiting
                ],
            )
            .map(drop)
    }

    pub fn remove_history(&self, kind: Kind, source: &str, item: &str) -> Result<()> {
        self.store.write(|change| {
            change.execute(
                "DELETE FROM history WHERE owner = ? AND profile = ? AND kind = ?
                 AND source = ? AND item = ?",
                [
                    &self.who.owner,
                    &self.who.profile,
                    kind.name(),
                    source,
                    item,
                ],
            )?;
            self.note_gone(change, kind.gone(), [source, item, ""])
        })
    }

    pub fn clear_watched(&self) -> Result<()> {
        self.clear::<Watched>("", |_| true)
    }

    /// Manga and novels have a history each.
    pub fn clear_read(&self, kind: MediaType) -> Result<()> {
        let name = serde_json::to_value(kind).unwrap_or_default();
        let name = name.as_str().unwrap_or_default().to_owned();
        self.clear::<Read>(&name, |entry| entry.kind == kind)
    }

    fn clear<E: Entry>(&self, name: &str, which: impl Fn(&E) -> bool) -> Result<()> {
        let entries = self.history::<E>()?;
        self.store.write(|change| {
            for entry in entries.iter().filter(|entry| which(entry)) {
                change.execute(
                    "DELETE FROM history WHERE owner = ? AND profile = ? AND kind = ?
                     AND source = ? AND item = ?",
                    [
                        &self.who.owner,
                        &self.who.profile,
                        E::KIND.name(),
                        entry.source(),
                        entry.item(),
                    ],
                )?;
            }
            // The server may have older ones that this PC never loaded.
            change
                .execute(
                    "INSERT OR REPLACE INTO gone VALUES (?, ?, ?, '', '', ?, ?)",
                    params![
                        self.who.owner,
                        self.who.profile,
                        E::KIND.gone(),
                        name,
                        now_ms() * 1000
                    ],
                )
                .map(drop)
        })
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::test_library;

    pub fn watched(show: &str, updated_at: i64) -> Watched {
        Watched {
            source_id: "src".into(),
            show_id: show.into(),
            show_title: format!("Title {show}"),
            cover: None,
            cover_headers: None,
            thumbnail: None,
            show_url: show.into(),
            category: "sub".into(),
            episode_id: "e1".into(),
            episode_number: Some(1.0),
            episode_url: "e1".into(),
            position_ms: 1000,
            duration_ms: 100_000,
            updated_at,
            mal_id: None,
        }
    }

    pub fn read(show: &str, kind: MediaType, updated_ms: i64) -> Read {
        Read {
            source_id: "src".into(),
            show_id: show.into(),
            show_url: None,
            title: show.into(),
            cover: None,
            chapter_id: "c".into(),
            chapter_number: Some(1.5),
            chapter_url: "c".into(),
            pos: 1,
            total: 20,
            updated_ms,
            kind,
            mal_id: None,
        }
    }

    #[test]
    fn keeps_one_entry_for_each_title_and_the_newest_first() {
        let library = test_library("me");
        for (show, time) in [("a", 1), ("b", 2), ("a", 3)] {
            library.save_history(&watched(show, time)).unwrap();
        }
        let finished = Watched {
            position_ms: 95_000,
            ..watched("c", 9)
        };
        library.save_history(&finished).unwrap();
        let shows = |entries: Vec<Watched>| -> Vec<String> {
            entries.into_iter().map(|entry| entry.show_id).collect()
        };
        assert_eq!(shows(library.history().unwrap()), ["c", "a", "b"]);
        assert_eq!(shows(library.unfinished(1).unwrap()), ["a"]);
        library.remove_history(Kind::Watch, "src", "a").unwrap();
        assert_eq!(shows(library.history().unwrap()), ["c", "b"]);
    }

    #[test]
    fn manga_and_novels_are_cleared_apart() {
        let library = test_library("me");
        library
            .save_history(&read("m", MediaType::Manga, 1))
            .unwrap();
        library
            .save_history(&read("n", MediaType::Novel, 2))
            .unwrap();
        library.save_history(&watched("w", 3)).unwrap();
        library.clear_read(MediaType::Manga).unwrap();
        let left: Vec<Read> = library.history().unwrap();
        assert_eq!(left.len(), 1);
        assert_eq!(left[0].show_id, "n");
        library.clear_watched().unwrap();
        assert!(library.history::<Watched>().unwrap().is_empty());
        assert_eq!(library.history::<Read>().unwrap().len(), 1);
    }
}
