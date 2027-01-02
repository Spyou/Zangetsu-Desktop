//! Finds the right video in a torrent with many files, such as a whole season.

use std::sync::LazyLock;

use regex::Regex;

use crate::Wanted;

const ENDINGS: [&str; 9] = [
    "mkv", "mp4", "m4v", "webm", "mov", "avi", "ts", "m2ts", "flv",
];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct File {
    /// With its folders.
    pub name: String,
    pub size: u64,
}

fn regex(text: &str) -> Regex {
    #[allow(clippy::unwrap_used)]
    Regex::new(text).unwrap()
}

fn short(name: &str) -> &str {
    name.rsplit(['/', '\\']).next().unwrap_or(name)
}

fn stem(name: &str) -> &str {
    let name = short(name);
    match name.rsplit_once('.') {
        Some((stem, end)) if ENDINGS.contains(&&*end.to_lowercase()) => stem,
        _ => name,
    }
}

fn is_video(file: &File) -> bool {
    let name = short(&file.name);
    stem(name).len() < name.len()
}

/// Only what people agree on when they write the same name.
fn plain(name: &str) -> String {
    static AND: LazyLock<Regex> = LazyLock::new(|| regex(r"\band\b"));
    let name = stem(name).to_lowercase();
    let name = AND.replace_all(&name, "");
    name.chars()
        .filter(|letter| letter.is_ascii_alphanumeric() || !letter.is_ascii())
        .collect()
}

/// Whether a file name is for this episode.
fn is_episode(name: &str, season: Option<u32>, episode: u32) -> bool {
    static BOTH: LazyLock<Regex> = LazyLock::new(|| {
        regex(r"(?i)(?:^|[^a-z0-9])(?:s(\d{1,4})[ ._-]*e(\d{1,5})|(\d{1,2})x(\d{1,3}))(?:[^0-9]|$)")
    });
    let number = |found: &regex::Captures<'_>, places: [usize; 2]| -> Option<u32> {
        let found = places.iter().find_map(|place| found.get(*place))?;
        found.as_str().parse().ok()
    };
    let mut names_one = false;
    for found in BOTH.captures_iter(name) {
        names_one = true;
        let right_season = season.is_none() || number(&found, [1, 3]) == season;
        if right_season && number(&found, [2, 4]) == Some(episode) {
            return true;
        }
    }
    // Without a season in its name, it is from the first one.
    if names_one || season.is_some_and(|season| season > 1) {
        return false;
    }
    let alone = regex(&format!(
        r"(?i)(?:^|[^a-z0-9])(?:ep(?:isode)?|e)[ ._-]*0*{episode}(?:v[0-9]+)?(?:[^a-z0-9]|$)|(?:^|[ ._\[-])0*{episode}(?:v[0-9]+)?(?:\s*\[|[ ._\])]|$)"
    ));
    alone.is_match(stem(name))
}

/// The place of the file to play. `None` when there is no video.
pub fn choose(files: &[File], wanted: &Wanted) -> Option<usize> {
    static BONUS: LazyLock<Regex> = LazyLock::new(|| {
        regex(r"(?i)(?:^|[^a-z0-9])(?:samples?|trailers?|extras?)(?:[^a-z0-9]|$)")
    });
    let videos: Vec<usize> = (0..files.len())
        .filter(|place| is_video(&files[*place]))
        .collect();
    let main = videos.iter().copied();
    let main: Vec<usize> = main
        .filter(|place| !BONUS.is_match(&files[*place].name))
        .collect();
    let places = if main.is_empty() { videos } else { main };
    if let Some(place) = wanted.file.filter(|place| places.contains(place)) {
        return Some(place);
    }
    let find = |is_it: &dyn Fn(&str) -> bool| {
        let mut places = places.iter().copied();
        places.find(|place| is_it(&files[*place].name))
    };
    if let Some(name) = wanted.file_name.as_deref().filter(|name| !name.is_empty()) {
        let name = short(name.trim());
        let same = find(&|other| short(other).eq_ignore_ascii_case(name));
        let close = plain(name);
        let found = same.or_else(|| find(&|other| !close.is_empty() && plain(other) == close));
        if found.is_some() {
            return found;
        }
    }
    let biggest = |places: &[usize]| {
        places
            .iter()
            .copied()
            .max_by_key(|place| files[*place].size)
    };
    if let Some(episode) = wanted.episode {
        let right: Vec<usize> = places
            .iter()
            .copied()
            .filter(|place| is_episode(short(&files[*place].name), wanted.season, episode))
            .collect();
        if !right.is_empty() {
            return biggest(&right);
        }
    }
    biggest(&places)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn files(names: &[&str]) -> Vec<File> {
        let sizes = (1..).map(|size| size * 100);
        names
            .iter()
            .zip(sizes)
            .map(|(name, size)| File {
                name: (*name).into(),
                size,
            })
            .collect()
    }

    fn episode(season: Option<u32>, episode: u32) -> Wanted {
        Wanted {
            season,
            episode: Some(episode),
            ..Wanted::default()
        }
    }

    #[test]
    fn finds_an_episode_in_a_season() {
        let pack = files(&[
            "Show/Show.S01E01.mkv",
            "Show/Show.S01E02.mkv",
            "Show/Show.S02E02.mkv",
            "Show/Sample/Show.S01E02.sample.mkv",
            "Show/info.txt",
        ]);
        assert_eq!(choose(&pack, &episode(Some(1), 2)), Some(1));
        assert_eq!(choose(&pack, &episode(Some(2), 2)), Some(2));
        // Nothing fits, so the biggest one.
        assert_eq!(choose(&pack, &episode(Some(3), 9)), Some(2));
        let by = |file: Option<usize>, name: &str| Wanted {
            file,
            file_name: Some(name.into()),
            ..Wanted::default()
        };
        assert_eq!(choose(&pack, &by(Some(0), "")), Some(0));
        // That one is a text, so the name counts.
        assert_eq!(choose(&pack, &by(Some(4), "show s01e02.MKV")), Some(1));
        assert_eq!(choose(&files(&["a.txt"]), &Wanted::default()), None);
        assert_eq!(choose(&files(&["sample.mkv"]), &Wanted::default()), Some(0));
    }

    #[test]
    fn reads_the_ways_people_write_episodes() {
        for name in [
            "[Team] Show - 05 [1920x1080].mkv",
            "Show - 05v2 (1080p).mkv",
            "Show Episode 5.mkv",
            "Show.1x05.mkv",
            "05.mkv",
            "Show S01 E05.mkv",
        ] {
            assert!(is_episode(name, Some(1), 5), "{name}");
            assert!(!is_episode(name, Some(1), 6), "{name}");
            assert!(!is_episode(name, Some(2), 5), "{name}");
        }
        assert!(!is_episode("Show 2005.mkv", None, 5));
        assert!(!is_episode("Show S02E15.mkv", None, 5));
    }
}
