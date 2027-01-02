//! Asks any source in the same way, by its key. The keys are those of the
//! phones, so My List and history fit together.

use std::{collections::BTreeSet, sync::atomic::AtomicBool, time::Instant};

use base::{
    http,
    models::{Episode, MediaDetail, MediaItem, MediaType, VideoSource},
    settings::Settings,
};
use serde_json::Value;

use crate::{
    Error, Page, Result, Row,
    all::{All, FLAVORS},
    extensions,
    health::{Health, State, state_of},
    languages,
    nuvio::{self, Wanted},
    shelf::Kind,
    zangetsu::Audio,
};

/// A source that is switched on.
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub key: String,
    pub name: String,
    pub family: Kind,
    /// What it mostly has. Video sources often have both anime and films.
    pub kind: MediaType,
    pub lang: String,
    pub is_adult: bool,
    /// The repo's link, when it is known.
    pub repo: String,
}

impl Entry {
    /// Manga sources have no episodes, and the other way round.
    pub fn is_for(&self, kind: MediaType) -> bool {
        self.kind.is_reading() == kind.is_reading()
            && (self.kind == kind || !kind.is_reading())
            // Plugins only know films and series by their numbers.
            && (self.family != Kind::Nuvio || kind == MediaType::Movie)
    }
}

fn family(key: &str) -> Kind {
    match key.split(':').next().unwrap_or_default() {
        _ if !key.contains(':') => Kind::Zangetsu,
        "ani" => Kind::Aniyomi,
        "mihon" => Kind::Mihon,
        "cs" => Kind::CloudStream,
        "mg" => Kind::Mangayomi,
        "nuvio" => Kind::Nuvio,
        _ => Kind::Zangetsu,
    }
}

fn audio(dubbed: bool) -> Audio {
    if dubbed { Audio::Dub } else { Audio::Sub }
}

/// What the person reads, by the phones' name of the setting.
fn chosen(settings: Settings<'_>, family: &str) -> BTreeSet<String> {
    let chosen: Option<Vec<String>> = settings.get(&format!("{family}_lang_prefs.enabledLangs"));
    let chosen = chosen.unwrap_or_default();
    languages::offered(chosen.iter().map(String::as_str))
}

impl All {
    /// Every source that is on, in the person's languages, sorted by name.
    pub fn list(&self, profile: &str) -> Result<Vec<Entry>> {
        let settings = Settings::new(self.shelf.store());
        let mut entries = Vec::new();
        for source in self.zangetsu.installed(profile)? {
            let kind = serde_json::from_value(source.data.kind.clone().into());
            entries.extend(source.on.then(|| Entry {
                key: source.id,
                name: source.data.name,
                family: Kind::Zangetsu,
                kind: kind.unwrap_or(MediaType::Anime),
                lang: source.data.lang,
                is_adult: source.data.nsfw,
                repo: source.repo,
            }));
        }
        let languages = chosen(settings, "mangayomi");
        for source in self.mangayomi.installed(profile)? {
            let shown = languages::is_shown(&source.data.lang, &languages);
            entries.extend((source.on && shown).then(|| Entry {
                key: source.id,
                family: Kind::Mangayomi,
                kind: source.data.kind(),
                is_adult: source.data.is_nsfw,
                name: source.data.name,
                lang: source.data.lang,
                repo: source.repo,
            }));
        }
        let languages = chosen(settings, "cloudstream");
        let on: Vec<(String, String)> = self
            .cloudstream
            .installed(profile)?
            .into_iter()
            .filter(|package| package.on)
            .map(|package| (package.repo, package.id))
            .collect();
        for source in self.cloudstream.sources()? {
            let shown = languages::is_shown(&source.provider.lang, &languages)
                && on
                    .iter()
                    .any(|(repo, id)| *repo == source.repo && *id == source.package);
            entries.extend(shown.then(|| Entry {
                family: Kind::CloudStream,
                kind: source.mostly(),
                is_adult: source.is_adult,
                name: source.provider.name,
                lang: source.provider.lang,
                key: source.key,
                repo: source.repo,
            }));
        }
        for flavor in FLAVORS {
            let (setting, family, kind) = match flavor {
                extensions::Flavor::Aniyomi => ("aniyomi", Kind::Aniyomi, MediaType::Anime),
                extensions::Flavor::Mihon => ("manga", Kind::Mihon, MediaType::Manga),
            };
            let languages = chosen(settings, setting);
            for package in self.extensions.installed(profile, flavor)? {
                if !package.on {
                    continue;
                }
                let loaded = &package.data.loaded;
                let shown = languages::of_extension(loaded, |source| &source.lang, &languages);
                entries.extend(shown.into_iter().map(|source| Entry {
                    key: extensions::key(flavor, source.id),
                    name: source.name.clone(),
                    family,
                    kind,
                    lang: source.lang.clone(),
                    is_adult: package.data.about.is_adult,
                    repo: package.data.repo.clone(),
                }));
            }
        }
        for plugin in self.nuvio.plugins(profile)? {
            entries.extend((plugin.on && plugin.data.enabled).then(|| Entry {
                key: nuvio::source_id(&plugin.repo, &plugin.id),
                name: plugin.data.name,
                family: Kind::Nuvio,
                kind: MediaType::Movie,
                lang: plugin.data.content_language.join(", "),
                is_adult: false,
                repo: plugin.repo,
            }));
        }
        entries.sort_by_cached_key(|entry| entry.name.to_lowercase());
        // The same source can be in two repos.
        let mut seen = BTreeSet::new();
        entries.retain(|entry| seen.insert(entry.key.clone()));
        Ok(entries)
    }

    fn with_zangetsu<T>(
        &self,
        key: &str,
        ask: impl FnOnce(&crate::zangetsu::Source) -> Result<T>,
    ) -> Result<T> {
        let all = self.shelf.all_sources::<Value>(Kind::Zangetsu)?;
        let repo = all.into_iter().find(|source| source.id == key);
        let repo = repo.ok_or(Error::NotInstalled)?.repo;
        ask(&self.zangetsu.open(&repo, key)?)
    }

    fn with_mangayomi<T>(
        &self,
        key: &str,
        ask: impl FnOnce(&crate::mangayomi::Source) -> Result<T>,
    ) -> Result<T> {
        let all = self.shelf.all_sources::<Value>(Kind::Mangayomi)?;
        let repo = all.into_iter().find(|source| source.id == key);
        let repo = repo.ok_or(Error::NotInstalled)?.repo;
        ask(&self.mangayomi.open(&repo, key)?)
    }

    fn with_extension<T>(
        &self,
        key: &str,
        ask: impl FnOnce(&extensions::Source<'_>) -> Result<T>,
    ) -> Result<T> {
        let (flavor, id) = extensions::from_key(key).ok_or(Error::NotInstalled)?;
        ask(&self.extensions.open(flavor, id)?)
    }

    /// Titles for a word. Notes whether the source works.
    pub fn find(&self, key: &str, text: &str, page: u32) -> Result<Vec<MediaItem>> {
        let began = Instant::now();
        let found = match family(key) {
            Kind::Zangetsu => self.with_zangetsu(key, |source| source.search(text, page)),
            Kind::Mangayomi => {
                self.with_mangayomi(key, |source| Ok(source.search(text, page, &Value::Null)?.0))
            }
            Kind::CloudStream => self
                .cloudstream
                .open(key)
                .and_then(|source| Ok(source.search(text, page)?.0)),
            Kind::Aniyomi | Kind::Mihon => {
                self.with_extension(key, |source| source.search(text, page, None))
            }
            Kind::Nuvio | Kind::Stremio | Kind::LnReader => return Err(Error::NotInstalled),
        };
        let health = Health::new(self.shelf.store());
        match &found {
            // That says more about this PC than about the source.
            Err(Error::NotInstalled | Error::Web(http::Error::Offline(_))) => {}
            Ok(items) => drop(health.note(key, &Ok(items.len()), began.elapsed())?),
            Err(error) => health.save(key, state_of(error), began.elapsed())?,
        }
        found
    }

    /// The source's own page.
    pub fn home(&self, key: &str, dubbed: bool) -> Result<Vec<Row>> {
        match family(key) {
            Kind::Zangetsu => self.with_zangetsu(key, |source| {
                if let Some(rows) = source.home(audio(dubbed))? {
                    return Ok(rows);
                }
                let items = source.popular(1, audio(dubbed))?;
                Ok(vec![Row {
                    title: "Popular".into(),
                    items,
                    more: Some("popular".into()),
                }])
            }),
            Kind::Mangayomi => self.with_mangayomi(key, crate::mangayomi::Source::home),
            Kind::CloudStream => self.cloudstream.open(key)?.home(),
            Kind::Aniyomi | Kind::Mihon => self.with_extension(key, |source| source.home()),
            Kind::Nuvio | Kind::Stremio | Kind::LnReader => Err(Error::NotInstalled),
        }
    }

    /// More of a row that gave its `more`. Pages start at 1.
    pub fn more(&self, key: &str, row: &str, page: u32, dubbed: bool) -> Result<Vec<MediaItem>> {
        match family(key) {
            Kind::Zangetsu => self.with_zangetsu(key, |source| match row {
                "popular" => source.popular(page, audio(dubbed)),
                row => source.home_page(row, page, audio(dubbed)),
            }),
            Kind::Mangayomi => self.with_mangayomi(key, |source| {
                let found = match row {
                    "latest" => source.latest(page),
                    _ => source.popular(page),
                };
                Ok(found?.0)
            }),
            Kind::CloudStream => self.cloudstream.open(key)?.more(row, page),
            Kind::Aniyomi | Kind::Mihon => self.with_extension(key, |source| match row {
                "latest" => source.latest(page),
                _ => source.popular(page),
            }),
            Kind::Nuvio | Kind::Stremio | Kind::LnReader => Err(Error::NotInstalled),
        }
    }

    pub fn detail(&self, key: &str, url: &str, dubbed: bool) -> Result<MediaDetail> {
        match family(key) {
            Kind::Zangetsu => self.with_zangetsu(key, |source| {
                let mut detail = source.detail(url, audio(dubbed))?;
                if detail.episodes.is_empty() {
                    detail.episodes = source.episodes(url, audio(dubbed)).unwrap_or_default();
                }
                Ok(detail)
            }),
            Kind::Mangayomi => self.with_mangayomi(key, |source| source.detail(url)),
            Kind::CloudStream => Ok(self.cloudstream.open(key)?.detail(url, dubbed)?.0),
            Kind::Aniyomi | Kind::Mihon => self.with_extension(key, |source| source.detail(url)),
            Kind::Nuvio | Kind::Stremio | Kind::LnReader => Err(Error::NotInstalled),
        }
    }

    /// Episodes or chapters, from the first to the last.
    pub fn episodes(&self, key: &str, url: &str, dubbed: bool) -> Result<Vec<Episode>> {
        match family(key) {
            Kind::Zangetsu => {
                self.with_zangetsu(key, |source| match source.episodes(url, audio(dubbed)) {
                    Err(Error::Script(scripts::Error::Missing)) => {
                        Ok(source.detail(url, audio(dubbed))?.episodes)
                    }
                    episodes => episodes,
                })
            }
            Kind::Aniyomi | Kind::Mihon => self.with_extension(key, |source| source.episodes(url)),
            _ => Ok(self.detail(key, url, dubbed)?.episodes),
        }
    }

    /// Gives every link as soon as it is there. `found` returns `false` to stop.
    pub fn videos(
        &self,
        key: &str,
        episode: &str,
        found: &mut dyn FnMut(VideoSource) -> bool,
    ) -> Result<()> {
        let links = match family(key) {
            Kind::CloudStream => {
                let source = self.cloudstream.open(key)?;
                let mut told = Vec::new();
                let links = source.videos(episode, |link| {
                    told.push(link.url.clone());
                    found(link.clone())
                })?;
                // Those at the end also have the subtitles.
                let is_new =
                    |link: &VideoSource| !link.subtitles.is_empty() || !told.contains(&link.url);
                links.into_iter().filter(is_new).collect()
            }
            Kind::Zangetsu => self.with_zangetsu(key, |source| source.videos(episode, false))?,
            Kind::Mangayomi => self.with_mangayomi(key, |source| source.videos(episode))?,
            Kind::Aniyomi => self.with_extension(key, |source| source.videos(episode))?,
            _ => return Err(Error::NotInstalled),
        };
        for link in links {
            if !found(link) {
                break;
            }
        }
        Ok(())
    }

    /// The links of one plugin, for a film or an episode by TMDB's numbers.
    pub fn plugin_videos(
        &self,
        profile: &str,
        key: &str,
        wanted: &Wanted,
        tmdb_key: Option<&str>,
        stop: &AtomicBool,
    ) -> Result<Vec<VideoSource>> {
        let plugins = self.nuvio.plugins(profile)?;
        let plugin = plugins
            .into_iter()
            .find(|plugin| nuvio::source_id(&plugin.repo, &plugin.id) == key)
            .ok_or(Error::NotInstalled)?;
        let links = std::sync::Mutex::new(Ok(Vec::new()));
        let only = Some((plugin.repo.as_str(), plugin.id.as_str()));
        self.nuvio
            .links(profile, wanted, only, tmdb_key, 1, stop, |found| {
                *crate::slot::lock(&links) = found.links;
            })?;
        links
            .into_inner()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    pub fn pages(&self, key: &str, chapter: &str) -> Result<Vec<Page>> {
        match family(key) {
            Kind::Zangetsu => self.with_zangetsu(key, |source| source.pages(chapter)),
            Kind::Mangayomi => self.with_mangayomi(key, |source| source.pages(chapter)),
            Kind::Mihon => self.with_extension(key, |source| source.pages(chapter)),
            _ => Err(Error::NotInstalled),
        }
    }

    /// After a check was passed: those that waited for it may be asked again.
    pub(crate) fn forget_checks(&self) -> Result<()> {
        let store = self.shelf.store();
        let health = Health::new(store);
        for (key, _) in Settings::new(store).all("source.health.")? {
            let source = key.trim_start_matches("source.health.");
            if health.of(source).is_some_and(|it| it.state == State::Check) {
                health.forget(source)?;
            }
        }
        Ok(())
    }
}
