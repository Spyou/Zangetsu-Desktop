//! All catalogues together: the chosen one, and the other one when it doesn't
//! answer.

use std::{
    collections::HashMap,
    sync::{
        Arc, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicBool, Ordering::Relaxed},
    },
    time::{Duration, Instant},
};

use base::{
    answers::Answers,
    http::Http,
    models::{Episode, MediaDetail, MediaItem, MediaType},
    settings::Settings,
    store::Store,
    titles,
};
use sources::Row;

use crate::{
    Error, Found, Result, Season, Sites, Web, anilist, anime_links,
    choices::{Choices, Provider},
    episodes::{self, Anime},
    filters::Filters,
    ids::{Kind, SOURCE, Show},
    mal, seasons, simkl, tmdb,
};

const GENRES: Duration = Duration::from_secs(7 * 24 * 60 * 60);

/// What a search for a source needs to know about a title.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Known {
    pub title: String,
    /// In every language, and the short names.
    pub other_titles: Vec<String>,
    pub mal_id: Option<i64>,
    /// Season and how many episodes it has, when the catalogue counts through
    /// all of them.
    pub seasons: Vec<(i64, i64)>,
    /// Whether the whole page was read, and not only a row.
    pub whole: bool,
}

/// An answer, and who gave it.
#[derive(Clone, Debug, PartialEq)]
pub struct From<T> {
    pub found: T,
    pub provider: Provider,
    /// The chosen catalogue didn't answer.
    pub stand_in: bool,
}

pub struct Catalogues {
    store: Arc<Store>,
    http: Http,
    sites: Sites,
    /// A profile for children never sees titles for adults.
    adult_allowed: AtomicBool,
    rest: Mutex<Option<Instant>>,
    known: Mutex<HashMap<String, Known>>,
}

type SavedRows = Vec<(String, Vec<MediaItem>, Option<String>)>;

impl Catalogues {
    pub fn new(store: Arc<Store>, http: Http) -> Self {
        Self::at(store, http, Sites::default())
    }

    pub fn at(store: Arc<Store>, http: Http, sites: Sites) -> Self {
        Self {
            store,
            http,
            sites,
            adult_allowed: AtomicBool::new(false),
            rest: Mutex::default(),
            known: Mutex::default(),
        }
    }

    pub fn allow_adult(&self, allowed: bool) {
        self.adult_allowed.store(allowed, Relaxed);
    }

    pub fn choices(&self) -> Choices<'_> {
        Choices::new(Settings::new(&self.store))
    }

    fn answers(&self) -> Answers<'_> {
        Answers::new(&self.store)
    }

    fn web(&self) -> Web<'_> {
        let choices = self.choices();
        Web {
            http: &self.http,
            sites: &self.sites,
            language: choices.language(),
            adult: self.adult_allowed.load(Relaxed) && choices.adult(),
            rest: &self.rest,
        }
    }

    fn known(&self) -> MutexGuard<'_, HashMap<String, Known>> {
        self.known.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn remember<'i>(&self, items: impl IntoIterator<Item = &'i MediaItem>) {
        let mut known = self.known();
        for item in items {
            let Some(show) = Show::from_url(&item.url) else {
                continue;
            };
            let entry = known.entry(show.key()).or_default();
            if !entry.whole {
                let others = item.english_title.iter().chain(&item.shown.other_titles);
                *entry = Known {
                    title: item.title.clone(),
                    other_titles: others.cloned().collect(),
                    mal_id: item.mal_id,
                    ..Known::default()
                };
            }
        }
    }

    /// Asks the chosen catalogue, or `prefer`. When it fails, or `is_poor` says
    /// that its answer is, the other one may have a better one.
    fn ask<T>(
        &self,
        kind: Kind,
        prefer: Option<Provider>,
        ask: impl Fn(&Web<'_>, Provider) -> Result<T>,
        is_poor: impl Fn(&T) -> bool,
    ) -> Result<From<T>> {
        let first = prefer
            .filter(|one| one.is_for(kind))
            .unwrap_or_else(|| self.choices().provider(kind));
        let web = self.web();
        let answer = ask(&web, first);
        if answer.as_ref().is_ok_and(|answer| !is_poor(answer)) {
            return answer.map(|found| From {
                found,
                provider: first,
                stand_in: false,
            });
        }
        match ask(&web, first.other()) {
            Ok(found) if !is_poor(&found) => Ok(From {
                found,
                provider: first.other(),
                stand_in: true,
            }),
            // The first one says best what is wrong.
            _ => answer.map(|found| From {
                found,
                provider: first,
                stand_in: false,
            }),
        }
    }

    fn home_key(&self, kind: Kind) -> String {
        let web = self.web();
        let provider = self.choices().provider(kind).key();
        let adult = if web.adult { ".adult" } else { "" };
        let kind = if kind.is_film() { "film" } else { kind.name() };
        format!("home.{kind}.{provider}.{:?}{adult}", web.language)
    }

    /// The rows from the last time, with how old they are. Show them at once,
    /// and ask for new ones with [`Self::home`].
    pub fn saved_home(&self, kind: Kind) -> Option<(Vec<Row>, Duration)> {
        let (rows, age) = self.answers().get::<SavedRows>(&self.home_key(kind))?;
        let rows: Vec<Row> = rows
            .into_iter()
            .map(|(title, items, more)| Row { title, items, more })
            .collect();
        self.remember(rows.iter().flat_map(|row| &row.items));
        Some((rows, age))
    }

    /// Films and series share one page.
    pub fn home(&self, kind: Kind) -> Result<From<Vec<Row>>> {
        let key = self.home_key(kind);
        let mut home = self.ask(
            kind,
            None,
            |web, provider| match provider {
                Provider::AniList => anilist::home(web, kind),
                Provider::Mal => mal::home(web, kind),
                Provider::Tmdb => tmdb::home(web),
                Provider::Simkl => simkl::home(web),
            },
            Vec::is_empty,
        )?;
        for row in &mut home.found {
            // A row can only go on where it began.
            let more = row.more.take();
            row.more = more.map(|more| format!("{}|{more}", home.provider.key()));
        }
        self.remember(home.found.iter().flat_map(|row| &row.items));
        if !home.stand_in && !home.found.is_empty() {
            let rows = home.found.iter();
            let rows: Vec<_> = rows
                .map(|row| (&row.title, &row.items, &row.more))
                .collect();
            self.answers().put(&key, &rows)?;
        }
        Ok(home)
    }

    /// More of a row of [`Self::home`], by its `more`. Pages start at 1.
    pub fn more(&self, kind: Kind, row: &str, page: u32) -> Result<Found> {
        let (provider, row) = row.split_once('|').ok_or(Error::Nothing)?;
        let provider = Provider::ALL.into_iter().find(|one| one.key() == provider);
        let web = self.web();
        let found = match provider.ok_or(Error::Nothing)? {
            Provider::AniList => anilist::more(&web, kind, row, page),
            Provider::Mal => mal::more(&web, kind, row, page),
            Provider::Tmdb => tmdb::more(&web, row, page),
            Provider::Simkl => simkl::more(&web, row, page),
        }?;
        self.remember(&found);
        Ok(found)
    }

    /// Nothing in `words` lists what fits the filters.
    pub fn search(
        &self,
        kind: Kind,
        words: &str,
        filters: &Filters,
        page: u32,
        prefer: Option<Provider>,
    ) -> Result<From<Found>> {
        // Only some can do that.
        let needs = filters.narrow() || words.trim().is_empty();
        let prefer = Some(prefer.unwrap_or_else(|| self.choices().provider(kind))).map(|one| {
            if needs && !one.has_filters() {
                one.other()
            } else {
                one
            }
        });
        let ask = |web: &Web<'_>, provider: Provider| match provider {
            Provider::AniList => anilist::search(web, kind, words, filters, page),
            Provider::Tmdb => tmdb::search(web, kind, words, filters, page),
            _ if needs => Err(Error::Nothing),
            Provider::Mal => mal::search(web, kind, words, page),
            Provider::Simkl => simkl::search(web, words, page),
        };
        let found = self.ask(kind, prefer, ask, |_| false)?;
        self.remember(&found.found);
        Ok(found)
    }

    /// What can be searched for, the chosen one first.
    pub fn providers(&self, kind: Kind) -> [Provider; 2] {
        let first = self.choices().provider(kind);
        [first, first.other()]
    }

    /// Everything about a title. Its episodes are those of the catalogue;
    /// [`crate::place::merge`] puts those of a source in.
    pub fn detail(&self, show: &Show) -> Result<From<MediaDetail>> {
        let detail = self.ask(
            show.kind,
            None,
            |web, provider| match provider {
                Provider::AniList => anilist::page(web, show),
                Provider::Mal => mal::page(web, show),
                Provider::Tmdb => tmdb::page(web, show),
                Provider::Simkl => simkl::page(web, show),
            },
            |_| false,
        )?;
        let found = &detail.found;
        let others = found.english_title.iter().chain(&found.other_titles);
        let others = others.chain(&found.native_title).chain(&found.synonyms);
        let mut seasons: Vec<(i64, i64)> = Vec::new();
        for season in found.episodes.iter().filter_map(|one| one.season) {
            match seasons.last_mut() {
                Some((last, count)) if *last == season => *count += 1,
                _ => seasons.push((season, 1)),
            }
        }
        let known = Known {
            title: found.title.clone(),
            other_titles: others.cloned().collect(),
            mal_id: found.mal_id,
            seasons,
            whole: true,
        };
        self.known().insert(show.key(), known);
        Ok(detail)
    }

    /// Fills in the names and pictures of episodes. Quick when they are known.
    pub fn describe(&self, show: &Show, episodes: &mut [Episode]) {
        episodes::describe(&self.web(), self.answers(), show, episodes);
    }

    /// The names to look for on sources. Asks the catalogue when only part of
    /// them is known.
    pub fn about(&self, show: &Show) -> Result<Known> {
        let known = self.known().get(&show.key()).cloned();
        if let Some(known) = known.as_ref().filter(|known| known.whole) {
            return Ok(known.clone());
        }
        match (self.detail(show), known) {
            (Ok(_), _) => self.known().get(&show.key()).cloned().ok_or(Error::Nothing),
            (Err(_), Some(known)) => Ok(known),
            (Err(error), None) => Err(error),
        }
    }

    /// The other seasons of an anime.
    pub fn seasons(&self, show: &Show) -> Result<Vec<Season>> {
        if show.kind != Kind::Anime {
            return Ok(Vec::new());
        }
        seasons::of(&self.web(), self.answers(), show)
    }

    /// Where TMDB has an anime, and its episodes.
    pub fn anime(&self, show: &Show) -> Result<Anime> {
        episodes::anime(&self.web(), self.answers(), show)
    }

    /// The anime that a film or series of TMDB is. Ask it before saving one,
    /// then use [`anime_links::to_save`].
    pub fn find_anime(&self, item: &MediaItem) -> Result<Option<Show>> {
        anime_links::find(&self.web(), &self.store, item)
    }

    /// The title in the catalogue that a source's title is. `None` when it
    /// isn't sure.
    pub fn of_source(&self, item: &MediaItem) -> Result<Option<MediaItem>> {
        if item.source_id == SOURCE {
            return Ok(Some(item.clone()));
        }
        let kind = match item.kind {
            MediaType::Anime => Kind::Anime,
            MediaType::Movie => Kind::Movie,
            MediaType::Manga => Kind::Manga,
            MediaType::Novel => Kind::Novel,
        };
        let found = self.search(kind, &item.title, &Filters::default(), 1, None)?;
        let found = found.found;
        let by_number = found
            .iter()
            .position(|one| one.mal_id.is_some() && one.mal_id == item.mal_id);
        let by_name = || {
            found.iter().position(|one| {
                let others = one.shown.other_titles.iter();
                titles::is_same(one, &item.title, None)
                    || others.into_iter().any(|title| {
                        let title = MediaItem::new("", one.kind, "", title.as_str());
                        titles::is_same(&title, &item.title, None)
                    })
            })
        };
        Ok(by_number.or_else(by_name).map(|place| found[place].clone()))
    }

    /// The genres to choose from.
    pub fn genres(&self, kind: Kind) -> Vec<String> {
        let web = self.web();
        let live = if kind.is_film() {
            Vec::new()
        } else {
            let saved = self.answers().get::<Vec<String>>("genres");
            match saved {
                Some((genres, age)) if age < GENRES => genres,
                saved => match anilist::genres(&web) {
                    Ok(genres) if !genres.is_empty() => {
                        let _ = self.answers().put("genres", &genres);
                        genres
                    }
                    _ => saved.map(|(genres, _)| genres).unwrap_or_default(),
                },
            }
        };
        crate::filters::genres(kind, &live, web.adult)
    }

    /// The other app's setting changed, or the person pressed refresh.
    pub fn forget(&self) {
        self.known().clear();
    }
}

#[cfg(test)]
mod tests;
