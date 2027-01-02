//! Auto Resolve: finds a title of a catalogue on the sources, and its links.

use std::{
    collections::{HashMap, HashSet},
    sync::{
        Arc, Condvar, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicBool, Ordering::Relaxed},
    },
    time::{Duration, Instant},
};

use base::{
    models::{Episode, MediaDetail, MediaItem, VideoSource},
    store::Store,
    titles::{self, Wanted},
};
use sources::{
    all::All,
    ask::Entry,
    health::{Health, State},
    nuvio,
    shelf::Kind as Family,
};

use crate::{
    Result,
    catalogues::{Catalogues, Known},
    ids::{Kind, Show},
    matches::{Match, Matches},
    order::Order,
    place,
    race::{Runner, Work, race},
};

/// For one of many.
const LIMIT: Duration = Duration::from_secs(20);
/// For the one that the person chose.
const LONG_LIMIT: Duration = Duration::from_secs(60);
/// For finding out which sources have an episode.
const SHORT_LIMIT: Duration = Duration::from_secs(8);
const REST: Duration = Duration::from_secs(10 * 60);
const REMEMBER_NOTHING: Duration = Duration::from_secs(5 * 60);
const REMEMBER_EPISODES: Duration = Duration::from_secs(5 * 60);
/// Names to try after the first one.
const OTHER_NAMES: usize = 3;

/// Why a source gave nothing.
#[derive(Clone, Debug, PartialEq)]
pub enum Reason {
    /// It took too long.
    Slow,
    /// It was too slow before, so it wasn't asked.
    Resting,
    /// Its site wants to see a person first. With the page, when it is known.
    Check(Option<String>),
    /// It failed before, so it wasn't asked.
    Broken,
    Failed(String),
    /// The links that it gave didn't play.
    DeadLinks,
    NoTitle,
    NoEpisode,
    NoLinks,
}

/// Nobody has it. Says why, to help the person.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Missing {
    /// One has the title, but not the episode or no link.
    pub had_title: bool,
    /// The name of the source that the person chose. No other was asked.
    pub chosen: Option<String>,
    /// By name.
    pub reasons: Vec<(String, Reason)>,
    /// Nobody was there to ask.
    pub no_sources: bool,
}

impl std::fmt::Display for Missing {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if self.no_sources {
            return f.write_str("No source for this kind of title is installed");
        }
        match (&self.chosen, self.had_title) {
            (Some(name), true) => write!(f, "{name} has no link for this episode")?,
            (Some(name), false) => write!(f, "{name} doesn't have this title")?,
            (None, true) => f.write_str("No source has a link for this episode")?,
            (None, false) => f.write_str("No source has this title")?,
        }
        let names = |is_it: fn(&Reason) -> bool| {
            let found = self.reasons.iter().filter(|(_, reason)| is_it(reason));
            let names: Vec<&str> = found.map(|(name, _)| name.as_str()).collect();
            match names.as_slice() {
                [] => None,
                [one] => Some((*one).to_owned()),
                [one, other] => Some(format!("{one} and {other}")),
                [one, others @ ..] => Some(format!("{one} and {} others", others.len())),
            }
        };
        let why = [
            (names(|why| *why == Reason::Slow), "took too long to answer"),
            (
                names(|why| *why == Reason::DeadLinks),
                "gave links that don't open",
            ),
            (
                names(|why| matches!(why, Reason::Check(_))),
                "needs a check in the browser window",
            ),
            (
                names(|why| *why == Reason::Resting),
                "was left out after being too slow",
            ),
            (
                names(|why| matches!(why, Reason::Broken | Reason::Failed(_))),
                "doesn't work right now",
            ),
        ];
        let why = why.into_iter().find_map(|(names, why)| Some((names?, why)));
        why.map_or(Ok(()), |(names, why)| write!(f, ". {names} {why}"))
    }
}

/// The sources of a profile. Tests use made-up ones.
pub trait Ask: Send + Sync {
    fn list(&self) -> sources::Result<Vec<Entry>>;
    fn find(&self, source: &str, words: &str) -> sources::Result<Vec<MediaItem>>;
    fn episodes(&self, source: &str, url: &str, dubbed: bool) -> sources::Result<Vec<Episode>>;
    fn videos(
        &self,
        source: &str,
        episode: &str,
        found: &mut dyn FnMut(VideoSource) -> bool,
    ) -> sources::Result<()>;
    fn plugin_videos(
        &self,
        source: &str,
        wanted: &nuvio::Wanted,
        stop: &AtomicBool,
    ) -> sources::Result<Vec<VideoSource>>;
}

pub struct Installed {
    pub all: Arc<All>,
    pub profile: String,
}

impl Ask for Installed {
    fn list(&self) -> sources::Result<Vec<Entry>> {
        self.all.list(&self.profile)
    }

    fn find(&self, source: &str, words: &str) -> sources::Result<Vec<MediaItem>> {
        self.all.find(source, words, 1)
    }

    fn episodes(&self, source: &str, url: &str, dubbed: bool) -> sources::Result<Vec<Episode>> {
        self.all.episodes(source, url, dubbed)
    }

    fn videos(
        &self,
        source: &str,
        episode: &str,
        found: &mut dyn FnMut(VideoSource) -> bool,
    ) -> sources::Result<()> {
        self.all.videos(source, episode, found)
    }

    fn plugin_videos(
        &self,
        source: &str,
        wanted: &nuvio::Wanted,
        stop: &AtomicBool,
    ) -> sources::Result<Vec<VideoSource>> {
        let key = Some(crate::TMDB_KEY);
        self.all
            .plugin_videos(&self.profile, source, wanted, key, stop)
    }
}

/// A link, and where it comes from.
#[derive(Clone, Debug, PartialEq)]
pub struct Link {
    pub found: Match,
    /// The episode's address on the source.
    pub episode: String,
    pub video: VideoSource,
}

/// The episode to look for.
#[derive(Clone, Debug, PartialEq)]
pub struct Want {
    pub show: Show,
    pub number: i64,
    pub dubbed: bool,
}

impl Want {
    fn key(&self) -> String {
        let dub = if self.dubbed { "|dub" } else { "" };
        format!("{}{dub}", self.show.episode_url(self.number))
    }
}

#[derive(Default)]
struct Seen {
    /// Who played an episode, so that it is asked first and alone.
    winners: HashMap<String, String>,
    nothing: HashMap<String, (Instant, Missing)>,
    /// Too slow lately.
    resting: HashMap<String, Instant>,
    dead: HashMap<String, HashSet<String>>,
    episodes: HashMap<(String, String, bool), (Instant, Vec<Episode>)>,
    /// Searches that go on, so that two don't ask the same.
    asking: HashSet<(String, String)>,
}

pub struct Finder {
    inner: Arc<Inner>,
}

struct Inner {
    store: Arc<Store>,
    catalogues: Arc<Catalogues>,
    ask: Arc<dyn Ask>,
    state: Mutex<Seen>,
    answered: Condvar,
}

fn reason(error: &sources::Error) -> Reason {
    match error {
        error if error.check().is_some() => Reason::Check(error.check()),
        error => Reason::Failed(error.to_string()),
    }
}

impl Inner {
    fn state(&self) -> MutexGuard<'_, Seen> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn matches(&self) -> Matches<'_> {
        Matches::new(&self.store)
    }

    /// Searches for the title on one source, by all of its names.
    fn search(
        &self,
        show: &Show,
        known: &Known,
        source: &str,
        stop: &AtomicBool,
    ) -> std::result::Result<Match, Reason> {
        let others: Vec<&str> = known.other_titles.iter().map(String::as_str).collect();
        let wanted = Wanted {
            title: &known.title,
            other_titles: &others,
            mal_id: known.mal_id,
        };
        let mut seen = HashSet::new();
        let names = std::iter::once(known.title.as_str()).chain(others.iter().copied());
        let names = names.filter(|name| {
            let plain = titles::normalize(name);
            !plain.is_empty() && seen.insert(plain)
        });
        let (mut answered, mut problem) = (false, None);
        for name in names.take(1 + OTHER_NAMES) {
            if stop.load(Relaxed) {
                return Err(Reason::Slow);
            }
            let found = match self.ask.find(source, name) {
                Ok(found) => found,
                Err(error) => {
                    problem = Some(reason(&error));
                    // The others would fail as well.
                    if matches!(problem, Some(Reason::Check(_))) {
                        break;
                    }
                    continue;
                }
            };
            answered = true;
            let best = titles::best(&found, &wanted).filter(|item| titles::matches(item, &wanted));
            if let Some(item) = best {
                let found = Match {
                    source_id: source.into(),
                    ..Match::of(item)
                };
                let _ = self.matches().save(show, &found);
                return Ok(found);
            }
        }
        Err(problem.filter(|_| !answered).unwrap_or(Reason::NoTitle))
    }

    /// The saved match, or a new search.
    fn match_on(
        &self,
        show: &Show,
        known: &Known,
        source: &str,
        stop: &AtomicBool,
    ) -> std::result::Result<Match, Reason> {
        let key = (show.key(), source.to_owned());
        let mut state = self.state();
        while state.asking.contains(&key) {
            if stop.load(Relaxed) {
                return Err(Reason::Slow);
            }
            let wait = self
                .answered
                .wait_timeout(state, Duration::from_millis(200));
            state = wait.unwrap_or_else(PoisonError::into_inner).0;
        }
        if let Some(found) = self.matches().get(show, source)
            && !found.show_url.is_empty()
        {
            return Ok(found);
        }
        state.asking.insert(key.clone());
        drop(state);
        let asked = std::panic::AssertUnwindSafe(|| self.search(show, known, source, stop));
        let found = std::panic::catch_unwind(asked);
        self.state().asking.remove(&key);
        self.answered.notify_all();
        found.unwrap_or_else(|_| Err(Reason::Failed("The source stopped".into())))
    }

    /// Kept for a moment: the page of a title reads them, and then the player.
    fn episodes(&self, found: &Match, dubbed: bool) -> std::result::Result<Vec<Episode>, Reason> {
        let key = (found.source_id.clone(), found.show_url.clone(), dubbed);
        if let Some((at, episodes)) = self.state().episodes.get(&key)
            && at.elapsed() < REMEMBER_EPISODES
        {
            return Ok(episodes.clone());
        }
        let episodes = self
            .ask
            .episodes(&found.source_id, &found.show_url, dubbed)
            .map_err(|error| reason(&error))?;
        let mut state = self.state();
        let saved = &mut state.episodes;
        saved.retain(|_, (at, _)| at.elapsed() < REMEMBER_EPISODES);
        if !episodes.is_empty() {
            saved.insert(key, (Instant::now(), episodes.clone()));
        }
        Ok(episodes)
    }

    /// The title on a source, and the address of the episode there.
    fn episode(
        &self,
        want: &Want,
        known: &Known,
        source: &str,
        stop: &AtomicBool,
    ) -> std::result::Result<(Match, String), Reason> {
        let found = self.match_on(&want.show, known, source, stop)?;
        let episodes = self.episodes(&found, want.dubbed)?;
        let place = place::find(&episodes, &known.seasons, want.number);
        let place = place.ok_or(Reason::NoEpisode)?;
        Ok((found, episodes[place].url.clone()))
    }

    /// TMDB's numbers for an episode, which plugins understand.
    fn plugin_number(&self, want: &Want, known: &Known) -> Option<nuvio::Wanted> {
        let show = &want.show;
        let (tmdb_id, episode) = match show.kind {
            Kind::Movie => (show.number("tmdb")?, None),
            Kind::Tv => {
                let mut left = want.number;
                let season = known.seasons.iter().find(|(_, count)| {
                    let is_it = left <= *count;
                    left -= if is_it { 0 } else { *count };
                    is_it
                });
                (show.number("tmdb")?, Some((season?.0, left)))
            }
            Kind::Anime => {
                let anime = self.catalogues.anime(show).ok()?;
                let episode = if anime.is_film {
                    None
                } else {
                    let about = anime.episodes.get(&want.number)?;
                    let season = about.season.filter(|season| *season > 0)?;
                    Some((season, about.number?))
                };
                (anime.tmdb?, episode)
            }
            _ => return None,
        };
        Some(nuvio::Wanted { tmdb_id, episode })
    }

    fn links(
        &self,
        want: &Want,
        known: &Known,
        source: &str,
        stop: &AtomicBool,
        found: &mut dyn FnMut(Link) -> bool,
    ) -> std::result::Result<(), Reason> {
        if source.starts_with("nuvio:") {
            let wanted = self.plugin_number(want, known).ok_or(Reason::NoEpisode)?;
            let links = self.ask.plugin_videos(source, &wanted, stop);
            let links = links.map_err(|error| reason(&error))?;
            if links.is_empty() {
                return Err(Reason::NoLinks);
            }
            let here = Match {
                source_id: source.into(),
                show_url: want.show.url(),
                show_id: want.show.id.clone(),
                show_title: known.title.clone(),
                pinned: false,
                title: None,
            };
            for video in links {
                let link = Link {
                    found: here.clone(),
                    episode: want.show.episode_url(want.number),
                    video,
                };
                if !found(link) {
                    break;
                }
            }
            return Ok(());
        }
        let (here, episode) = self.episode(want, known, source, stop)?;
        let mut count = 0;
        let end = self.ask.videos(source, &episode, &mut |video| {
            count += 1;
            found(Link {
                found: here.clone(),
                episode: episode.clone(),
                video,
            })
        });
        // Whoever stopped it also made it fail, perhaps.
        if !stop.load(Relaxed) {
            let health = Health::new(&self.store);
            let _ = health.note_links(source, &want.show.key(), count > 0);
        }
        match end {
            _ if count > 0 => Ok(()),
            Ok(()) => Err(Reason::NoLinks),
            Err(error) => Err(reason(&error)),
        }
    }
}

impl Finder {
    pub fn new(store: Arc<Store>, catalogues: Arc<Catalogues>, ask: Arc<dyn Ask>) -> Self {
        Self {
            inner: Arc::new(Inner {
                store,
                catalogues,
                ask,
                state: Mutex::default(),
                answered: Condvar::new(),
            }),
        }
    }

    pub fn matches(&self) -> Matches<'_> {
        self.inner.matches()
    }

    pub fn order(&self) -> Order<'_> {
        Order::new(&self.inner.store)
    }

    /// Every source for a title's own type, as the picker shows them: those
    /// that Auto Resolve asks come first.
    pub fn sources(&self, show: &Show) -> Result<Vec<Entry>> {
        let mut all = self.inner.ask.list()?;
        all.retain(|entry| entry.is_for(show.kind.media()));
        let order = self.order().of(show, &all);
        all.sort_by_key(|entry| {
            let place = order.iter().position(|one| one.key == entry.key);
            place.unwrap_or(usize::MAX)
        });
        Ok(all)
    }

    /// The source that the person chose, for this title or for all of a kind.
    /// Nothing else is asked then.
    pub fn chosen(&self, show: &Show, all: &[Entry]) -> Option<Entry> {
        let installed = |key: &str| all.iter().find(|entry| entry.key == key).cloned();
        let pinned = self.matches().pinned(show);
        if let Some(entry) = pinned.and_then(|found| installed(&found.source_id)) {
            return Some(entry);
        }
        installed(&self.order().preferred(show.kind)?)
    }

    /// Who may be asked now. The others get their reason.
    fn runners(
        &self,
        order: &[Entry],
        dead: &HashSet<String>,
        limit: Duration,
    ) -> (Vec<Runner>, Vec<(String, Reason)>) {
        let health = Health::new(&self.inner.store);
        let mut state = self.inner.state();
        state.resting.retain(|_, since| since.elapsed() < REST);
        let (mut runners, mut reasons) = (Vec::new(), Vec::new());
        for entry in order {
            let record = health.of(&entry.key);
            let reason = if dead.contains(&entry.key) {
                Some(Reason::DeadLinks)
            } else if record.is_some_and(|it| it.state == State::Check && it.is_recent()) {
                Some(Reason::Check(None))
            } else if health.is_skipped(&entry.key) {
                Some(Reason::Broken)
            } else if state.resting.contains_key(&entry.key) {
                Some(Reason::Resting)
            } else {
                None
            };
            match reason {
                Some(reason) => reasons.push((entry.name.clone(), reason)),
                None => runners.push(Runner {
                    source: entry.key.clone(),
                    limit,
                }),
            }
        }
        (runners, reasons)
    }

    /// The reasons with names, and who needs a rest.
    fn note(&self, order: &[Entry], ended: Vec<(String, Reason)>) -> Vec<(String, Reason)> {
        // When nobody at all answered, the connection is the problem.
        let no_answer = |reason: &Reason| matches!(reason, Reason::Slow | Reason::Failed(_));
        let offline = ended.len() > 1
            && ended.len() == order.len()
            && ended.iter().all(|(_, reason)| no_answer(reason));
        let health = Health::new(&self.inner.store);
        let mut state = self.inner.state();
        let mut reasons = Vec::new();
        for (key, reason) in ended {
            if offline {
                let _ = health.forget(&key);
            } else if reason == Reason::Slow {
                state.resting.insert(key.clone(), Instant::now());
            }
            let name = order.iter().find(|entry| entry.key == key);
            reasons.push((name.map_or(key, |entry| entry.name.clone()), reason));
        }
        reasons
    }

    /// Runs `work` on the chosen source, or on all until `tell` has enough.
    fn sweep<T: Send + 'static>(
        &self,
        show: &Show,
        dead: &HashSet<String>,
        work: &Arc<Work<T>>,
        stop: &AtomicBool,
        tell: &mut dyn FnMut(&str, T) -> bool,
    ) -> Result<Missing> {
        let all = self.sources(show)?;
        if let Some(chosen) = self.chosen(show, &all) {
            let runner = Runner {
                source: chosen.key.clone(),
                limit: LONG_LIMIT,
            };
            let ended = race(&[runner], false, work, stop, tell);
            let reasons = ended.into_iter();
            return Ok(Missing {
                reasons: reasons
                    .map(|(_, reason)| (chosen.name.clone(), reason))
                    .collect(),
                chosen: Some(chosen.name),
                ..Missing::default()
            });
        }
        let order = self.order().of(show, &all);
        let (runners, mut reasons) = self.runners(&order, dead, LIMIT);
        let last = self.matches().last(show);
        let alone = runners
            .first()
            .is_some_and(|first| Some(&first.source) == last.as_ref());
        let ended = race(&runners, alone, work, stop, tell);
        let asked: Vec<Entry> = order
            .iter()
            .filter(|entry| runners.iter().any(|one| one.source == entry.key))
            .cloned()
            .collect();
        reasons.extend(self.note(&asked, ended));
        Ok(Missing {
            no_sources: order.is_empty(),
            reasons,
            ..Missing::default()
        })
    }

    /// The links of an episode, as they come. `tell` returns `false` when it
    /// has enough; without that, every source is asked. `Err` inside means
    /// that nobody had any.
    pub fn links(
        &self,
        want: &Want,
        stop: &AtomicBool,
        tell: &mut dyn FnMut(Link) -> bool,
    ) -> Result<std::result::Result<(), Missing>> {
        let key = want.key();
        let inner = &self.inner;
        {
            let mut state = inner.state();
            state
                .nothing
                .retain(|_, (at, _)| at.elapsed() < REMEMBER_NOTHING);
            if let Some((_, missing)) = state.nothing.get(&key) {
                return Ok(Err(missing.clone()));
            }
        }
        let known = inner.catalogues.about(&want.show)?;
        let (mut first, mut wants_more) = (None, true);
        let mut told = HashSet::new();
        let mut tell = |source: &str, link: Link| {
            if first.is_none() {
                first = Some(source.to_owned());
                self.played(&want.show, &link.found);
            }
            // Those with subtitles come again.
            let is_new = told.insert((link.video.url.clone(), link.video.subtitles.len()));
            wants_more = !is_new || tell(link);
            wants_more
        };
        // The one that had it before is quick, and is asked alone.
        let winner = inner.state().winners.get(&key).cloned();
        if let Some(winner) = winner {
            let end = inner.links(want, &known, &winner, stop, &mut |link| tell(&winner, link));
            if end.is_ok() || stop.load(Relaxed) {
                return Ok(Ok(()));
            }
            inner.state().winners.remove(&key);
        }
        let work: Arc<Work<Link>> = {
            let (inner, want) = (inner.clone(), want.clone());
            Arc::new(move |source, stop, found| inner.links(&want, &known, source, stop, found))
        };
        let dead = inner.state().dead.get(&key).cloned().unwrap_or_default();
        let missing = self.sweep(&want.show, &dead, &work, stop, &mut tell)?;
        if let Some(first) = first {
            inner.state().winners.insert(key, first);
            return Ok(Ok(()));
        }
        let missing = Missing {
            had_title: missing.reasons.iter().any(|(_, reason)| {
                matches!(
                    reason,
                    Reason::NoEpisode | Reason::NoLinks | Reason::DeadLinks
                )
            }),
            ..missing
        };
        // A check or a broken connection can end at any moment.
        let is_sure = missing
            .reasons
            .iter()
            .all(|(_, reason)| matches!(reason, Reason::NoTitle | Reason::NoEpisode));
        if is_sure && !missing.no_sources && !stop.load(Relaxed) {
            let nothing = (Instant::now(), missing.clone());
            inner.state().nothing.insert(key, nothing);
        }
        Ok(Err(missing))
    }

    /// The links of one source, which the person picked for now.
    pub fn links_from(
        &self,
        want: &Want,
        source: &str,
        stop: &AtomicBool,
        tell: &mut dyn FnMut(Link) -> bool,
    ) -> Result<std::result::Result<(), Reason>> {
        let known = self.inner.catalogues.about(&want.show)?;
        Ok(self.inner.links(want, &known, source, stop, tell))
    }

    /// Which sources have an episode, for the picker. `tell` gets each with its
    /// match, or why not.
    pub fn who_has(
        &self,
        want: &Want,
        stop: &AtomicBool,
        tell: &(dyn Fn(&Entry, std::result::Result<Match, Reason>) + Sync),
    ) -> Result<()> {
        let all = self.sources(&want.show)?;
        let known = Arc::new(self.inner.catalogues.about(&want.show)?);
        let (plugins, sources): (Vec<Entry>, Vec<Entry>) = all
            .into_iter()
            .partition(|entry| entry.family == Family::Nuvio);
        let (runners, _) = self.runners(&sources, &HashSet::new(), SHORT_LIMIT);
        let work: Arc<Work<Match>> = {
            let (inner, want) = (self.inner.clone(), want.clone());
            Arc::new(move |source, stop, found| {
                found(inner.episode(&want, &known, source, stop)?.0);
                Ok(())
            })
        };
        let entry = |key: &str| sources.iter().find(|entry| entry.key == key);
        let ended = race(&runners, false, &work, stop, &mut |source, found| {
            if let Some(entry) = entry(source) {
                tell(entry, Ok(found));
            }
            true
        });
        for (source, reason) in ended {
            if let Some(entry) = entry(&source) {
                tell(entry, Err(reason));
            }
        }
        // Plugins don't say what they have. Only their links do.
        for plugin in &plugins {
            let found = Match {
                source_id: plugin.key.clone(),
                show_url: want.show.url(),
                show_id: want.show.id.clone(),
                show_title: String::new(),
                pinned: false,
                title: None,
            };
            tell(plugin, Ok(found));
        }
        Ok(())
    }

    /// Puts the episodes or chapters of the best source into a page from
    /// [`Catalogues::detail`].
    pub fn fill(
        &self,
        show: &Show,
        detail: &mut MediaDetail,
        dubbed: bool,
        stop: &AtomicBool,
    ) -> Result<std::result::Result<Match, Missing>> {
        let known = Arc::new(self.inner.catalogues.about(show)?);
        let work: Arc<Work<(Match, Vec<Episode>)>> = {
            let (inner, show, known) = (self.inner.clone(), show.clone(), known.clone());
            Arc::new(move |source, stop, found| {
                if source.starts_with("nuvio:") {
                    return Err(Reason::NoEpisode);
                }
                let here = inner.match_on(&show, &known, source, stop)?;
                let episodes = inner.episodes(&here, dubbed)?;
                if episodes.is_empty() {
                    return Err(Reason::NoEpisode);
                }
                found((here, episodes));
                Ok(())
            })
        };
        let mut best = None;
        let missing = self.sweep(show, &HashSet::new(), &work, stop, &mut |_, found| {
            best = Some(found);
            false
        })?;
        let Some((found, episodes)) = best else {
            if show.kind.is_reading() {
                // A number of chapters alone can't be opened.
                detail.episodes.clear();
            }
            return Ok(Err(missing));
        };
        if show.kind.is_reading() {
            detail.id.clone_from(&found.show_id);
            detail.source_id.clone_from(&found.source_id);
            detail.episodes = episodes;
            self.order().set_last_good(show.kind, &found.source_id)?;
        } else {
            let all = self.inner.ask.list()?;
            let name = all.iter().find(|entry| entry.key == found.source_id);
            let name = name.map_or(&found.source_id, |entry| &entry.name);
            place::merge(detail, show, episodes, &known.seasons, name);
        }
        Ok(Ok(found))
    }

    fn played(&self, show: &Show, found: &Match) {
        if !found.pinned {
            let _ = self.matches().set_last(show, &found.source_id);
            let _ = self.order().note_play(&found.source_id);
        }
    }

    /// Its links didn't play, so the others come first for this episode.
    pub fn is_dead(&self, want: &Want, source: &str) {
        let key = want.key();
        let mut state = self.inner.state();
        state.winners.remove(&key);
        state.nothing.remove(&key);
        state.dead.entry(key).or_default().insert(source.into());
    }

    /// Before asking again: nothing that was found out before counts any more.
    pub fn forget(&self, show: &Show) {
        let start = show.url();
        let is_it = |key: &String| {
            let rest = key.strip_prefix(&start);
            rest.is_some_and(|rest| rest.starts_with("/ep/"))
        };
        let mut state = self.inner.state();
        state.winners.retain(|key, _| !is_it(key));
        state.nothing.retain(|key, _| !is_it(key));
        state.dead.retain(|key, _| !is_it(key));
        state.resting.clear();
        state.episodes.clear();
    }

    /// "Wrong title?": the person picked the right one in the search of a
    /// source. `title` is the catalogue's name.
    pub fn pin(&self, show: &Show, picked: &MediaItem, title: &str) -> Result<()> {
        let found = Match {
            title: Some(title.into()),
            ..Match::of(picked)
        };
        self.matches().pin(show, found)?;
        self.forget(show);
        Ok(())
    }

    /// This title only from that source from now on, whether it has it or not.
    pub fn pin_source(&self, show: &Show, source: &str, stop: &AtomicBool) -> Result<Match> {
        let known = self.inner.catalogues.about(show)?;
        let found = self.inner.match_on(show, &known, source, stop);
        let found = Match {
            title: Some(known.title.clone()),
            ..found.unwrap_or_else(|_| Match {
                source_id: source.into(),
                show_url: if source.starts_with("nuvio:") {
                    show.url()
                } else {
                    String::new()
                },
                show_id: String::new(),
                show_title: String::new(),
                pinned: true,
                title: None,
            })
        };
        self.matches().pin(show, found.clone())?;
        self.forget(show);
        Ok(found)
    }

    /// Back to Auto Resolve for one title.
    pub fn unpin(&self, show: &Show) -> Result<()> {
        self.matches().unpin(show)?;
        self.matches().forget_last(show)?;
        self.forget(show);
        Ok(())
    }
}

#[cfg(test)]
mod tests;
