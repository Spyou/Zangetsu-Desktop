//! In which order Auto Resolve asks the sources. The names are the phones'.

use base::{settings::Settings, store::Store};
use sources::{
    ask::Entry,
    health::{Health, State},
};

use crate::{Result, ids::Kind, matches::Matches};

/// More would only take longer.
const NORMAL: usize = 10;
const FEWEST: usize = 3;
pub const MOST: usize = 20;
/// That many plays prove that a source works. More don't count.
const PROVEN: u32 = 5;

pub struct Order<'a> {
    store: &'a Store,
    settings: Settings<'a>,
}

impl<'a> Order<'a> {
    pub fn new(store: &'a Store) -> Self {
        Self {
            store,
            settings: Settings::new(store),
        }
    }

    fn list(&self, kind: Kind, ending: &str) -> Vec<String> {
        let mut names = vec![kind.bucket()];
        if kind.bucket() == "video" {
            // From before films and anime shared one list.
            names.extend(["anime", "movie"]);
        }
        let mut names = names.into_iter();
        names
            .find_map(|name| {
                self.settings
                    .get(&format!("zmode_source_order.{name}{ending}"))
            })
            .unwrap_or_default()
    }

    fn set_list(&self, kind: Kind, ending: &str, list: &[String]) -> Result<()> {
        let key = format!("zmode_source_order.{}{ending}", kind.bucket());
        Ok(self.settings.set(&key, list)?)
    }

    /// The person's own order, by key. Those that aren't in it come later.
    pub fn own(&self, kind: Kind) -> Vec<String> {
        self.list(kind, "")
    }

    pub fn set_own(&self, kind: Kind, keys: &[String]) -> Result<()> {
        self.set_list(kind, "", keys)
    }

    /// Those that Auto Resolve never asks.
    pub fn off(&self, kind: Kind) -> Vec<String> {
        self.list(kind, ":off")
    }

    pub fn set_off(&self, kind: Kind, keys: &[String]) -> Result<()> {
        self.set_list(kind, ":off", keys)
    }

    /// How many sources it asks for one title.
    pub fn most(&self, kind: Kind) -> usize {
        let key = format!("zmode_source_order.{}:cap", kind.bucket());
        let saved: Option<Vec<usize>> = self.settings.get(&key);
        let most = saved.and_then(|saved| saved.first().copied());
        most.unwrap_or(NORMAL).clamp(FEWEST, MOST)
    }

    pub fn set_most(&self, kind: Kind, most: usize) -> Result<()> {
        let key = format!("zmode_source_order.{}:cap", kind.bucket());
        Ok(self.settings.set(&key, &[most.clamp(FEWEST, MOST)])?)
    }

    fn text(&self, key: &str) -> Option<String> {
        let text: String = self.settings.get(key)?;
        (!text.trim().is_empty()).then_some(text)
    }

    /// The source for all titles of a kind. `None` is Auto Resolve.
    pub fn preferred(&self, kind: Kind) -> Option<String> {
        self.text(&format!("zmode_source.{}", kind.bucket()))
    }

    pub fn set_preferred(&self, kind: Kind, source: Option<&str>) -> Result<()> {
        let key = format!("zmode_source.{}", kind.bucket());
        Ok(match source {
            Some(source) => self.settings.set(&key, source),
            None => self.settings.remove(&key),
        }?)
    }

    /// Where the last manga or novel came from.
    pub fn last_good(&self, kind: Kind) -> Option<String> {
        self.text(&format!("zmode_source.lastGood:{}", kind.bucket()))
    }

    pub fn set_last_good(&self, kind: Kind, source: &str) -> Result<()> {
        let key = format!("zmode_source.lastGood:{}", kind.bucket());
        Ok(self.settings.set(&key, source)?)
    }

    fn plays(&self, source: &str) -> u32 {
        let plays = self.settings.get(&format!("zmode_source_score.{source}"));
        plays.unwrap_or(0)
    }

    pub fn note_play(&self, source: &str) -> Result<()> {
        let plays = self.plays(source).saturating_add(1);
        let key = format!("zmode_source_score.{source}");
        Ok(self.settings.set(&key, &plays)?)
    }

    /// What Auto Resolve asks for a title, one after the other.
    pub fn of(&self, show: &crate::ids::Show, all: &[Entry]) -> Vec<Entry> {
        let (kind, health) = (show.kind, Health::new(self.store));
        let (own, off) = (self.own(kind), self.off(kind));
        let first = [
            Matches::new(self.store).last(show),
            self.last_good(kind).filter(|_| kind.is_reading()),
        ];
        let is_broken = |entry: &Entry| {
            let record = health.of(&entry.key);
            record.is_some_and(|it| it.state == State::Broken) || health.gives_no_links(&entry.key)
        };
        let mut order: Vec<&Entry> = all
            .iter()
            .filter(|entry| entry.is_for(kind.media()))
            .filter(|entry| entry.family != sources::shelf::Kind::Nuvio)
            .filter(|entry| !off.contains(&entry.key))
            .collect();
        order.sort_by_cached_key(|entry| {
            let place = |list: &[String]| {
                let place = list.iter().position(|key| *key == entry.key);
                place.unwrap_or(list.len())
            };
            let first = first
                .iter()
                .position(|key| key.as_ref() == Some(&entry.key));
            let record = health.of(&entry.key);
            (
                first.unwrap_or(usize::MAX),
                place(&own),
                entry.kind != kind.media(),
                is_broken(entry),
                std::cmp::Reverse(self.plays(&entry.key).min(PROVEN)),
                record.map_or(u64::MAX, |record| record.took),
            )
        });
        let most = self.most(kind);
        // One that never had a chance gets the last place, so that it can
        // prove itself.
        let is_new = |entry: &&Entry| self.plays(&entry.key) == 0 && !is_broken(entry);
        if order.len() > most
            && own.is_empty()
            && !order[..most].iter().any(is_new)
            && let Some(place) = order[most..].iter().position(is_new)
        {
            let new = order.remove(most + place);
            order.insert(most - 1, new);
        }
        order.truncate(most);
        order.into_iter().cloned().collect()
    }
}

#[cfg(test)]
pub(crate) fn entry(key: &str, kind: base::models::MediaType) -> Entry {
    Entry {
        key: key.into(),
        name: key.to_uppercase(),
        family: sources::shelf::Kind::Zangetsu,
        kind,
        lang: "en".into(),
        is_adult: false,
        repo: String::new(),
    }
}

#[cfg(test)]
mod tests {
    use base::models::MediaType::{Anime, Manga, Movie};

    use super::*;
    use crate::ids::Show;

    fn names(order: &[Entry]) -> Vec<&str> {
        order.iter().map(|entry| &*entry.key).collect()
    }

    #[test]
    fn asks_the_best_sources_first() {
        let store = Store::in_memory().unwrap();
        let order = Order::new(&store);
        let all = [
            entry("film", Movie),
            entry("new", Anime),
            entry("good", Anime),
            entry("book", Manga),
            entry("off", Anime),
        ];
        let show = Show::new(Kind::Anime, "mal:1");
        order.note_play("good").unwrap();
        order.set_off(Kind::Anime, &["off".into()]).unwrap();
        assert_eq!(names(&order.of(&show, &all)), ["good", "new", "film"]);
        let film = Show::new(Kind::Movie, "tmdb:1");
        assert_eq!(names(&order.of(&film, &all)), ["film", "good", "new"]);
        let manga = Show::new(Kind::Manga, "mal:1");
        assert_eq!(names(&order.of(&manga, &all)), ["book"]);
        // The person's own order counts more, and the last one for this title
        // most.
        order.set_own(Kind::Tv, &["film".into()]).unwrap();
        assert_eq!(names(&order.of(&show, &all)), ["film", "good", "new"]);
        Matches::new(&store).set_last(&show, "new").unwrap();
        assert_eq!(names(&order.of(&show, &all)), ["new", "film", "good"]);
    }

    #[test]
    fn a_new_source_gets_a_chance() {
        let store = Store::in_memory().unwrap();
        let order = Order::new(&store);
        let all: Vec<Entry> = (0..8).map(|one| entry(&one.to_string(), Anime)).collect();
        for entry in &all[..7] {
            order.note_play(&entry.key).unwrap();
        }
        order.set_most(Kind::Anime, 1).unwrap();
        let show = Show::new(Kind::Anime, "mal:1");
        assert_eq!(names(&order.of(&show, &all)), ["0", "1", "7"]);
    }

    #[test]
    fn reads_what_a_phone_chose() {
        let store = Store::in_memory().unwrap();
        let settings = Settings::new(&store);
        settings.set("zmode_source_order.anime", &["a"]).unwrap();
        settings.set("zmode_source_order.video:cap", &[99]).unwrap();
        settings.set("zmode_source.video", " ").unwrap();
        let order = Order::new(&store);
        assert_eq!(order.own(Kind::Movie), ["a"]);
        assert_eq!(order.most(Kind::Movie), MOST);
        assert_eq!(order.preferred(Kind::Movie), None);
        order.set_preferred(Kind::Manga, Some("m")).unwrap();
        assert_eq!(order.preferred(Kind::Manga).as_deref(), Some("m"));
        assert_eq!(order.preferred(Kind::Movie), None);
    }
}
