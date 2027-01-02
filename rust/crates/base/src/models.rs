//! Titles, episodes and streams. Their JSON is the same as in the mobile app,
//! because sync and backups pass it between both.

use std::collections::BTreeMap;

use serde::{Deserialize, Deserializer, Serialize};

pub type Headers = BTreeMap<String, String>;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MediaType {
    Anime,
    Movie,
    Manga,
    Novel,
}

impl MediaType {
    pub fn is_reading(self) -> bool {
        matches!(self, Self::Manga | Self::Novel)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MediaStatus {
    Ongoing,
    Completed,
    Hiatus,
    Cancelled,
    #[default]
    #[serde(other)]
    Unknown,
}

/// A title in a row, a search or My List.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MediaItem {
    pub id: String,
    pub title: String,
    pub english_title: Option<String>,
    pub cover: Option<String>,
    pub cover_headers: Option<Headers>,
    pub banner: Option<String>,
    pub url: String,
    #[serde(rename = "type")]
    pub kind: MediaType,
    pub source_id: String,
    pub dub_badge: Option<String>,
    #[serde(default, deserialize_with = "whole")]
    pub sub_count: Option<i64>,
    #[serde(default, deserialize_with = "whole")]
    pub dub_count: Option<i64>,
    #[serde(default, deserialize_with = "whole")]
    pub mal_id: Option<i64>,
    #[serde(default, deserialize_with = "whole")]
    pub anilist_id: Option<i64>,
    #[serde(default, deserialize_with = "whole")]
    pub tmdb_id: Option<i64>,
    #[serde(default, deserialize_with = "or_default")]
    pub tmdb_is_tv: bool,
    pub imdb_id: Option<String>,
    pub saved_from: Option<String>,
    #[serde(default, deserialize_with = "whole")]
    pub saved_at_ms: Option<i64>,
    #[serde(default, deserialize_with = "or_default")]
    pub genres: Vec<String>,
    pub status: Option<MediaStatus>,
    #[serde(default, deserialize_with = "whole")]
    pub score: Option<i64>,
    #[serde(default, deserialize_with = "or_default")]
    pub is_adult: bool,
    /// What a source shows but nobody saves.
    #[serde(skip)]
    pub shown: Shown,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Shown {
    pub title_logo: Option<String>,
    pub poster_shape: Option<String>,
    pub landscape_poster: Option<String>,
    pub description: Option<String>,
    pub quality: Option<String>,
    /// Every other name, to find the title on a source.
    pub other_titles: Vec<String>,
}

impl MediaItem {
    pub fn new(
        source_id: impl Into<String>,
        kind: MediaType,
        url: impl Into<String>,
        title: impl Into<String>,
    ) -> Self {
        let url = url.into();
        Self {
            id: url.clone(),
            title: title.into(),
            english_title: None,
            cover: None,
            cover_headers: None,
            banner: None,
            url,
            kind,
            source_id: source_id.into(),
            dub_badge: None,
            sub_count: None,
            dub_count: None,
            mal_id: None,
            anilist_id: None,
            tmdb_id: None,
            tmdb_is_tv: false,
            imdb_id: None,
            saved_from: None,
            saved_at_ms: None,
            genres: Vec::new(),
            status: None,
            score: None,
            is_adult: false,
            shown: Shown::default(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Episode {
    pub id: String,
    pub title: String,
    pub number: Option<f64>,
    pub url: String,
    pub date: Option<String>,
    pub thumbnail: Option<String>,
    #[serde(default, deserialize_with = "or_default")]
    pub filler: bool,
    #[serde(skip)]
    pub season: Option<i64>,
    #[serde(skip)]
    pub description: Option<String>,
    /// The episode's real name from a catalogue, when the source has none.
    #[serde(skip)]
    pub meta_title: Option<String>,
    #[serde(skip)]
    pub scanlator: Option<String>,
    #[serde(skip)]
    pub rating: Option<f64>,
    #[serde(skip)]
    pub runtime_minutes: Option<i64>,
    /// Why it can't be opened, if it can't.
    #[serde(skip)]
    pub unavailable: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Tag {
    pub name: String,
    #[serde(default, deserialize_with = "whole")]
    pub rank: Option<i64>,
    #[serde(default, deserialize_with = "or_default")]
    pub is_spoiler: bool,
}

/// Everything about one title. Dates stay as the text they came in.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MediaDetail {
    pub id: String,
    pub title: String,
    pub english_title: Option<String>,
    pub cover: Option<String>,
    pub cover_headers: Option<Headers>,
    pub banner: Option<String>,
    pub url: String,
    pub description: Option<String>,
    #[serde(default, deserialize_with = "or_default")]
    pub status: MediaStatus,
    #[serde(default, deserialize_with = "or_default")]
    pub genres: Vec<String>,
    #[serde(default, deserialize_with = "or_default")]
    pub studios: Vec<String>,
    #[serde(default, deserialize_with = "or_default")]
    pub episodes: Vec<Episode>,
    #[serde(default, deserialize_with = "or_default")]
    pub cast: Vec<String>,
    pub year: Option<String>,
    #[serde(rename = "type")]
    pub kind: MediaType,
    pub source_id: String,
    #[serde(default, deserialize_with = "whole")]
    pub sub_count: Option<i64>,
    #[serde(default, deserialize_with = "whole")]
    pub dub_count: Option<i64>,
    #[serde(default, deserialize_with = "whole")]
    pub mal_id: Option<i64>,
    #[serde(default, deserialize_with = "whole")]
    pub tmdb_id: Option<i64>,
    #[serde(default, deserialize_with = "or_default")]
    pub tmdb_is_tv: bool,
    pub imdb_id: Option<String>,
    #[serde(default, deserialize_with = "whole")]
    pub score: Option<i64>,
    pub format: Option<String>,
    #[serde(default, deserialize_with = "whole")]
    pub duration_mins: Option<i64>,
    pub airing_at: Option<String>,
    #[serde(default, deserialize_with = "whole")]
    pub next_episode: Option<i64>,
    #[serde(default, deserialize_with = "or_default")]
    pub tags: Vec<Tag>,
    pub start_date: Option<String>,
    pub end_date: Option<String>,
    pub source_material: Option<String>,
    pub country: Option<String>,
    #[serde(default, deserialize_with = "whole")]
    pub popularity: Option<i64>,
    #[serde(default, deserialize_with = "whole")]
    pub favourites: Option<i64>,
    pub native_title: Option<String>,
    #[serde(default, deserialize_with = "or_default")]
    pub synonyms: Vec<String>,
    #[serde(default, deserialize_with = "or_default")]
    pub is_adult: bool,
    #[serde(default, deserialize_with = "or_default")]
    pub has_scheduled_videos: bool,
    #[serde(skip)]
    pub is_live: bool,
    /// Its names in other languages, whichever is shown.
    #[serde(skip)]
    pub other_titles: Vec<String>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Container {
    Hls,
    Mp4,
    Torrent,
    #[default]
    #[serde(other)]
    Unknown,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AudioKind {
    Sub,
    Dub,
    Raw,
    #[default]
    #[serde(other)]
    Unknown,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Subtitle {
    pub url: String,
    pub lang: String,
    pub label: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider_name: Option<String>,
    pub format: Option<String>,
    #[serde(default, rename = "default", deserialize_with = "or_default")]
    pub is_default: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VideoSource {
    pub url: String,
    pub quality: Option<String>,
    pub label: Option<String>,
    #[serde(default, deserialize_with = "or_default")]
    pub container: Container,
    pub headers: Option<Headers>,
    #[serde(default, deserialize_with = "or_default")]
    pub kind: AudioKind,
    pub audio_lang: Option<String>,
    #[serde(default, deserialize_with = "or_default")]
    pub subtitles: Vec<Subtitle>,
    pub subtitle_skew_seconds: Option<f64>,
    pub subtitle_skew_after_seconds: Option<f64>,
    #[serde(skip)]
    pub torrent_file_index: Option<usize>,
    /// Streams of the same group follow each other in the next episode.
    #[serde(skip)]
    pub binge_group: Option<String>,
    /// A ClearKey pair: key id and key.
    #[serde(skip)]
    pub drm: Option<(String, String)>,
}

/// Where a title stands in My List. Sync uses these names.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum WatchStatus {
    Planning,
    Watching,
    Completed,
    Paused,
    Dropped,
}

impl WatchStatus {
    pub const ALL: [Self; 5] = [
        Self::Planning,
        Self::Watching,
        Self::Completed,
        Self::Paused,
        Self::Dropped,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Planning => "planning",
            Self::Watching => "watching",
            Self::Completed => "completed",
            Self::Paused => "paused",
            Self::Dropped => "dropped",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|status| status.name() == name)
    }

    pub fn anilist(self) -> &'static str {
        match self {
            Self::Planning => "PLANNING",
            Self::Watching => "CURRENT",
            Self::Completed => "COMPLETED",
            Self::Paused => "PAUSED",
            Self::Dropped => "DROPPED",
        }
    }

    pub fn from_anilist(name: &str) -> Option<Self> {
        if name == "REPEATING" {
            return Some(Self::Watching);
        }
        Self::ALL
            .into_iter()
            .find(|status| status.anilist() == name)
    }

    pub fn mal(self, reading: bool) -> &'static str {
        match self {
            Self::Planning if reading => "plan_to_read",
            Self::Planning => "plan_to_watch",
            Self::Watching if reading => "reading",
            Self::Watching => "watching",
            Self::Completed => "completed",
            Self::Paused => "on_hold",
            Self::Dropped => "dropped",
        }
    }

    pub fn simkl(self) -> &'static str {
        match self {
            Self::Planning => "plantowatch",
            Self::Watching => "watching",
            Self::Completed => "completed",
            Self::Paused => "hold",
            Self::Dropped => "dropped",
        }
    }
}

/// Dart writes some whole numbers as `3.0`, and reads them back as 3.
fn whole<'de, D: Deserializer<'de>>(from: D) -> Result<Option<i64>, D::Error> {
    let number = Option::<serde_json::Number>::deserialize(from)?;
    Ok(number.and_then(|number| {
        number
            .as_i64()
            .or_else(|| number.as_f64().map(|number| number as i64))
    }))
}

/// A `null` counts as missing.
fn or_default<'de, D, T>(from: D) -> Result<T, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de> + Default,
{
    Ok(Option::deserialize(from)?.unwrap_or_default())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn reads_what_the_mobile_app_saved() {
        let saved = json!({
            "id": "1", "title": "A", "englishTitle": null, "cover": "https://x/a.jpg",
            "coverHeaders": { "Referer": "https://x" }, "banner": null, "url": "/a",
            "type": "anime", "sourceId": "s", "dubBadge": null, "subCount": 12.0,
            "dubCount": null, "malId": 5, "anilistId": null, "tmdbId": null,
            "tmdbIsTv": false, "imdbId": null, "savedFrom": null, "savedAtMs": 1767312000000_i64,
            "genres": ["Action"], "status": "ongoing", "score": null, "isAdult": false
        });
        let item: MediaItem = serde_json::from_value(saved.clone()).unwrap();
        assert_eq!(item.sub_count, Some(12));
        assert_eq!(item.status, Some(MediaStatus::Ongoing));
        // Every key goes back, so that the mobile app finds all of them.
        let mut again = serde_json::to_value(&item).unwrap();
        assert_eq!(again["subCount"], 12);
        again["subCount"] = json!(12.0);
        assert_eq!(again, saved);
    }

    #[test]
    fn old_and_odd_entries_still_open() {
        let item: MediaItem = serde_json::from_value(json!({
            "id": "1", "title": "A", "url": "/a", "type": "novel", "sourceId": "s",
            "genres": null, "status": "something new", "unknown key": 1
        }))
        .unwrap();
        assert!(item.genres.is_empty());
        assert_eq!(item.status, Some(MediaStatus::Unknown));
        assert!(item.kind.is_reading());
        let video: VideoSource =
            serde_json::from_value(json!({ "url": "u", "container": "dash" })).unwrap();
        assert_eq!(video.container, Container::Unknown);
        let missing = json!({ "id": "1", "title": "A", "type": "anime", "sourceId": "s" });
        assert!(serde_json::from_value::<MediaItem>(missing).is_err());
    }

    #[test]
    fn statuses_keep_their_names_everywhere() {
        for status in WatchStatus::ALL {
            assert_eq!(WatchStatus::from_name(status.name()), Some(status));
            assert_eq!(WatchStatus::from_anilist(status.anilist()), Some(status));
            assert_eq!(serde_json::to_value(status).unwrap(), status.name());
        }
        assert_eq!(WatchStatus::from_name("other"), None);
        assert_eq!(WatchStatus::Watching.mal(true), "reading");
        assert_eq!(WatchStatus::Paused.mal(true), "on_hold");
    }
}
