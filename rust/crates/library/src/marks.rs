//! How far each episode was watched and each chapter was read. Only on this PC.

use base::store::rusqlite::{OptionalExtension, Row, params};

use crate::{Library, Result, all, history::Kind, list::short};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Mark {
    /// Milliseconds, or the page. A novel counts to 1000.
    pub at: i64,
    pub length: i64,
    /// Marked by hand as watched or read.
    pub done: bool,
    /// Where reading aloud stopped.
    pub sentence: Option<i64>,
}

/// Watched or read to the end, so that nobody starts at the credits.
pub fn is_finished(kind: Kind, at: i64, length: i64) -> bool {
    match kind {
        Kind::Watch => length > 0 && at * 100 >= length * 92,
        Kind::Read if length == 1000 => at >= 950,
        Kind::Read => length > 0 && at >= length - 1,
    }
}

impl Mark {
    fn from_row(row: &Row<'_>) -> base::store::rusqlite::Result<Self> {
        Ok(Self {
            at: row.get("at")?,
            length: row.get("length")?,
            done: row.get("done")?,
            sentence: row.get("sentence")?,
        })
    }

    pub fn is_finished(&self, kind: Kind) -> bool {
        self.done || is_finished(kind, self.at, self.length)
    }
}

impl Library {
    pub fn mark(&self, kind: Kind, source: &str, item: &str, part: &str) -> Result<Option<Mark>> {
        let mark = self.exact_mark(kind, source, item, part)?;
        if mark.is_some() {
            return Ok(mark);
        }
        // A backup of a phone only has a short name for very long ones.
        let name = format!("{source}::{item}::{part}");
        match short(&name, 255) {
            short if short == name => Ok(None),
            short => self.exact_mark(kind, "", "", &short),
        }
    }

    fn exact_mark(&self, kind: Kind, source: &str, item: &str, part: &str) -> Result<Option<Mark>> {
        self.store.read(|database| {
            database
                .prepare_cached(
                    "SELECT * FROM marks WHERE owner = ? AND profile = ? AND kind = ?
                     AND source = ? AND item = ? AND part = ?",
                )?
                .query_row(
                    [
                        &self.who.owner,
                        &self.who.profile,
                        kind.name(),
                        source,
                        item,
                        part,
                    ],
                    Mark::from_row,
                )
                .optional()
        })
    }

    /// All of a title at once, for its page.
    pub fn marks(&self, kind: Kind, source: &str, item: &str) -> Result<Vec<(String, Mark)>> {
        self.store.read(|database| {
            all(
                database,
                "SELECT * FROM marks WHERE owner = ? AND profile = ? AND kind = ?
                 AND source = ? AND item = ?",
                [
                    &self.who.owner,
                    &self.who.profile,
                    kind.name(),
                    source,
                    item,
                ],
                |row| Ok((row.get("part")?, Mark::from_row(row)?)),
            )
        })
    }

    /// Says whether it was finished just now, for the statistics. Call nothing
    /// of this while incognito is on.
    pub fn save_position(
        &self,
        kind: Kind,
        source: &str,
        item: &str,
        part: &str,
        mark: &Mark,
    ) -> Result<bool> {
        let before = self.mark(kind, source, item, part)?;
        self.store.write(|change| {
            change.execute(
                "INSERT INTO marks VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
                 ON CONFLICT DO UPDATE SET at = excluded.at, length = excluded.length,
                     done = done OR excluded.done, sentence = ifnull(excluded.sentence, sentence)",
                params![
                    self.who.owner,
                    self.who.profile,
                    kind.name(),
                    source,
                    item,
                    part,
                    mark.at,
                    mark.length,
                    mark.done,
                    mark.sentence
                ],
            )
        })?;
        let was = before.is_some_and(|before| before.is_finished(kind));
        // Very short videos are trailers and the like.
        let counts = kind == Kind::Read || mark.length >= 60_000;
        Ok(counts && !was && is_finished(kind, mark.at, mark.length))
    }

    /// By hand. Taking it away starts the episode or chapter from the beginning.
    pub fn set_done(
        &self,
        kind: Kind,
        source: &str,
        item: &str,
        parts: &[&str],
        done: bool,
    ) -> Result<()> {
        self.store.write(|change| {
            for part in parts {
                let values = params![
                    self.who.owner,
                    self.who.profile,
                    kind.name(),
                    source,
                    item,
                    part
                ];
                if done {
                    change.execute(
                        "INSERT INTO marks VALUES (?, ?, ?, ?, ?, ?, 0, 0, 1, NULL)
                         ON CONFLICT DO UPDATE SET done = 1",
                        values,
                    )?;
                } else {
                    change.execute(
                        "DELETE FROM marks WHERE owner = ? AND profile = ? AND kind = ?
                         AND source = ? AND item = ? AND part = ?",
                        values,
                    )?;
                }
            }
            Ok(())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_library;

    #[test]
    fn counts_an_episode_once_and_keeps_marks_made_by_hand() {
        let library = test_library("me");
        let save = |at| {
            let mark = Mark {
                at,
                length: 100_000,
                ..Default::default()
            };
            library
                .save_position(Kind::Watch, "s", "i", "1", &mark)
                .unwrap()
        };
        assert!(!save(91_000));
        assert!(save(92_000));
        assert!(!save(95_000));
        library
            .set_done(Kind::Watch, "s", "i", &["1", "2"], true)
            .unwrap();
        assert!(!save(5_000));
        let marks = library.marks(Kind::Watch, "s", "i").unwrap();
        assert_eq!(marks.len(), 2);
        assert!(marks.iter().all(|(_, mark)| mark.is_finished(Kind::Watch)));
        library
            .set_done(Kind::Watch, "s", "i", &["1"], false)
            .unwrap();
        assert_eq!(library.mark(Kind::Watch, "s", "i", "1").unwrap(), None);
    }

    #[test]
    fn a_chapter_ends_with_its_last_page() {
        assert!(is_finished(Kind::Read, 19, 20) && !is_finished(Kind::Read, 18, 20));
        assert!(is_finished(Kind::Read, 950, 1000) && !is_finished(Kind::Read, 949, 1000));
        assert!(!is_finished(Kind::Watch, 0, 0) && !is_finished(Kind::Read, 0, 0));
    }
}
