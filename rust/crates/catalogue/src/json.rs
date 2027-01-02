//! Small helpers to read answers, and to make titles from them.

use std::sync::LazyLock;

use base::models::{Episode, MediaDetail, MediaItem};
use regex::Regex;
use serde_json::{Value, json};

use crate::{
    Error, Result,
    ids::{SOURCE, Show},
};

/// `None` when it is empty.
pub(crate) fn text(value: &Value) -> Option<String> {
    let text = value.as_str()?.trim();
    (!text.is_empty()).then(|| text.to_owned())
}

/// Some numbers come as `3.0` or as text.
pub(crate) fn whole(value: &Value) -> Option<i64> {
    match value {
        Value::String(text) => text.trim().parse().ok(),
        value => value
            .as_i64()
            .or_else(|| value.as_f64().map(|number| number as i64)),
    }
}

pub(crate) fn each<T>(list: &Value, read: impl FnMut(&Value) -> Option<T>) -> Vec<T> {
    let list = list.as_array().into_iter().flatten();
    list.filter_map(read).collect()
}

pub(crate) fn texts(list: &Value) -> Vec<String> {
    each(list, text)
}

/// The `name` of each, as most websites give genres.
pub(crate) fn names(list: &Value) -> Vec<String> {
    each(list, |one| text(&one["name"]))
}

/// A score of 10, as one of 100.
pub(crate) fn score(value: &Value) -> Option<i64> {
    let score = value.as_f64().filter(|score| *score > 0.)?;
    Some((score * 10.).round() as i64)
}

/// `TV_SHORT` becomes "Tv short".
pub(crate) fn capital(name: &str) -> String {
    let words = name.replace('_', " ").to_lowercase();
    let mut letters = words.chars();
    letters.next().map_or_else(String::new, |first| {
        first.to_uppercase().collect::<String>() + letters.as_str()
    })
}

/// From `{year, month, day}`. What is missing becomes 1.
pub(crate) fn date(value: &Value) -> Option<String> {
    let part = |name: &str| whole(&value[name]).unwrap_or(1);
    let year = whole(&value["year"])?;
    Some(format!("{year:04}-{:02}-{:02}", part("month"), part("day")))
}

/// From `2024`, `2024-05` or `2024-05-06T…`.
pub(crate) fn day(value: &Value) -> Option<jiff::civil::Date> {
    let text = text(value)?;
    let day = text.split(['T', ' ']).next()?;
    let mut parts = day.split('-').map(str::parse::<i8>);
    let year: i16 = day.split('-').next()?.parse().ok()?;
    parts.next();
    let mut part = || parts.next().and_then(|part| part.ok()).unwrap_or(1);
    jiff::civil::Date::new(year, part(), part()).ok()
}

pub(crate) fn without_tags(html: &str) -> String {
    static BREAK: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)\s*(?:<br\s*/?>\s*)+|</p>").expect("the pattern is fixed and tested")
    });
    static TAG: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"</?[a-zA-Z][^>]*>").expect("the pattern is fixed and tested")
    });
    let text = BREAK.replace_all(html, "\n\n");
    let text = TAG.replace_all(&text, "");
    let text = [
        ("&quot;", "\""),
        ("&#039;", "'"),
        ("&lt;", "<"),
        ("&gt;", ">"),
        ("&nbsp;", " "),
        ("&amp;", "&"),
    ]
    .iter()
    .fold(text.into_owned(), |text, (code, letter)| {
        text.replace(code, letter)
    });
    text.trim().to_owned()
}

pub(crate) fn item(show: &Show, title: String) -> MediaItem {
    let mut item = MediaItem::new(SOURCE, show.kind.media(), show.url(), title);
    item.id.clone_from(&show.id);
    item
}

pub(crate) fn detail(show: &Show, title: &str) -> Result<MediaDetail> {
    serde_json::from_value(json!({
        "id": show.id, "url": show.url(), "sourceId": SOURCE, "type": show.kind.media(),
        "title": title,
    }))
    .map_err(|error| Error::Wrong(error.to_string()))
}

pub(crate) fn episode(show: &Show, number: i64, title: String) -> Episode {
    Episode {
        id: number.to_string(),
        title,
        number: Some(number as f64),
        url: show.episode_url(number),
        date: None,
        thumbnail: None,
        filler: false,
        season: None,
        description: None,
        meta_title: None,
        scanlator: None,
        rating: None,
        runtime_minutes: None,
        unavailable: None,
    }
}

/// Episodes or chapters that a catalogue only counts.
pub(crate) fn number(show: &Show, count: i64) -> Vec<Episode> {
    let word = if show.kind.is_reading() {
        "Chapter"
    } else {
        "Episode"
    };
    (1..=count.min(20_000))
        .map(|number| episode(show, number, format!("{word} {number}")))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_odd_values() {
        assert_eq!(whole(&json!("12")), Some(12));
        assert_eq!(whole(&json!(3.0)), Some(3));
        assert_eq!(text(&json!("  ")), None);
        assert_eq!(capital("TV_SHORT"), "Tv short");
        assert_eq!(
            date(&json!({ "year": 2024, "month": 5 })).unwrap(),
            "2024-05-01"
        );
        assert_eq!(date(&json!({ "year": null })), None);
        for (given, wanted) in [
            ("2024", "2024-01-01"),
            ("2024-05", "2024-05-01"),
            ("2024-05-06T01:00:00Z", "2024-05-06"),
        ] {
            assert_eq!(day(&json!(given)).unwrap().to_string(), wanted);
        }
        assert_eq!(day(&json!("soon")), None);
        let html = "One<br><br>\n<i>Two</i> &amp; 3 < 4";
        assert_eq!(without_tags(html), "One\n\nTwo & 3 < 4");
    }
}
