//! Which episode of a source is which one of the catalogue. Sources add recaps
//! and leave episodes out, so counting places alone goes wrong.

use std::{collections::HashSet, sync::LazyLock};

use base::models::{Episode, MediaDetail};
use regex::Regex;

use crate::ids::Show;

fn pattern(text: &str) -> Regex {
    Regex::new(text).expect("the pattern is fixed and tested")
}

/// The number in a title such as "S2 - Ep. 5.5 [1080p]".
pub fn number_in(title: &str) -> Option<f64> {
    static NOISE: LazyLock<Regex> = LazyLock::new(|| {
        pattern(
            r"(?i)\[[^\]]*\]|\([^)]*\)|\b[0-9]+\s*p\b|\bv[0-9]+\b|\b(?:season\s*[0-9]+|s[0-9]+)|\bhi10p?\b",
        )
    });
    static MARKED: LazyLock<Regex> = LazyLock::new(|| {
        pattern(r"(?i)(?:\bepisode|\bep|\be|\bchapter|\bch)\s*\.?\s*([0-9]+(?:\.[0-9]+)?)")
    });
    static BARE: LazyLock<Regex> = LazyLock::new(|| pattern(r"[0-9]+(?:\.[0-9]+)?"));
    let text = NOISE.replace_all(title, " ");
    // "S2E5" lost its season, and what is left begins with the E.
    if let Some(found) = MARKED.captures(&text) {
        return found[1].parse().ok();
    }
    BARE.find(&text)?.as_str().parse().ok()
}

fn number_of(episode: &Episode) -> Option<f64> {
    episode
        .number
        .filter(|number| *number >= 0.)
        .or_else(|| number_in(&episode.title))
}

fn whole(number: f64) -> Option<i64> {
    (number.fract() == 0. && number.abs() < 1e9).then_some(number as i64)
}

/// The place in `source` of every episode from 1 on, or `None` for those it
/// doesn't have. `seasons` are those the catalogue counts through.
pub fn line_up(source: &[Episode], seasons: &[(i64, i64)]) -> Vec<Option<usize>> {
    by_season(source, seasons)
        .or_else(|| by_number(source))
        .unwrap_or_else(|| (0..source.len()).map(Some).collect())
}

/// When both say the season, and the source begins each at 1.
fn by_season(source: &[Episode], seasons: &[(i64, i64)]) -> Option<Vec<Option<usize>>> {
    if source.is_empty() || seasons.is_empty() {
        return None;
    }
    let places: Vec<(i64, i64)> = source
        .iter()
        .map(|one| Some((one.season?, number_of(one).and_then(whole)?)))
        .collect::<Option<_>>()?;
    let unique: HashSet<&(i64, i64)> = places.iter().collect();
    if unique.len() < places.len() {
        return None;
    }
    for season in places.iter().map(|(season, _)| *season) {
        let of_season = places.iter().filter(|(other, _)| *other == season);
        let first = of_season.map(|(_, number)| *number).min();
        // Those that count on through the seasons would all be missing.
        if season > 1 && first.is_some_and(|first| first > 1) {
            return None;
        }
    }
    let mut line: Vec<Option<usize>> = Vec::new();
    for (season, count) in seasons {
        for number in 1..=*count {
            line.push(places.iter().position(|place| *place == (*season, number)));
        }
    }
    line.iter().any(Option::is_some).then_some(line)
}

/// When all have whole numbers that only go up and begin at the start.
fn by_number(source: &[Episode]) -> Option<Vec<Option<usize>>> {
    let numbers: Vec<i64> = source
        .iter()
        .map(|one| number_of(one).and_then(whole))
        .collect::<Option<_>>()?;
    let goes_up = numbers.windows(2).all(|pair| pair[0] < pair[1]);
    let first = *numbers.first()?;
    if numbers.len() < 2 || !goes_up || first > 1 {
        return None;
    }
    // "Episode 2024" is a year, not a number.
    let last = usize::try_from(*numbers.last()?).ok()?;
    if last > source.len() * 3 + 50 {
        return None;
    }
    let mut line = vec![None; last];
    for (place, number) in numbers.into_iter().enumerate() {
        if let Ok(number) = usize::try_from(number - 1) {
            line[number] = Some(place);
        }
    }
    Some(line)
}

/// The place in `source` of one episode of the catalogue.
pub fn find(source: &[Episode], seasons: &[(i64, i64)], number: i64) -> Option<usize> {
    let place = usize::try_from(number - 1).ok()?;
    line_up(source, seasons).get(place).copied().flatten()
}

/// Puts the episodes of a source into the page of a title. Those it doesn't
/// have stay, and say why.
pub fn merge(
    detail: &mut MediaDetail,
    show: &Show,
    source: Vec<Episode>,
    seasons: &[(i64, i64)],
    name: &str,
) {
    if source.is_empty() {
        return;
    }
    let line = line_up(&source, seasons);
    let mut old = std::mem::take(&mut detail.episodes).into_iter();
    let mut source: Vec<Option<Episode>> = source.into_iter().map(Some).collect();
    let count = line.len().max(old.len());
    for (place, number) in (1..).enumerate().take(count) {
        let of_catalogue = old.next();
        let found = line.get(place).copied().flatten();
        let found = found.and_then(|found| source.get_mut(found)?.take());
        let episode = match (found, of_catalogue) {
            (Some(found), of_catalogue) => Episode {
                id: number.to_string(),
                number: Some(number as f64),
                url: show.episode_url(number),
                season: of_catalogue.and_then(|one| one.season).or(found.season),
                ..found
            },
            (None, Some(missing)) => Episode {
                unavailable: Some(why_missing(detail, number, name)),
                ..missing
            },
            (None, None) => continue,
        };
        detail.episodes.push(episode);
    }
}

fn why_missing(detail: &MediaDetail, number: i64, name: &str) -> String {
    match detail.next_episode {
        Some(next) if number == next => match &detail.airing_at {
            Some(at) => format!("Airs {}", short_date(at)),
            None => "Not out yet".into(),
        },
        Some(next) if number > next => "Not out yet".into(),
        _ => format!("Not on {name}"),
    }
}

fn short_date(at: &str) -> String {
    let here = jiff::tz::TimeZone::system();
    let day = match at.parse::<jiff::Timestamp>() {
        Ok(at) => Some(at.to_zoned_datetime(here).date()),
        Err(_) => at.parse().ok(),
    };
    day.map_or_else(|| at.to_owned(), |day| day.strftime("%-d %b").to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        ids::Kind,
        json::{detail, episode, number},
    };

    fn show() -> Show {
        Show::new(Kind::Anime, "mal:1")
    }

    fn list(numbers: &[f64]) -> Vec<Episode> {
        let make = |number: &f64| Episode {
            number: Some(*number),
            ..episode(&show(), 1, format!("Name {number}"))
        };
        numbers.iter().map(make).collect()
    }

    fn places(line: &[Option<usize>]) -> Vec<i64> {
        let place = |place: &Option<usize>| place.map_or(-1, |place| place as i64);
        line.iter().map(place).collect()
    }

    #[test]
    fn reads_numbers_in_titles() {
        for (title, number) in [
            ("Episode 5", Some(5.)),
            ("Ep. 5 [1080p]", Some(5.)),
            ("Bleach - 5 (v2)", Some(5.)),
            ("Episode 5.5 - Recap", Some(5.5)),
            ("S2 - Episode 3", Some(3.)),
            ("S2E3", Some(3.)),
            ("Season 2 1080p", None),
            ("The end", None),
        ] {
            assert_eq!(number_in(title), number, "{title}");
        }
    }

    #[test]
    fn finds_episodes_by_their_number() {
        // One is missing.
        let line = line_up(&list(&[1., 2., 4.]), &[]);
        assert_eq!(places(&line), [0, 1, -1, 2]);
        // A beginning that the catalogue doesn't count.
        assert_eq!(places(&line_up(&list(&[0., 1., 2.]), &[])), [1, 2]);
        // A second season that counts on, and a recap: only places help.
        assert_eq!(places(&line_up(&list(&[13., 14.]), &[])), [0, 1]);
        assert_eq!(places(&line_up(&list(&[1., 1.5, 2.]), &[])), [0, 1, 2]);
        assert_eq!(
            places(&line_up(&list(&[1., 2., 1., 2.]), &[])),
            [0, 1, 2, 3]
        );
        assert_eq!(find(&list(&[1., 2., 4.]), &[], 4), Some(2));
        assert_eq!(find(&list(&[1., 2., 4.]), &[], 9), None);
        assert_eq!(find(&[], &[], 1), None);
    }

    #[test]
    fn finds_episodes_by_their_season() {
        let seasons = [(1, 2), (2, 2)];
        let list = |places: &[(i64, f64)]| -> Vec<Episode> {
            let make = |(season, number): &(i64, f64)| Episode {
                season: Some(*season),
                ..list(&[*number]).remove(0)
            };
            places.iter().map(make).collect()
        };
        let line = line_up(&list(&[(1, 1.), (2, 1.), (2, 2.)]), &seasons);
        assert_eq!(places(&line), [0, -1, 1, 2]);
        let on = list(&[(1, 1.), (1, 2.), (2, 3.), (2, 4.)]);
        assert_eq!(places(&line_up(&on, &seasons)), [0, 1, 2, 3]);
    }

    #[test]
    fn a_page_shows_what_a_source_lacks() {
        let mut page = detail(&show(), "A").unwrap();
        page.episodes = number(&show(), 5);
        page.next_episode = Some(5);
        page.airing_at = Some("2027-02-03".into());
        merge(&mut page, &show(), list(&[1., 3., 6.]), &[], "S");
        let why: Vec<_> = page
            .episodes
            .iter()
            .map(|one| one.unavailable.clone().unwrap_or_default())
            .collect();
        assert_eq!(why, ["", "Not on S", "", "Not on S", "Airs 3 Feb", ""]);
        assert_eq!(page.episodes[2].title, "Name 3");
        assert_eq!(page.episodes[5].url, "zm://anime/mal:1/ep/6");
        let before = page.clone();
        merge(&mut page, &show(), Vec::new(), &[], "S");
        assert_eq!(page, before);
    }
}
