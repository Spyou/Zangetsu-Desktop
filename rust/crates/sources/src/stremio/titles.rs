//! Titles, episodes, links and subtitles of the addons.

use std::{
    collections::HashSet,
    sync::{
        Mutex, PoisonError,
        atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed},
    },
};

use base::models::{
    AudioKind, Container, Episode, MediaDetail, MediaItem, MediaType, Shown as Look, Subtitle,
    VideoSource,
};
use serde_json::Value;
use url::Url;

use super::{
    LINKS_LAST, PAGE_LASTS, Stremio,
    addon::{
        Addon, Catalog, Meta, Stream, Target, Track, id_of, is_imdb, read_streams, read_tracks,
        text,
    },
    encode,
};
use crate::{Error, Result, Row};

/// The source id of everything from addons, as on the phones.
pub const SOURCE: &str = "stremio";
const AT_ONCE: usize = 4;
/// Most addons give their rows in steps of this many.
const PAGE: u32 = 100;

/// Names a title or an episode of an addon. Saved in My List and history.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ref {
    pub addon: String,
    pub kind: String,
    pub item: String,
    pub video: Option<String>,
}

fn query_part(text: &str) -> String {
    text.bytes()
        .map(|byte| match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                char::from(byte).to_string()
            }
            b' ' => "+".into(),
            byte => format!("%{byte:02X}"),
        })
        .collect()
}

impl Ref {
    pub fn encode(&self) -> String {
        let mut link = format!(
            "stremio://ref?v=1&i={}&t={}&m={}",
            query_part(&self.addon),
            query_part(&self.kind),
            query_part(&self.item)
        );
        if let Some(video) = &self.video {
            link += &format!("&e={}", query_part(video));
        }
        link
    }

    pub fn read(link: &str) -> Option<Self> {
        let link = Url::parse(link).ok()?;
        if link.scheme() != "stremio" || link.host_str() != Some("ref") {
            return None;
        }
        let part = |name: &str| {
            link.query_pairs()
                .find(|(key, value)| key == name && !value.is_empty())
                .map(|(_, value)| value.into_owned())
        };
        (part("v")? == "1").then_some(())?;
        Some(Self {
            addon: part("i")?,
            kind: part("t")?,
            item: part("m")?,
            video: part("e"),
        })
    }

    fn with(&self, video: Option<&str>) -> Self {
        Self {
            video: video.map(str::to_owned),
            ..self.clone()
        }
    }

    /// What addons are asked with.
    fn asked(&self) -> &str {
        self.video.as_deref().unwrap_or(&self.item)
    }
}

/// An id that means the same for every addon.
fn is_shared(id: &str) -> bool {
    is_imdb(id)
        || ["tmdb", "kitsu", "mal"]
            .iter()
            .any(|site| id_of(id, site).is_some())
}

fn media_id(link: &Ref) -> String {
    if is_shared(&link.item) {
        format!("{}:{}", link.kind, link.item)
    } else {
        format!("{}:{}:{}", link.kind, link.addon, link.item)
    }
}

fn episode_id(link: &Ref, video: &str) -> String {
    if is_shared(&link.item) {
        video.into()
    } else {
        format!("{}:{video}", link.addon)
    }
}

fn is_movie(kind: &str) -> bool {
    let kind = kind.to_lowercase();
    kind.starts_with("movie") || kind.starts_with("film")
}

fn is_channel(kind: &str) -> bool {
    let kind = kind.to_lowercase();
    kind == "tv" || kind == "live" || kind.starts_with("tv:") || kind.starts_with("channel")
}

/// Runs jobs, a few at a time, and keeps their order.
fn at_once<J: Sync, A: Send>(jobs: &[J], run: impl Fn(&J) -> A + Sync) -> Vec<A> {
    let next = AtomicUsize::new(0);
    let answers: Mutex<Vec<(usize, A)>> = Mutex::default();
    std::thread::scope(|scope| {
        for _ in 0..AT_ONCE.min(jobs.len()) {
            scope.spawn(|| {
                while let Some((index, job)) = Some(next.fetch_add(1, Relaxed))
                    .and_then(|index| Some((index, jobs.get(index)?)))
                {
                    let answer = run(job);
                    let mut answers = answers.lock().unwrap_or_else(PoisonError::into_inner);
                    answers.push((index, answer));
                }
            });
        }
    });
    let mut answers = answers.into_inner().unwrap_or_else(PoisonError::into_inner);
    answers.sort_by_key(|(index, _)| *index);
    answers.into_iter().map(|(_, answer)| answer).collect()
}

/// A row of an addon, with what it takes to read on.
#[derive(Clone, Debug, PartialEq)]
pub struct Shown {
    pub addon: String,
    pub addon_name: String,
    pub catalog: Catalog,
    pub row: Row,
}

/// The links of one addon.
pub struct Links {
    pub addon: String,
    pub name: String,
    pub links: Result<Vec<Stream>>,
}

fn distinct(mut items: Vec<MediaItem>) -> Vec<MediaItem> {
    let mut seen = HashSet::new();
    items.retain(|item| seen.insert(item.id.clone()));
    items
}

fn item(addon: &Addon, catalog: &Catalog, meta: &Value) -> Option<MediaItem> {
    let id = text(&meta["id"])?;
    let filled = |name: &str| text(&meta[name]).filter(|text| !text.is_empty());
    let link = Ref {
        addon: addon.id.clone(),
        kind: filled("type").unwrap_or_else(|| catalog.kind.clone()),
        item: id,
        video: None,
    };
    Some(MediaItem {
        id: media_id(&link),
        cover: filled("poster"),
        banner: filled("background"),
        imdb_id: is_imdb(&link.item).then(|| link.item.clone()),
        tmdb_id: id_of(&link.item, "tmdb").and_then(|id| id.parse().ok()),
        shown: Look {
            title_logo: filled("logo"),
            poster_shape: filled("posterShape"),
            landscape_poster: filled("landscapePoster"),
            description: filled("description"),
            ..Default::default()
        },
        ..MediaItem::new(
            SOURCE,
            MediaType::Movie,
            link.encode(),
            text(&meta["name"])?,
        )
    })
}

impl Stremio {
    fn enabled(&self, profile: &str) -> Result<Vec<Addon>> {
        let mut addons = self.addons(profile)?;
        addons.retain(|addon| addon.enabled);
        Ok(addons)
    }

    fn page(
        &self,
        addon: &Addon,
        catalog: &Catalog,
        search: Option<&str>,
        genre: Option<&str>,
        page: u32,
    ) -> Result<Vec<MediaItem>> {
        if page > 1 && catalog.extra("skip").is_none() {
            return Ok(Vec::new());
        }
        let mut extras = Vec::new();
        if let Some(search) = search {
            extras.push(format!("search={}", encode(search)));
        }
        if page > 1 {
            extras.push(format!("skip={}", (page - 1) * PAGE));
        }
        if let Some(genre) = genre.or(catalog.needed_genre()) {
            extras.push(format!("genre={}", encode(genre)));
        }
        let mut parts = vec!["catalog".into(), encode(&catalog.kind)];
        if extras.is_empty() {
            parts.push(format!("{}.json", encode(&catalog.id)));
        } else {
            parts.push(encode(&catalog.id));
            parts.push(format!("{}.json", extras.join("&")));
        }
        let answer = self.ask(&self.link(&addon.id)?, &parts, PAGE_LASTS)?;
        let metas = answer["metas"]
            .as_array()
            .ok_or_else(|| Error::Wrong("The addon gave no titles".into()))?;
        let items = metas.iter().filter_map(|meta| item(addon, catalog, meta));
        Ok(distinct(items.collect()))
    }

    fn rows(&self, jobs: &[(Addon, Catalog)], search: Option<&str>) -> Vec<(Shown, Option<Error>)> {
        let twins = |addon: &Addon, catalog: &Catalog| {
            jobs.iter()
                .filter(|(other, twin)| {
                    other.id == addon.id
                        && twin.name.trim().eq_ignore_ascii_case(catalog.name.trim())
                })
                .count()
                > 1
        };
        at_once(jobs, |(addon, catalog)| {
            let (items, failed) = match self.page(addon, catalog, search, None, 1) {
                Ok(items) => (items, None),
                Err(error) => (Vec::new(), Some(error)),
            };
            let kind = match catalog.kind.as_str() {
                "movie" => "Movies",
                "series" => "Series",
                kind => kind,
            };
            let title = if twins(addon, catalog) {
                format!("{} · {kind}", catalog.name)
            } else {
                catalog.name.clone()
            };
            let more = catalog.extra("skip").map(|_| catalog.id.clone());
            let shown = Shown {
                addon: addon.id.clone(),
                addon_name: addon.name.clone(),
                catalog: catalog.clone(),
                row: Row { title, items, more },
            };
            (shown, failed)
        })
    }

    /// The rows for Home, and why some are missing. Keep the old ones of those.
    pub fn home(&self, profile: &str) -> Result<Vec<(Shown, Option<Error>)>> {
        let mut jobs = Vec::new();
        for addon in self.enabled(profile)? {
            if addon.resource("catalog").is_none() {
                continue;
            }
            for catalog in &addon.catalogs {
                // Rows that always need a choice are on the browse page only.
                let asks = catalog.extras.iter().any(|extra| extra.is_required);
                let own_info = addon.id == super::INFO && catalog.can_browse();
                if addon.shows(catalog) && (!asks || own_info) {
                    jobs.push((addon.clone(), catalog.clone()));
                }
            }
        }
        let mut rows = self.rows(&jobs, None);
        rows.retain(|(shown, failed)| failed.is_some() || !shown.row.items.is_empty());
        Ok(rows)
    }

    pub fn search(&self, profile: &str, search: &str) -> Result<Vec<(Shown, Option<Error>)>> {
        let mut jobs = Vec::new();
        for addon in self.enabled(profile)? {
            let catalogs = addon.catalogs.iter().filter(|catalog| catalog.can_search());
            jobs.extend(catalogs.map(|catalog| (addon.clone(), catalog.clone())));
        }
        let mut rows = self.rows(&jobs, Some(search));
        rows.retain(|(shown, failed)| failed.is_some() || !shown.row.items.is_empty());
        Ok(rows)
    }

    /// A page of one row, such as for "See all". Starts with page 1.
    pub fn browse(
        &self,
        addon: &str,
        catalog: &Catalog,
        genre: Option<&str>,
        page: u32,
    ) -> Result<Vec<MediaItem>> {
        self.page(&self.addon(addon)?, catalog, None, genre, page)
    }

    /// The first addon that knows the title. The one it came from is asked first.
    fn meta(&self, profile: &str, link: &Ref) -> Result<Meta> {
        let origin = self.addon(&link.addon).ok();
        let shared = is_shared(&link.item);
        if origin.is_none() && !shared {
            return Err(Error::NotInstalled);
        }
        let origin_id = origin.as_ref().map(|addon| addon.id.clone());
        let mut addons: Vec<Addon> = self.enabled(profile)?;
        addons.retain(|addon| {
            let asked = shared || Some(&addon.id) == origin_id.as_ref();
            asked && addon.accepts("meta", &link.kind, &link.item)
        });
        addons.sort_by_key(|addon| Some(&addon.id) != origin_id.as_ref());
        let parts = [
            "meta".into(),
            encode(&link.kind),
            format!("{}.json", encode(&link.item)),
        ];
        let mut failed = None;
        for some in addons.chunks(AT_ONCE) {
            let answers = at_once(some, |addon| {
                let answer = self.ask(&self.link(&addon.id)?, &parts, PAGE_LASTS)?;
                Ok(Meta::read(&answer["meta"], &link.kind))
            });
            for answer in answers {
                match answer {
                    Ok(Some(meta)) => return Ok(meta),
                    Ok(None) => {}
                    Err(error) => failed = Some(error),
                }
            }
        }
        Err(failed.unwrap_or_else(|| Error::Wrong("No addon knows this title".into())))
    }

    pub fn detail(&self, profile: &str, url: &str) -> Result<MediaDetail> {
        let wrong = || Error::Wrong("This isn't a title of an addon".into());
        let link = Ref::read(url).ok_or_else(wrong)?;
        let meta = self.meta(profile, &link)?;
        let number = |site: &str| meta.ids.get(site).and_then(|id| id.parse().ok());
        let year = meta.release_info.as_deref().and_then(|info| {
            let digits = |part: &str| part.len() == 4 && part.bytes().all(|b| b.is_ascii_digit());
            let mut parts = info.split(|letter: char| !letter.is_ascii_digit());
            parts.find(|part| digits(part)).map(str::to_owned)
        });
        let named = Ref {
            kind: meta.kind.clone(),
            ..link.clone()
        };
        let mut detail: MediaDetail = serde_json::from_value(serde_json::json!({
            "id": media_id(&named), "title": meta.name, "url": url,
            "sourceId": SOURCE, "type": MediaType::Movie,
        }))
        .map_err(|error| Error::Wrong(error.to_string()))?;
        detail.episodes = episodes(&link, &meta);
        detail.cover = meta.poster.clone();
        detail.banner = meta.background.clone();
        detail.description = meta.description.clone();
        detail.genres = meta.genres.clone();
        detail.year = year;
        detail.mal_id = number("mal");
        detail.tmdb_id = number("tmdb");
        detail.tmdb_is_tv = !is_movie(&meta.kind);
        detail.imdb_id = meta.ids.get("imdb").cloned();
        detail.has_scheduled_videos = meta.has_scheduled;
        detail.is_live = is_channel(&meta.kind) || is_channel(&link.kind);
        Ok(detail)
    }

    /// Asks every addon for links, and tells `found` about each as it answers.
    pub fn links(
        &self,
        profile: &str,
        url: &str,
        stop: &AtomicBool,
        found: impl Fn(Links) + Sync,
    ) -> Result<()> {
        let wrong = || Error::Wrong("This isn't an episode of an addon".into());
        let link = Ref::read(url).ok_or_else(wrong)?;
        let mut addons = self.enabled(profile)?;
        addons.retain(|addon| addon.accepts("stream", &link.kind, &link.item));
        // Some addons only give links together with the episode.
        let origin = self.real_id(&link.addon);
        if let Some(own) = link.video.as_deref().and_then(|video| {
            let addon = self.enabled(profile).ok()?;
            let addon = addon.into_iter().find(|addon| addon.id == origin)?;
            let meta = self.meta(profile, &link).ok()?;
            let video = meta.videos.into_iter().find(|other| other.id == video)?;
            (!video.streams.is_empty()).then(|| Links {
                addon: addon.id,
                name: addon.name,
                links: Ok(playable(video.streams)),
            })
        }) {
            found(own);
        }
        let parts = [
            "stream".into(),
            encode(&link.kind),
            format!("{}.json", encode(link.asked())),
        ];
        at_once(&addons, |addon| {
            if stop.load(Relaxed) {
                return;
            }
            let answer = self
                .link(&addon.id)
                .and_then(|base| self.ask(&base, &parts, LINKS_LAST));
            if !stop.load(Relaxed) {
                found(Links {
                    addon: addon.id.clone(),
                    name: addon.name.clone(),
                    links: answer.map(|answer| playable(read_streams(&answer["streams"]))),
                });
            }
        });
        Ok(())
    }

    /// Subtitles of the addons for a link that plays.
    pub fn subtitles(
        &self,
        profile: &str,
        url: &str,
        stream: Option<&Stream>,
    ) -> Result<Vec<Subtitle>> {
        let Some(link) = Ref::read(url) else {
            return Ok(Vec::new());
        };
        let mut addons = self.enabled(profile)?;
        addons.retain(|addon| addon.accepts("subtitles", &link.kind, &link.item));
        let mut extras = Vec::new();
        if let Some(stream) = stream {
            let filled = |text: &Option<String>| text.clone().filter(|text| !text.is_empty());
            if let Some(name) = filled(&stream.file_name) {
                extras.push(format!("filename={}", encode(&name)));
            }
            if let Some(hash) = filled(&stream.video_hash) {
                extras.push(format!("videoHash={}", encode(&hash)));
            }
            if let Some(size) = stream.video_size.filter(|size| *size > 0) {
                extras.push(format!("videoSize={size}"));
            }
        }
        let mut parts = vec!["subtitles".into(), encode(&link.kind)];
        if extras.is_empty() {
            parts.push(format!("{}.json", encode(link.asked())));
        } else {
            parts.push(encode(link.asked()));
            parts.push(format!("{}.json", extras.join("&")));
        }
        let answers = at_once(&addons, |addon| {
            let answer = self
                .ask(&self.link(&addon.id).ok()?, &parts, PAGE_LASTS)
                .ok()?;
            // This one doesn't say that it gives SRT.
            let srt = addon.manifest_id == "org.stremio.opensubtitlesv3";
            let tracks = read_tracks(&answer["subtitles"]).into_iter();
            Some(
                tracks
                    .map(|track| {
                        let mut subtitle = subtitle(track, &addon.name);
                        if srt && subtitle.format.is_none() {
                            subtitle.format = Some("srt".into());
                        }
                        subtitle
                    })
                    .collect::<Vec<_>>(),
            )
        });
        let mut seen = HashSet::new();
        Ok(answers
            .into_iter()
            .flatten()
            .flatten()
            .filter(|subtitle| seen.insert(subtitle.url.clone()))
            .collect())
    }
}

fn subtitle(track: Track, from: &str) -> Subtitle {
    Subtitle {
        url: track.url,
        lang: track.lang,
        format: track.format,
        provider_name: Some(from.into()),
        ..Default::default()
    }
}

fn playable(mut streams: Vec<Stream>) -> Vec<Stream> {
    let mut seen = HashSet::new();
    streams.retain(|stream| {
        let plays = matches!(stream.target, Target::Link(_) | Target::Torrent { .. });
        plays && seen.insert(format!("{:?}{:?}", stream.target, stream.headers))
    });
    streams
}

impl Stream {
    /// For the list of links.
    pub fn label(&self) -> String {
        let parts = [&self.name, &self.description];
        let parts = parts.iter().filter_map(|part| part.as_deref());
        let parts: Vec<&str> = parts.filter(|part| !part.is_empty()).collect();
        if parts.is_empty() {
            "Stream".into()
        } else {
            parts.join(" · ")
        }
    }

    pub fn quality(&self) -> Option<&'static str> {
        let label = self.label().to_lowercase();
        let words: Vec<&str> = label
            .split(|letter: char| !letter.is_alphanumeric())
            .collect();
        ["2160p", "4k", "1080p", "720p", "480p", "360p", "cam"]
            .into_iter()
            .find(|quality| words.contains(quality))
    }

    /// For the player. A torrent becomes a magnet link (task 16 plays it).
    pub fn video(&self, addon: &str) -> Option<VideoSource> {
        let (url, container, file) = match &self.target {
            Target::Link(url) => {
                let path = Url::parse(url).ok()?.path().to_lowercase();
                let container = if path.ends_with(".m3u8") {
                    Container::Hls
                } else if path.ends_with(".mp4") || path.ends_with(".mkv") {
                    Container::Mp4
                } else {
                    Container::Unknown
                };
                (url.clone(), container, None)
            }
            Target::Torrent {
                hash,
                file,
                trackers,
            } => {
                let trackers: String = trackers
                    .iter()
                    .map(|tracker| format!("&tr={}", encode(tracker)))
                    .collect();
                let url = format!("magnet:?xt=urn:btih:{hash}{trackers}");
                let file = file.and_then(|file| usize::try_from(file).ok());
                (url, Container::Torrent, file)
            }
            Target::YouTube(_) | Target::Page(_) => return None,
        };
        let subtitles = self.subtitles.iter().cloned();
        Some(VideoSource {
            url,
            quality: self.quality().map(str::to_owned),
            label: Some(self.label()),
            container,
            headers: (!self.headers.is_empty()).then(|| self.headers.clone()),
            kind: AudioKind::default(),
            subtitles: subtitles.map(|track| subtitle(track, addon)).collect(),
            torrent_file_index: file,
            binge_group: self.binge_group.clone(),
            ..Default::default()
        })
    }
}

fn episodes(link: &Ref, meta: &Meta) -> Vec<Episode> {
    let blank = |id: &str, title: &str, number: Option<f64>, url: String| {
        let value = serde_json::json!({ "id": id, "title": title, "number": number, "url": url });
        serde_json::from_value::<Episode>(value).ok()
    };
    if !meta.videos.is_empty() {
        let videos = meta.videos.iter();
        return videos
            .filter_map(|video| {
                let title = video.title.clone().unwrap_or_else(|| {
                    let number = video.episode.map(|number| number.to_string());
                    format!("Episode {}", number.unwrap_or_default())
                        .trim()
                        .into()
                });
                let url = link.with(Some(&video.id)).encode();
                let number = video.episode.map(|number| number as f64);
                let mut episode = blank(&episode_id(link, &video.id), &title, number, url)?;
                episode.date = video.released.clone();
                episode.thumbnail = video.thumbnail.clone();
                episode.season = video.season;
                episode.description = video.overview.clone();
                episode.meta_title = video.title.clone();
                Some(episode)
            })
            .collect();
    }
    if let Some(video) = &meta.default_video {
        let url = link.with(Some(video)).encode();
        let episode = blank(&episode_id(link, video), &meta.name, Some(1.0), url);
        return episode
            .map(|mut episode| {
                episode.season = Some(0);
                episode
            })
            .into_iter()
            .collect();
    }
    let single = [&meta.kind, &link.kind]
        .iter()
        .any(|kind| is_movie(kind) || is_channel(kind));
    if !single {
        return Vec::new();
    }
    let id = episode_id(link, &link.item);
    let episode = blank(&id, &meta.name, Some(1.0), link.with(None).encode());
    episode.into_iter().collect()
}
