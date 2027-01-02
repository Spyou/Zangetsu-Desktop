//! Finds out whether two sources mean the same title. The rules are the mobile
//! app's (`media_item.dart`), so both apps pick the same one.

use std::sync::LazyLock;

use regex::Regex;

use crate::models::MediaItem;

const NOISE: &str = r"watch|online|full\s*movie|free|dual\s*audio|multi\s*audio|[0-9]{3,4}p|4k|hd|cam|hdrip|webrip|bluray";

/// Words that say nothing about which title it is.
static NOISE_WORDS: LazyLock<Regex> =
    LazyLock::new(|| pattern(&format!(r"(?i-u:\b(?:{NOISE})\b)")));
/// These as well as the year, season and part.
static DECORATIONS: LazyLock<Regex> = LazyLock::new(|| {
    pattern(&format!(
        r"(?i-u:\b(?:(?:19|20)[0-9]{{2}}|s[0-9]{{1,2}}(?:e[0-9]{{1,3}})?|season\s*[0-9]+|part\s*[0-9]+|episode\s*[0-9]+|{NOISE})\b)"
    ))
});

fn pattern(text: &str) -> Regex {
    Regex::new(text).expect("the pattern is fixed and tested")
}

/// What is being looked for.
#[derive(Clone, Copy, Default)]
pub struct Wanted<'a> {
    pub title: &'a str,
    /// Catalogues say the English title, but many sources use the Romaji one.
    pub other_titles: &'a [&'a str],
    pub mal_id: Option<i64>,
}

impl Wanted<'_> {
    fn titles(&self) -> impl Iterator<Item = &str> {
        std::iter::once(self.title).chain(self.other_titles.iter().copied())
    }

    fn same_mal_id(&self, item: &MediaItem) -> bool {
        self.mal_id.is_some() && self.mal_id == item.mal_id
    }
}

/// Only letters and numbers, lowercase, with accents folded and `&` spelled out.
pub fn normalize(title: &str) -> String {
    let mut out = String::with_capacity(title.len());
    for letter in title.to_lowercase().chars() {
        match letter {
            '&' | '＆' | '﹠' => out.push_str("and"),
            'á' | 'à' | 'â' | 'ä' | 'ã' | 'å' | 'ā' => out.push('a'),
            'é' | 'è' | 'ê' | 'ë' | 'ē' => out.push('e'),
            'í' | 'ì' | 'î' | 'ï' | 'ī' => out.push('i'),
            'ó' | 'ò' | 'ô' | 'ö' | 'õ' | 'ø' | 'ō' => out.push('o'),
            'ú' | 'ù' | 'û' | 'ü' | 'ū' => out.push('u'),
            'ñ' => out.push('n'),
            'ç' => out.push('c'),
            'ý' | 'ÿ' => out.push('y'),
            'ß' => out.push_str("ss"),
            'æ' => out.push_str("ae"),
            'œ' => out.push_str("oe"),
            _ => out.push(letter),
        }
    }
    static OTHER: LazyLock<Regex> = LazyLock::new(|| pattern(r"[^\p{L}\p{N}]+"));
    OTHER.replace_all(&out, "").into_owned()
}

fn compare(item: &MediaItem, title: &str, without: &Regex) -> bool {
    let clean = |title: &str| normalize(&without.replace_all(title, " "));
    let wanted = clean(title);
    !wanted.is_empty()
        && (wanted == clean(&item.title)
            || item
                .english_title
                .as_deref()
                .is_some_and(|english| wanted == clean(english)))
}

/// Strict enough to keep their progress together: the year, season and part
/// count, so "Season 3" never becomes the first season.
pub fn is_same(item: &MediaItem, title: &str, mal_id: Option<i64>) -> bool {
    (mal_id.is_some() && mal_id == item.mal_id) || compare(item, title, &NOISE_WORDS)
}

/// Good enough to accept a search result: "Reacher" finds "Reacher (2022)".
pub fn matches(item: &MediaItem, wanted: &Wanted<'_>) -> bool {
    wanted.same_mal_id(item)
        || wanted
            .titles()
            .any(|title| compare(item, title, &DECORATIONS))
}

/// The best search result, or the first one when none fits.
pub fn best<'a>(results: &'a [MediaItem], wanted: &Wanted<'_>) -> Option<&'a MediaItem> {
    results
        .iter()
        .find(|item| wanted.same_mal_id(item))
        .or_else(|| {
            results
                .iter()
                .find(|item| wanted.titles().any(|title| is_same(item, title, None)))
        })
        .or_else(|| results.iter().find(|item| matches(item, wanted)))
        .or(results.first())
}

#[cfg(test)]
mod tests {
    //! Ported from `best_title_match_test.dart`.
    use super::*;
    use crate::models::MediaType;

    fn item(title: &str) -> MediaItem {
        MediaItem::new("src", MediaType::Anime, title, title)
    }

    fn with_id(title: &str, mal_id: i64) -> MediaItem {
        MediaItem {
            mal_id: Some(mal_id),
            ..item(title)
        }
    }

    fn wanted(title: &str) -> Wanted<'_> {
        Wanted {
            title,
            ..Default::default()
        }
    }

    fn picks(results: &[&str], title: &str) -> String {
        let results: Vec<_> = results.iter().map(|title| item(title)).collect();
        best(&results, &wanted(title)).unwrap().title.clone()
    }

    #[test]
    fn picks_the_closest_result() {
        assert!(best(&[], &wanted("anything")).is_none());
        for (results, title, expected) in [
            (
                &["Yi Nian Yongheng 4", "Yi Nian Yongheng"][..],
                "Yi Nian Yong Heng",
                "Yi Nian Yongheng",
            ),
            (
                &[
                    "Mushoku Tensei III: Isekai",
                    "Mushoku Tensei: Jobless Reincarnation",
                ],
                "Mushoku Tensei: Jobless Reincarnation",
                "Mushoku Tensei: Jobless Reincarnation",
            ),
            (
                &["Attack on Titan Final", "ATTACK ON TITAN!"],
                "attack on titan",
                "ATTACK ON TITAN!",
            ),
            (&["Other", "Reacher (2022)"], "Reacher", "Reacher (2022)"),
            (
                &["Other", "Reacher Season 1"],
                "Reacher",
                "Reacher Season 1",
            ),
            (
                &["Other", "Watch Reacher Online"],
                "Reacher",
                "Watch Reacher Online",
            ),
            (&["First", "Second"], "Unrelated", "First"),
        ] {
            assert_eq!(picks(results, title), expected, "{title}");
        }
    }

    #[test]
    fn uses_ids_english_and_other_titles() {
        let results = [
            with_id("Mushoku Tensei III", 111),
            with_id("Mushoku Tensei", 222),
        ];
        let by_id = Wanted {
            mal_id: Some(222),
            ..wanted("Something else")
        };
        assert_eq!(best(&results, &by_id).unwrap().mal_id, Some(222));
        let english = MediaItem {
            english_title: Some("Attack on Titan".into()),
            ..item("Shingeki no Kyojin")
        };
        let results = [item("Other"), english];
        let found = best(&results, &wanted("Attack on Titan")).unwrap();
        assert_eq!(found.title, "Shingeki no Kyojin");
        let results = [
            item("Mushoku Tensei III: Isekai Ittara Honki Dasu"),
            item("Mushoku Tensei II: Isekai Ittara Honki Dasu Part 2"),
        ];
        let romaji = Wanted {
            other_titles: &["Mushoku Tensei II: Isekai Ittara Honki Dasu Part 2"],
            ..wanted("Mushoku Tensei: Jobless Reincarnation Season 2 Part 2")
        };
        assert_eq!(best(&results, &romaji).unwrap().title, results[1].title);
    }

    #[test]
    fn refuses_titles_that_only_look_alike() {
        for (title, other) in [
            ("The Reluctant Preacher", "Reacher"),
            ("Spider-Man", "Spider-Man: Brand New Day"),
            ("Above & Beyond", "Above & Below"),
            ("Below", "Above & Below"),
            ("2012", ""),
        ] {
            assert!(!matches(&item(title), &wanted(other)), "{title}");
        }
        assert!(matches(&item("Above and Below"), &wanted("Above & Below")));
        assert!(!is_same(
            &item("Attack on Titan Season 3"),
            "Attack on Titan",
            None
        ));
        assert!(is_same(
            &item("Attack on Titan 1080p"),
            "Attack on Titan",
            None
        ));
    }

    #[test]
    fn folds_accents_and_keeps_other_alphabets() {
        assert_eq!(normalize("Pokémon"), "pokemon");
        assert_eq!(normalize("Tom & Jerry"), "tomandjerry");
        assert_eq!(normalize("進撃の巨人!"), "進撃の巨人");
        assert_eq!(normalize("هجوم العمالقة"), "هجومالعمالقة");
    }
}
