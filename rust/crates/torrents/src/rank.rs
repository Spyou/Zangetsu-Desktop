//! Sorts and filters links by what their names say, as the person set it.

use std::{cmp::Ordering, sync::LazyLock};

use base::settings::Settings;
use regex::Regex;

/// What an addon says about a link.
#[derive(Clone, Copy, Debug, Default)]
pub struct Link<'a> {
    pub name: &'a str,
    pub description: &'a str,
    pub file_name: Option<&'a str>,
    pub size: Option<u64>,
    /// TorBox has it ready.
    pub is_ready: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Sort {
    #[default]
    Addon,
    Quality,
    Biggest,
    Smallest,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Keep {
    #[default]
    Any,
    Exclude,
    Prefer,
    Only,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Codec {
    #[default]
    Any,
    Hevc,
    Avc,
    Av1,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Filters {
    pub sort: Sort,
    /// The height in pixels. 0 takes all.
    pub least_quality: u32,
    /// 0 shows all.
    pub most: usize,
    pub dolby_vision: Keep,
    pub hdr: Keep,
    pub codec: Codec,
}

// The names are those of the mobile app, because backups hold them.
const SORTS: [(&str, Sort); 4] = [
    ("default", Sort::Addon),
    ("quality", Sort::Quality),
    ("size_desc", Sort::Biggest),
    ("size_asc", Sort::Smallest),
];
const QUALITIES: [(&str, u32); 4] = [("any", 0), ("720p", 720), ("1080p", 1080), ("2160p", 2160)];
const KEEPS: [(&str, Keep); 4] = [
    ("any", Keep::Any),
    ("exclude", Keep::Exclude),
    ("prefer", Keep::Prefer),
    ("only", Keep::Only),
];
const CODECS: [(&str, Codec); 4] = [
    ("any", Codec::Any),
    ("hevc", Codec::Hevc),
    ("avc", Codec::Avc),
    ("av1", Codec::Av1),
];
const LIMITS: [usize; 4] = [0, 5, 10, 20];

fn key(name: &str) -> String {
    format!("torbox_prefs.{name}")
}

impl Filters {
    pub fn load(settings: &Settings<'_>) -> Self {
        fn read<T: Copy + Default>(settings: &Settings<'_>, name: &str, names: &[(&str, T)]) -> T {
            let saved: Option<String> = settings.get(&key(name));
            let found = names
                .iter()
                .find(|(name, _)| Some(*name) == saved.as_deref());
            found.map_or_else(T::default, |(_, value)| *value)
        }
        let most = settings.get(&key("maxResults")).unwrap_or(0);
        Self {
            sort: read(settings, "streamSortMode", &SORTS),
            least_quality: read(settings, "minQuality", &QUALITIES),
            most: if LIMITS.contains(&most) { most } else { 0 },
            dolby_vision: read(settings, "dolbyVisionFilter", &KEEPS),
            hdr: read(settings, "hdrFilter", &KEEPS),
            codec: read(settings, "codecFilter", &CODECS),
        }
    }

    pub fn save(&self, settings: &Settings<'_>) -> Result<(), base::store::Error> {
        fn write<T: PartialEq>(
            settings: &Settings<'_>,
            name: &str,
            names: &[(&str, T)],
            value: T,
        ) -> Result<(), base::store::Error> {
            let found = names.iter().find(|(_, other)| *other == value);
            settings.set(&key(name), found.map_or(names[0].0, |(name, _)| name))
        }
        write(settings, "streamSortMode", &SORTS, self.sort)?;
        write(settings, "minQuality", &QUALITIES, self.least_quality)?;
        settings.set(&key("maxResults"), &self.most)?;
        write(settings, "dolbyVisionFilter", &KEEPS, self.dolby_vision)?;
        write(settings, "hdrFilter", &KEEPS, self.hdr)?;
        write(settings, "codecFilter", &CODECS, self.codec)
    }
}

pub(crate) fn regex(text: &str) -> Regex {
    #[allow(clippy::unwrap_used)]
    Regex::new(text).unwrap()
}

struct Words {
    quality: Regex,
    size: Regex,
    dolby_vision: Regex,
    hdr: Regex,
    hevc: Regex,
    avc: Regex,
    av1: Regex,
}

static WORDS: LazyLock<Words> = LazyLock::new(|| Words {
    quality: regex(r"\b(4k|2160p|1080p|720p|480p)\b"),
    size: regex(r"\b(\d+(?:[.,]\d+)?)\s*(gib|gb|mib|mb)\b"),
    dolby_vision: regex(r"\b(?:dolby[ ._-]*vision|dovi|dv)\b"),
    hdr: regex(r"\bhdr(?:10)?(?:\+|\b)"),
    hevc: regex(r"\b(?:hevc|[xh][ ._-]?265)\b"),
    avc: regex(r"\b(?:avc|[xh][ ._-]?264)\b"),
    av1: regex(r"\bav1\b"),
});

fn size(link: &Link<'_>, text: &str) -> Option<u64> {
    if let Some(size) = link.size.filter(|size| *size > 0) {
        return Some(size);
    }
    let found = WORDS.size.captures(text)?;
    let amount: f64 = found[1].replace(',', ".").parse().ok()?;
    let unit = match &found[2] {
        "gib" => 1_073_741_824.,
        "gb" => 1e9,
        "mib" => 1_048_576.,
        _ => 1e6,
    };
    Some((amount * unit).round() as u64).filter(|size| *size > 0)
}

/// Those without a size come last.
fn by_size(left: Option<u64>, right: Option<u64>, biggest_first: bool) -> Ordering {
    match (left, right) {
        (Some(left), Some(right)) if biggest_first => right.cmp(&left),
        (Some(left), Some(right)) => left.cmp(&right),
        (left, right) => right.is_some().cmp(&left.is_some()),
    }
}

/// The places of the links to show, best first. Ready ones come before others.
pub fn rank(links: &[Link<'_>], filters: &Filters) -> Vec<usize> {
    struct Ranked {
        place: usize,
        is_ready: bool,
        liked: u32,
        quality: u32,
        size: Option<u64>,
    }
    let words = &*WORDS;
    let mut ranked: Vec<Ranked> = Vec::new();
    for (place, link) in links.iter().enumerate() {
        let text = format!("{} {}", link.name, link.description);
        let text = text.to_lowercase().replace('_', " ");
        let quality = words.quality.find_iter(&text).map(|found| {
            let found = found.as_str().trim_end_matches('p');
            if found == "4k" {
                2160
            } else {
                found.parse().unwrap_or(0)
            }
        });
        let quality = quality.max().unwrap_or(0);
        let (vision, hdr) = (
            words.dolby_vision.is_match(&text),
            words.hdr.is_match(&text),
        );
        let fits = |keep: Keep, has: bool| match keep {
            Keep::Exclude => !has,
            Keep::Only => has,
            Keep::Any | Keep::Prefer => true,
        };
        let codec = match filters.codec {
            Codec::Any => true,
            Codec::Hevc => words.hevc.is_match(&text),
            Codec::Avc => words.avc.is_match(&text),
            Codec::Av1 => words.av1.is_match(&text),
        };
        let good = quality >= filters.least_quality
            && fits(filters.dolby_vision, vision)
            && fits(filters.hdr, hdr)
            && codec;
        if good {
            ranked.push(Ranked {
                place,
                is_ready: link.is_ready,
                liked: u32::from(filters.dolby_vision == Keep::Prefer && vision)
                    + u32::from(filters.hdr == Keep::Prefer && hdr),
                quality,
                size: size(link, &text),
            });
        }
    }
    // Equal ones keep their order.
    ranked.sort_by(|left, right| {
        let first = right.is_ready.cmp(&left.is_ready);
        let liked = || right.liked.cmp(&left.liked);
        first.then_with(liked).then_with(|| match filters.sort {
            Sort::Addon => Ordering::Equal,
            Sort::Quality => right.quality.cmp(&left.quality),
            Sort::Biggest => by_size(left.size, right.size, true),
            Sort::Smallest => by_size(left.size, right.size, false),
        })
    });
    if filters.most > 0 {
        ranked.truncate(filters.most);
    }
    ranked.into_iter().map(|one| one.place).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sorts_and_filters() {
        let link = |name, is_ready| Link {
            name,
            is_ready,
            ..Link::default()
        };
        let links = [
            link("Film 1080p x265 2 GB", false),
            link("Film 4K HDR10+ HEVC 30,5 GiB", false),
            link("Film 720p H.264 900 MB", true),
            link("Film_2160p_DV_x265", false),
        ];
        let show = |filters: Filters| rank(&links, &filters);
        let all = Filters::default();
        assert_eq!(show(all), [2, 0, 1, 3]);
        let sort = |sort| Filters { sort, ..all };
        assert_eq!(show(sort(Sort::Quality)), [2, 1, 3, 0]);
        assert_eq!(show(sort(Sort::Biggest)), [2, 1, 0, 3]);
        assert_eq!(show(sort(Sort::Smallest)), [2, 0, 1, 3]);
        let filters = Filters {
            least_quality: 1080,
            dolby_vision: Keep::Prefer,
            codec: Codec::Hevc,
            most: 5,
            ..all
        };
        assert_eq!(show(filters), [3, 0, 1]);
        let no_hdr = Filters {
            hdr: Keep::Exclude,
            ..all
        };
        assert_eq!(show(no_hdr), [2, 0, 3]);

        let store = base::store::Store::in_memory().unwrap();
        let settings = Settings::new(&store);
        filters.save(&settings).unwrap();
        assert_eq!(Filters::load(&settings), filters);
        let saved: String = settings.get("torbox_prefs.minQuality").unwrap();
        assert_eq!(saved, "1080p");
    }
}
