//! Which title of a source is which one of a catalogue. Saved as on the
//! phones, so a backup brings the matches that were made by hand.

use base::{models::MediaItem, settings::Settings, store::Store};
use serde::{Deserialize, Serialize};

use crate::{Result, ids::Show};

const BOX: &str = "zmode_matches.";

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Match {
    pub source_id: String,
    /// Empty when only the source was chosen, and it doesn't have the title.
    pub show_url: String,
    #[serde(default)]
    pub show_id: String,
    #[serde(default)]
    pub show_title: String,
    /// The person chose it. Nothing else may replace it.
    #[serde(default)]
    pub pinned: bool,
    /// The catalogue's name, for the page with all matches made by hand.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
}

impl Match {
    pub fn of(item: &MediaItem) -> Self {
        Self {
            source_id: item.source_id.clone(),
            show_url: item.url.clone(),
            show_id: item.id.clone(),
            show_title: item.title.clone(),
            pinned: false,
            title: None,
        }
    }
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Last {
    source_id: String,
    at: i64,
}

pub struct Matches<'a>(&'a Store);

impl<'a> Matches<'a> {
    pub fn new(store: &'a Store) -> Self {
        Self(store)
    }

    fn settings(&self) -> Settings<'a> {
        Settings::new(self.0)
    }

    fn key(show: &Show, source: &str) -> String {
        format!("{BOX}{}@{source}", show.key())
    }

    pub fn get(&self, show: &Show, source: &str) -> Option<Match> {
        self.settings().get(&Self::key(show, source))
    }

    /// Never replaces one that the person chose.
    pub fn save(&self, show: &Show, new: &Match) -> Result<()> {
        if self.get(show, &new.source_id).is_some_and(|old| old.pinned) {
            return Ok(());
        }
        Ok(self.settings().set(&Self::key(show, &new.source_id), new)?)
    }

    /// From now on, the title only comes from there.
    pub fn pin(&self, show: &Show, new: Match) -> Result<()> {
        self.unpin(show)?;
        let new = Match {
            pinned: true,
            ..new
        };
        Ok(self
            .settings()
            .set(&Self::key(show, &new.source_id), &new)?)
    }

    fn of(&self, show: &Show) -> Vec<(String, Match)> {
        self.read(&format!("{BOX}{}@", show.key()))
    }

    fn read(&self, start: &str) -> Vec<(String, Match)> {
        let all = self.settings().all(start).unwrap_or_default();
        all.into_iter()
            .filter_map(|(key, text)| Some((key, serde_json::from_str(&text).ok()?)))
            .collect()
    }

    /// Auto Resolve decides again.
    pub fn unpin(&self, show: &Show) -> Result<()> {
        for (key, found) in self.of(show) {
            if found.show_url.is_empty() {
                self.settings().remove(&key)?;
            } else if found.pinned {
                let found = Match {
                    pinned: false,
                    ..found
                };
                self.settings().set(&key, &found)?;
            }
        }
        Ok(())
    }

    /// Searches for it again next time, such as after its page is gone.
    pub fn forget(&self, show: &Show, source: &str) -> Result<()> {
        Ok(self.settings().remove(&Self::key(show, source))?)
    }

    pub fn pinned(&self, show: &Show) -> Option<Match> {
        let mut all = self.of(show).into_iter();
        all.find_map(|(_, found)| found.pinned.then_some(found))
    }

    /// All that were made by hand, by name.
    pub fn by_hand(&self) -> Vec<(Show, Match)> {
        let mut all: Vec<(Show, Match)> = self
            .read(BOX)
            .into_iter()
            .filter(|(_, found)| found.pinned)
            .filter_map(|(key, found)| {
                let (show, _) = key.strip_prefix(BOX)?.split_once('@')?;
                Some((Show::from_key(show)?, found))
            })
            .collect();
        all.sort_by_cached_key(|(_, found)| {
            let title = found.title.as_ref().unwrap_or(&found.show_title);
            title.to_lowercase()
        });
        all
    }

    fn last_key(show: &Show) -> String {
        format!("{BOX}last:{}", show.key())
    }

    /// The source that played it last.
    pub fn last(&self, show: &Show) -> Option<String> {
        let last: Last = self.settings().get(&Self::last_key(show))?;
        (!last.source_id.is_empty()).then_some(last.source_id)
    }

    pub fn set_last(&self, show: &Show, source: &str) -> Result<()> {
        let last = Last {
            source_id: source.into(),
            at: jiff::Timestamp::now().as_millisecond(),
        };
        Ok(self.settings().set(&Self::last_key(show), &last)?)
    }

    pub fn forget_last(&self, show: &Show) -> Result<()> {
        Ok(self.settings().remove(&Self::last_key(show))?)
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::ids::Kind;

    fn found(source: &str) -> Match {
        Match {
            source_id: source.into(),
            show_url: format!("/{source}"),
            show_id: "1".into(),
            show_title: "B".into(),
            pinned: false,
            title: None,
        }
    }

    #[test]
    fn a_choice_by_hand_stays() {
        let store = Store::in_memory().unwrap();
        let matches = Matches::new(&store);
        let show = Show::new(Kind::Anime, "mal:1");
        matches.save(&show, &found("a")).unwrap();
        assert_eq!(matches.pinned(&show), None);
        matches.pin(&show, found("b")).unwrap();
        matches.save(&show, &found("b")).unwrap();
        assert_eq!(matches.pinned(&show).unwrap().source_id, "b");
        // Only one at a time.
        matches.pin(&show, found("a")).unwrap();
        assert!(!matches.get(&show, "b").unwrap().pinned);
        let all = matches.by_hand();
        assert!(all.len() == 1 && all[0].0 == show);
        matches.unpin(&show).unwrap();
        assert!(matches.by_hand().is_empty() && matches.get(&show, "a").is_some());
        matches.set_last(&show, "a").unwrap();
        assert_eq!(matches.last(&show).as_deref(), Some("a"));
        assert!(matches.by_hand().is_empty());
    }

    #[test]
    fn reads_the_matches_of_a_phone() {
        let store = Store::in_memory().unwrap();
        let saved = json!({ "sourceId": "cs:A", "showUrl": "/x", "showId": "x",
                            "showTitle": "X", "pinned": true });
        Settings::new(&store)
            .set("zmode_matches.manga:mal:7@cs:A", &saved)
            .unwrap();
        let (show, found) = Matches::new(&store).by_hand().remove(0);
        assert_eq!(
            (show.key().as_str(), &*found.show_url),
            ("manga:mal:7", "/x")
        );
        assert_eq!(serde_json::to_value(&found).unwrap(), saved);
    }
}
