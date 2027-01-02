//! Which sources work. A search may leave out one that just failed, but never
//! for long: sites come back.

use std::{
    sync::{
        Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed},
    },
    time::{Duration, Instant},
};

use base::{http, settings::Settings, store::Store};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::{Error, Result, slot::lock};

const SKIP: i64 = 30 * 60 * 1000;
const SLOW: Duration = Duration::from_secs(4);
/// That many different titles without any link mean that the source is broken.
const BROKEN_TITLES: usize = 6;
const REMEMBER: i64 = 14 * 24 * 60 * 60 * 1000;
const AT_ONCE: usize = 5;
/// Nearly every site has something for one of these.
const WORDS: [&str; 3] = ["one", "the", "love"];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum State {
    Works,
    Slow,
    /// It answers, but found nothing.
    Empty,
    /// Its site wants to see a person first.
    Check,
    Timeout,
    Broken,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Record {
    pub state: State,
    /// Milliseconds since 1970.
    pub at: i64,
    /// How long it took, in milliseconds.
    pub took: u64,
}

impl Record {
    /// Old news say nothing about now.
    pub fn is_recent(&self) -> bool {
        now() - self.at < SKIP
    }
}

fn now() -> i64 {
    jiff::Timestamp::now().as_millisecond()
}

pub struct Health<'a>(Settings<'a>);

impl<'a> Health<'a> {
    pub fn new(store: &'a Store) -> Self {
        Self(Settings::new(store))
    }

    pub fn of(&self, source: &str) -> Option<Record> {
        self.0.get(&format!("source.health.{source}"))
    }

    /// Only one that really failed. Slow ones and checks are for the person to
    /// decide.
    pub fn is_skipped(&self, source: &str) -> bool {
        let record = self.of(source);
        record.is_some_and(|it| it.state == State::Broken && it.is_recent())
    }

    /// After a search, with how many titles it found.
    pub fn note(&self, source: &str, found: &Result<usize>, took: Duration) -> Result<State> {
        let state = match found {
            Err(error) => state_of(error),
            Ok(_) if took > SLOW => State::Slow,
            Ok(0) => State::Empty,
            Ok(_) => State::Works,
        };
        self.save(source, state, took)?;
        Ok(state)
    }

    pub(crate) fn save(&self, source: &str, state: State, took: Duration) -> Result<()> {
        let record = Record {
            state,
            at: now(),
            took: u64::try_from(took.as_millis()).unwrap_or(u64::MAX),
        };
        Ok(self.0.set(&format!("source.health.{source}"), &record)?)
    }

    /// The person tries it again.
    pub fn forget(&self, source: &str) -> Result<()> {
        Ok(self.0.remove(&format!("source.health.{source}"))?)
    }

    fn failures(&self, source: &str) -> Map<String, Value> {
        let saved = self.0.get(&format!("source.links.{source}"));
        let mut saved: Map<String, Value> = saved.unwrap_or_default();
        let oldest = now() - REMEMBER;
        saved.retain(|_, at| at.as_i64().is_some_and(|at| at >= oldest));
        saved
    }

    /// Whether a title had a link. One that had is enough to trust the source.
    pub fn note_links(&self, source: &str, title: &str, worked: bool) -> Result<()> {
        let key = format!("source.links.{source}");
        if worked {
            return Ok(self.0.remove(&key)?);
        }
        let mut failures = self.failures(source);
        failures.insert(title.into(), now().into());
        Ok(self.0.set(&key, &failures)?)
    }

    /// It still finds titles, but none of them plays.
    pub fn gives_no_links(&self, source: &str) -> bool {
        self.failures(source).len() >= BROKEN_TITLES
    }
}

pub(crate) fn state_of(error: &Error) -> State {
    match error {
        error if error.check().is_some() => State::Check,
        Error::Web(http::Error::Timeout)
        | Error::Script(scripts::Error::Timeout)
        | Error::Engine(engines::Error::Timeout(_)) => State::Timeout,
        _ => State::Broken,
    }
}

/// Tries sources, a few at a time. `search` gives how many titles a source
/// finds for a word, and `done` gets each result when it is there.
pub fn test_all(
    store: &Store,
    sources: &[String],
    search: impl Fn(&str, &str) -> Result<usize> + Sync,
    stop: &AtomicBool,
    done: impl FnMut(&str, Record) + Send,
) -> Result<()> {
    let (next, done) = (AtomicUsize::new(0), Mutex::new(done));
    let problem = Mutex::new(None);
    let work = || {
        let health = Health::new(store);
        while let Some(source) = sources.get(next.fetch_add(1, Relaxed)) {
            if stop.load(Relaxed) {
                return;
            }
            let (mut found, mut took) = (Ok(0), Duration::ZERO);
            for word in WORDS {
                let began = Instant::now();
                found = search(source, word);
                took = began.elapsed();
                if !matches!(found, Ok(0)) || stop.load(Relaxed) {
                    break;
                }
            }
            match health.note(source, &found, took) {
                Ok(_) => {
                    if let Some(record) = health.of(source) {
                        lock(&done)(source, record);
                    }
                }
                Err(error) => *lock(&problem) = Some(error),
            }
        }
    };
    std::thread::scope(|scope| {
        for _ in 0..AT_ONCE.min(sources.len()) {
            scope.spawn(work);
        }
    });
    let problem = lock(&problem).take();
    problem.map_or(Ok(()), Err)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tests_all_sources_and_remembers_the_broken_ones() {
        let store = Store::in_memory().unwrap();
        let sources: Vec<String> = ["good", "odd", "empty", "bad", "check"]
            .map(str::to_owned)
            .into();
        let search = |source: &str, word: &str| match (source, word) {
            ("good", _) | ("odd", "love") => Ok(3),
            ("odd" | "empty", _) => Ok(0),
            ("check", _) => Err(Error::Script(scripts::Error::Check {
                url: "https://a.test".into(),
            })),
            _ => Err(Error::Wrong("broken".into())),
        };
        let mut seen = Vec::new();
        let stop = AtomicBool::new(false);
        test_all(&store, &sources, search, &stop, |source, record| {
            seen.push((source.to_owned(), record.state));
        })
        .unwrap();
        seen.sort_by(|left, right| left.0.cmp(&right.0));
        let states: Vec<_> = seen.iter().map(|(_, state)| *state).collect();
        assert_eq!(
            states,
            [
                State::Broken,
                State::Check,
                State::Empty,
                State::Works,
                State::Works
            ]
        );
        let health = Health::new(&store);
        let skipped = sources.iter().filter(|source| health.is_skipped(source));
        assert_eq!(skipped.collect::<Vec<_>>(), ["bad"]);
        health.forget("bad").unwrap();
        assert!(!health.is_skipped("bad"));
    }

    #[test]
    fn only_many_different_titles_make_a_source_broken() {
        let store = Store::in_memory().unwrap();
        let health = Health::new(&store);
        for _ in 0..20 {
            health.note_links("s", "same", false).unwrap();
        }
        assert!(!health.gives_no_links("s"));
        for title in 0..5 {
            health.note_links("s", &title.to_string(), false).unwrap();
        }
        assert!(health.gives_no_links("s"));
        health.note_links("s", "other", true).unwrap();
        assert!(!health.gives_no_links("s"));
    }
}
