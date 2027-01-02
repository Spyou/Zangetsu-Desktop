//! What an addon says about itself and gives, read from its JSON. Addons are
//! made by many people, so anything can be missing or of another kind.

use std::collections::BTreeMap;

use base::models::Headers;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use url::Url;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Resource {
    pub name: String,
    #[serde(default)]
    pub types: Vec<String>,
    #[serde(default)]
    pub id_prefixes: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Extra {
    pub name: String,
    #[serde(default)]
    pub is_required: bool,
    #[serde(default)]
    pub options: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Catalog {
    #[serde(rename = "type")]
    pub kind: String,
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub extras: Vec<Extra>,
}

impl Catalog {
    pub fn extra(&self, name: &str) -> Option<&Extra> {
        self.extras.iter().find(|extra| extra.name == name)
    }

    /// The genre to ask for when the addon wants one.
    pub(crate) fn needed_genre(&self) -> Option<&str> {
        let genre = self.extra("genre").filter(|genre| genre.is_required)?;
        let mut options = genre.options.iter();
        options
            .find(|option| !option.is_empty())
            .map(String::as_str)
    }

    pub fn can_search(&self) -> bool {
        self.extra("search").is_some() && self.needs_only(&["search"])
    }

    pub fn can_browse(&self) -> bool {
        self.needs_only(&[])
    }

    fn needs_only(&self, known: &[&str]) -> bool {
        self.extras
            .iter()
            .filter(|extra| extra.is_required && !known.contains(&extra.name.as_str()))
            .all(|extra| extra.name == "genre" && self.needed_genre().is_some())
    }
}

/// An installed addon. The JSON is the same as in the mobile app, because the
/// account passes it between both.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Addon {
    pub id: String,
    pub name: String,
    pub version: String,
    pub manifest_id: String,
    #[serde(default)]
    pub types: Vec<String>,
    #[serde(default)]
    pub id_prefixes: Vec<String>,
    #[serde(default)]
    pub resources: Vec<Resource>,
    #[serde(default)]
    pub catalogs: Vec<Catalog>,
    #[serde(default = "yes")]
    pub enabled: bool,
    #[serde(default)]
    pub revision: i64,
    #[serde(default)]
    pub created_at: i64,
    /// Names the addon without telling its link, which can hold a key.
    #[serde(default)]
    pub url_digest: String,
    pub description: Option<String>,
    pub logo: Option<String>,
    pub position: Option<i64>,
    /// Each is `["type","id"]` as text.
    #[serde(default)]
    pub hidden_catalogs: Vec<String>,
    pub configuration_url: Option<String>,
    #[serde(default)]
    pub configurable: bool,
    /// What a newer mobile app added.
    #[serde(flatten)]
    pub other: Map<String, Value>,
}

fn yes() -> bool {
    true
}

pub(crate) fn text(value: &Value) -> Option<String> {
    value.as_str().map(str::to_owned)
}

fn texts(value: &Value) -> Vec<String> {
    value
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(text)
        .collect()
}

fn whole(value: &Value) -> Option<i64> {
    value.as_i64().or_else(|| {
        value
            .as_f64()
            .filter(|n| n.fract() == 0.0)
            .map(|n| n as i64)
    })
}

impl Addon {
    /// `None` when this isn't a manifest.
    pub(crate) fn from_manifest(manifest: &Value, base: &Url) -> Option<Self> {
        let id = text(&manifest["id"])?;
        let hints = &manifest["behaviorHints"];
        let absolute = |value: &Value| {
            let link = text(value).filter(|link| !link.is_empty())?;
            // Relative to the manifest, which is inside the addon's folder.
            let mut folder = base.clone();
            folder.set_query(None);
            folder.set_path(&format!("{}/", base.path().trim_end_matches('/')));
            folder.join(&link).ok().map(String::from)
        };
        let resources = manifest["resources"].as_array().into_iter().flatten();
        let catalogs = manifest["catalogs"].as_array().into_iter().flatten();
        Some(Self {
            name: text(&manifest["name"]).unwrap_or_else(|| id.clone()),
            version: text(&manifest["version"]).unwrap_or_else(|| "0.0.0".into()),
            manifest_id: id,
            types: texts(&manifest["types"]),
            id_prefixes: texts(&manifest["idPrefixes"]),
            resources: resources
                .filter_map(|resource| {
                    Some(Resource {
                        name: text(resource).or_else(|| text(&resource["name"]))?,
                        types: texts(&resource["types"]),
                        id_prefixes: texts(&resource["idPrefixes"]),
                    })
                })
                .collect(),
            catalogs: catalogs
                .filter_map(|catalog| {
                    let id = text(&catalog["id"])?;
                    Some(Catalog {
                        kind: text(&catalog["type"])?,
                        name: text(&catalog["name"]).unwrap_or_else(|| id.clone()),
                        id,
                        extras: read_extras(catalog),
                    })
                })
                .collect(),
            description: text(&manifest["description"]),
            logo: absolute(&manifest["logo"]),
            configuration_url: absolute(&hints["configurationURL"]),
            configurable: hints["configurable"] == true,
            id: String::new(),
            enabled: true,
            revision: 0,
            created_at: 0,
            url_digest: String::new(),
            position: None,
            hidden_catalogs: Vec::new(),
            other: Map::new(),
        })
    }

    pub fn resource(&self, name: &str) -> Option<&Resource> {
        self.resources.iter().find(|resource| resource.name == name)
    }

    /// Whether the addon can say something about this title.
    pub(crate) fn accepts(&self, resource: &str, kind: &str, id: &str) -> bool {
        let fits = |types: &[String], starts: &[String]| {
            (types.is_empty() || types.iter().any(|name| name == kind))
                && (starts.is_empty() || starts.iter().any(|start| id.starts_with(start)))
        };
        self.resource(resource)
            .is_some_and(|found| fits(&found.types, &found.id_prefixes))
            && fits(&self.types, &self.id_prefixes)
    }

    pub(crate) fn catalog_key(kind: &str, id: &str) -> String {
        json!([kind, id]).to_string()
    }

    pub fn shows(&self, catalog: &Catalog) -> bool {
        let key = Self::catalog_key(&catalog.kind, &catalog.id);
        !self.hidden_catalogs.contains(&key)
    }
}

/// Newer addons write `extra`, and older ones two lists of names.
fn read_extras(catalog: &Value) -> Vec<Extra> {
    let mut extras: Vec<Extra> = catalog["extra"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|extra| {
            Some(Extra {
                name: text(&extra["name"])?,
                is_required: extra["isRequired"] == true,
                options: texts(&extra["options"]),
            })
        })
        .collect();
    for (list, required) in [("extraSupported", false), ("extraRequired", true)] {
        for name in texts(&catalog[list]) {
            match extras.iter_mut().find(|extra| extra.name == name) {
                Some(extra) => extra.is_required |= required,
                None => extras.push(Extra {
                    name,
                    is_required: required,
                    options: Vec::new(),
                }),
            }
        }
    }
    extras
}

#[derive(Clone, Debug, PartialEq)]
pub enum Target {
    Link(String),
    Torrent {
        /// In lower case.
        hash: String,
        file: Option<i64>,
        trackers: Vec<String>,
    },
    YouTube(String),
    /// A page for the browser.
    Page(String),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Track {
    pub url: String,
    pub lang: String,
    /// "srt" and so on, from the end of the link.
    pub format: Option<String>,
}

/// A link that an addon gave for an episode or movie.
#[derive(Clone, Debug, PartialEq)]
pub struct Stream {
    pub target: Target,
    pub name: Option<String>,
    pub description: Option<String>,
    pub headers: Headers,
    pub subtitles: Vec<Track>,
    pub file_name: Option<String>,
    /// The next episode plays with the same one.
    pub binge_group: Option<String>,
    pub video_hash: Option<String>,
    pub video_size: Option<i64>,
}

fn is_web(link: &str) -> bool {
    Url::parse(link).is_ok_and(|url| matches!(url.scheme(), "http" | "https"))
}

fn is_hash(text: &str) -> bool {
    let hex = text.len() == 40 && text.bytes().all(|byte| byte.is_ascii_hexdigit());
    let base32 = text.len() == 32
        && text
            .bytes()
            .all(|byte| byte.is_ascii_alphabetic() || (b'2'..=b'7').contains(&byte));
    hex || base32
}

fn is_tracker(link: &str) -> bool {
    Url::parse(link)
        .is_ok_and(|url| matches!(url.scheme(), "http" | "https" | "udp" | "ws" | "wss"))
}

fn read_magnet(link: &str) -> Option<Target> {
    let link = Url::parse(link).ok()?;
    let (mut hash, mut file, mut trackers) = (None, None, Vec::new());
    for (name, value) in link.query_pairs() {
        match &*name {
            "xt" => {
                let found = value.strip_prefix("urn:btih:").filter(|hash| is_hash(hash));
                hash = found.map(str::to_lowercase).or(hash);
            }
            "tr" if is_tracker(&value) => trackers.push(value.into_owned()),
            "so" => file = Some(value.parse().ok().filter(|file| *file >= 0)?),
            _ => {}
        }
    }
    Some(Target::Torrent {
        hash: hash?,
        file,
        trackers,
    })
}

pub(crate) fn read_tracks(list: &Value) -> Vec<Track> {
    list.as_array()
        .into_iter()
        .flatten()
        .filter_map(|track| {
            let url = text(&track["url"]).filter(|url| is_web(url))?;
            let path = Url::parse(&url).ok()?.path().to_lowercase();
            let format = path.rsplit_once('.').map(|(_, end)| end.to_owned());
            Some(Track {
                lang: text(&track["lang"])?,
                format: format.filter(|end| !end.is_empty() && !end.contains('/')),
                url,
            })
        })
        .collect()
}

impl Stream {
    /// `None` for a kind of link that we don't know.
    pub(crate) fn read(stream: &Value) -> Option<Self> {
        let hints = &stream["behaviorHints"];
        let file = match &stream["fileIdx"] {
            Value::Null => None,
            file => Some(whole(file).filter(|file| (0..=i64::from(i32::MAX)).contains(file))?),
        };
        let own_trackers: Vec<String> = texts(&stream["sources"])
            .iter()
            .filter_map(|source| source.strip_prefix("tracker:"))
            .filter(|tracker| is_tracker(tracker))
            .map(str::to_owned)
            .collect();
        let url = text(&stream["url"]);
        let filled = |name: &str| text(&stream[name]).filter(|text| !text.is_empty());
        let target = if let Some(magnet) = url.as_deref().filter(|url| url.starts_with("magnet:")) {
            let Target::Torrent {
                hash,
                file: named,
                mut trackers,
            } = read_magnet(magnet)?
            else {
                return None;
            };
            trackers.extend(own_trackers);
            Target::Torrent {
                hash,
                file: file.or(named),
                trackers,
            }
        } else if let Some(hash) = filled("infoHash") {
            Target::Torrent {
                hash: is_hash(&hash).then(|| hash.to_lowercase())?,
                file,
                trackers: own_trackers,
            }
        } else if let Some(url) = url.filter(|url| is_web(url)) {
            Target::Link(url)
        } else if let Some(video) = filled("ytId") {
            Target::YouTube(video)
        } else {
            Target::Page(filled("externalUrl").filter(|url| is_web(url))?)
        };
        Some(Self {
            target,
            name: text(&stream["name"]),
            description: text(&stream["description"]).or_else(|| text(&stream["title"])),
            headers: hints["proxyHeaders"]["request"]
                .as_object()
                .into_iter()
                .flatten()
                .filter_map(|(name, value)| Some((name.clone(), text(value)?)))
                .collect(),
            subtitles: read_tracks(&stream["subtitles"]),
            file_name: text(&hints["filename"]),
            binge_group: text(&hints["bingeGroup"]),
            video_hash: text(&hints["videoHash"]),
            video_size: whole(&hints["videoSize"]),
        })
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Video {
    pub id: String,
    pub title: Option<String>,
    pub season: Option<i64>,
    pub episode: Option<i64>,
    pub thumbnail: Option<String>,
    pub overview: Option<String>,
    pub released: Option<String>,
    /// Some addons give the links with the episode.
    pub streams: Vec<Stream>,
}

/// The page of a title.
#[derive(Clone, Debug, PartialEq)]
pub struct Meta {
    pub id: String,
    pub kind: String,
    pub name: String,
    pub poster: Option<String>,
    pub background: Option<String>,
    pub logo: Option<String>,
    pub description: Option<String>,
    pub release_info: Option<String>,
    pub genres: Vec<String>,
    pub videos: Vec<Video>,
    pub default_video: Option<String>,
    pub has_scheduled: bool,
    /// The ids of other websites: "imdb", "tmdb", "mal" and "kitsu".
    pub ids: BTreeMap<&'static str, String>,
}

pub(crate) fn is_imdb(id: &str) -> bool {
    id.strip_prefix("tt")
        .is_some_and(|rest| !rest.is_empty() && rest.bytes().all(|byte| byte.is_ascii_digit()))
}

/// The number in an id such as `tmdb:5`.
pub(crate) fn id_of<'i>(id: &'i str, website: &str) -> Option<&'i str> {
    let rest = id.strip_prefix(website)?.strip_prefix(':')?;
    (!rest.is_empty() && rest.bytes().all(|byte| byte.is_ascii_digit())).then_some(rest)
}

impl Meta {
    pub(crate) fn read(meta: &Value, kind: &str) -> Option<Self> {
        let id = text(&meta["id"])?;
        let filled = |name: &str| {
            let text = text(&meta[name])?.trim().to_owned();
            (!text.is_empty()).then_some(text)
        };
        let id_text = |name: &str| match &meta[name] {
            Value::Number(number) => Some(number.to_string()),
            value => text(value).filter(|id| !id.is_empty()),
        };
        let mut ids = BTreeMap::new();
        for (website, names) in [
            ("imdb", ["imdb_id", "imdbId"]),
            ("tmdb", ["moviedb_id", "tmdb_id"]),
            ("mal", ["mal_id", "malId"]),
            ("kitsu", ["kitsu_id", "kitsuId"]),
        ] {
            let named = names.iter().find_map(|name| id_text(name));
            let own = if website == "imdb" {
                is_imdb(&id).then(|| id.clone())
            } else {
                id_of(&id, website).map(str::to_owned)
            };
            let named = named.filter(|id| website != "imdb" || is_imdb(id));
            if let Some(found) = named.or(own) {
                ids.insert(website, found);
            }
        }
        let videos = meta["videos"].as_array().into_iter().flatten();
        Some(Self {
            kind: filled("type").unwrap_or_else(|| kind.into()),
            name: text(&meta["name"]).unwrap_or_else(|| id.clone()),
            poster: filled("poster"),
            background: filled("background").or_else(|| filled("landscapePoster")),
            logo: filled("logo"),
            description: text(&meta["description"]),
            release_info: text(&meta["releaseInfo"]),
            genres: texts(&meta["genres"]),
            videos: videos
                .filter_map(|video| {
                    Some(Video {
                        id: text(&video["id"])?,
                        title: text(&video["title"]).or_else(|| text(&video["name"])),
                        season: whole(&video["season"]),
                        episode: whole(&video["episode"]),
                        thumbnail: text(&video["thumbnail"]),
                        overview: text(&video["overview"]),
                        released: text(&video["released"]).or_else(|| text(&video["releaseInfo"])),
                        streams: read_streams(&video["streams"]),
                    })
                })
                .collect(),
            default_video: filled("defaultVideoId")
                .or_else(|| text(&meta["behaviorHints"]["defaultVideoId"])),
            has_scheduled: meta["behaviorHints"]["hasScheduledVideos"] == true,
            ids,
            id,
        })
    }
}

pub(crate) fn read_streams(list: &Value) -> Vec<Stream> {
    let list = list.as_array().into_iter().flatten();
    list.filter_map(Stream::read).collect()
}
