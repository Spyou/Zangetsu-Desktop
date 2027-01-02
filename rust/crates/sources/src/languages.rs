//! Hides sources in languages that the person doesn't read.

use std::collections::BTreeSet;

/// `pt` for `pt-BR`. Nothing for sources with many languages.
pub fn short(language: &str) -> Option<String> {
    let language = language.trim().to_lowercase();
    let short = language.split(['-', '_']).next().unwrap_or_default();
    (!matches!(short, "" | "all" | "other" | "multi")).then(|| short.to_owned())
}

/// The languages to choose from: those that are there.
pub fn offered<'a>(languages: impl IntoIterator<Item = &'a str>) -> BTreeSet<String> {
    languages.into_iter().filter_map(short).collect()
}

/// `chosen` is empty until the person chose something.
pub fn is_shown(language: &str, chosen: &BTreeSet<String>) -> bool {
    chosen.is_empty() || short(language).is_none_or(|language| chosen.contains(&language))
}

/// The sources of one extension to show. Somebody who installs one that only
/// has other languages wants to see it, so then all of them stay.
pub fn of_extension<'a, T>(
    sources: &'a [T],
    language: impl Fn(&T) -> &str,
    chosen: &BTreeSet<String>,
) -> Vec<&'a T> {
    let shown = |source: &&T| is_shown(language(source), chosen);
    let some: Vec<&T> = sources.iter().filter(shown).collect();
    if some.is_empty() {
        sources.iter().collect()
    } else {
        some
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_shows_chosen_languages() {
        let sources = ["en", "pt-BR", "all", "fr"];
        let chosen = offered(["PT", "", "all"]);
        assert_eq!(chosen.len(), 1);
        let shown = |sources: &[&'static str]| -> Vec<&'static str> {
            let shown = of_extension(sources, |language| language, &chosen);
            shown.into_iter().copied().collect()
        };
        assert_eq!(shown(&sources), ["pt-BR", "all"]);
        assert_eq!(shown(&["ja"]), ["ja"]);
        assert!(is_shown("ja", &BTreeSet::new()));
    }
}
