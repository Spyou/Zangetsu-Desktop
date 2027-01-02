//! The person's own way to write the links, such as
//! `{stream.resolution} {stream.size::bytes}`. The same templates as on the
//! phones, and mostly those of AIOStreams.

use std::{collections::HashMap, sync::LazyLock};

use base::settings::Settings;
use regex::Regex;

use crate::rank::{Link, regex};

pub const COMPACT_NAME: &str =
    r#"{stream.resolution::exists["{stream.resolution} "||""]}{service.shortName} Instant"#;
pub const DETAILED_DESCRIPTION: &str = "
{stream.quality}
{stream.visualTags::join(' | ')}
{stream.encode}
{stream.audioTags::join(' | ')} {stream.audioChannels::join(' | ')}
{stream.size::bytes}
{stream.releaseGroup}
{stream.indexer}
{stream.filename}";
/// A template can have another one inside. This many are enough.
const DEEPEST: usize = 32;

#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Text(String),
    Number(f64),
    Yes(bool),
    List(Vec<String>),
}

pub type Values = HashMap<&'static str, Value>;

fn text(value: Option<&Value>) -> String {
    match value {
        None => String::new(),
        Some(Value::Text(text)) => text.clone(),
        Some(Value::Number(number)) => number.to_string(),
        Some(Value::Yes(yes)) => yes.to_string(),
        Some(Value::List(list)) => {
            let list = list.iter().filter(|one| !one.trim().is_empty());
            list.map(String::as_str).collect::<Vec<_>>().join(", ")
        }
    }
}

fn number(value: Option<&Value>) -> Option<f64> {
    let number = match value {
        Some(Value::Number(number)) => Some(*number),
        value => text(value).trim().parse().ok(),
    };
    number.filter(|number: &f64| number.is_finite())
}

fn is_true(value: Option<&Value>) -> Option<bool> {
    match text(value).to_lowercase().as_str() {
        "true" => Some(true),
        "false" => Some(false),
        _ => None,
    }
}

fn exists(value: Option<&Value>) -> bool {
    match value {
        None => false,
        Some(Value::Text(text)) => !text.trim().is_empty(),
        Some(Value::List(list)) => !list.is_empty(),
        Some(_) => true,
    }
}

/// The places that aren't inside quotes, nor in parentheses if those are left
/// out too.
fn open_places(text: &str, skip_parentheses: bool) -> Vec<usize> {
    let (mut quote, mut depth) = (None, 0);
    let mut places = Vec::new();
    let mut letters = text.char_indices();
    while let Some((place, letter)) = letters.next() {
        match (quote, letter) {
            (Some(_), '\\') => drop(letters.next()),
            (Some(open), letter) if letter == open => quote = None,
            (Some(_), _) => {}
            (None, '"' | '\'') => quote = Some(letter),
            (None, '(') if skip_parentheses => depth += 1,
            (None, ')') if skip_parentheses && depth > 0 => depth -= 1,
            (None, _) if depth == 0 => places.push(place),
            (None, _) => {}
        }
    }
    places
}

fn split<'t>(text: &'t str, at: &str) -> Vec<&'t str> {
    let (mut parts, mut start) = (Vec::new(), 0);
    for place in open_places(text, true) {
        if place >= start && text[place..].starts_with(at) {
            parts.push(text[start..place].trim());
            start = place + at.len();
        }
    }
    parts.push(text[start..].trim());
    parts
}

fn without_quotes(text: &str) -> String {
    let text = text.trim();
    let inner = ['"', '\'']
        .iter()
        .find_map(|quote| text.strip_prefix(*quote)?.strip_suffix(*quote));
    let Some(inner) = inner else {
        return text.into();
    };
    let mut found = String::new();
    let mut letters = inner.chars().peekable();
    while let Some(letter) = letters.next() {
        let next = letters.peek().copied();
        match (letter, next) {
            ('\\', Some('n')) => found.push('\n'),
            ('\\', Some(next @ ('"' | '\'' | '\\'))) => found.push(next),
            _ => {
                found.push(letter);
                continue;
            }
        }
        letters.next();
    }
    found
}

fn compare(value: Option<&Value>, sign: &str, target: &str) -> bool {
    if matches!(sign, "=" | "~" | "~=") {
        let wanted = target.to_lowercase();
        let fits = |one: &str| {
            let one = one.trim().to_lowercase();
            if sign == "=" {
                one == wanted
            } else {
                one.contains(&wanted)
            }
        };
        return match value {
            Some(Value::List(list)) => list.iter().any(|one| fits(one)),
            value => fits(&text(value)),
        };
    }
    let target = target.trim().parse::<f64>().ok();
    let (Some(left), Some(right)) = (number(value), target) else {
        return false;
    };
    match sign {
        ">" => left > right,
        ">=" => left >= right,
        "<" => left < right,
        _ => left <= right,
    }
}

/// `and` binds more than `or`.
fn holds(condition: &str, values: &Values) -> bool {
    const SIGNS: [&str; 7] = ["~=", ">=", "<=", "=", "~", ">", "<"];
    let mut tokens = split(condition, "::").into_iter().peekable();
    let mut groups: Vec<Vec<bool>> = vec![Vec::new()];
    while let Some(field) = tokens.next() {
        match field {
            "or" => {
                groups.push(Vec::new());
                continue;
            }
            "" | "and" => continue,
            _ => {}
        }
        let value = values.get(field);
        let mut result = None;
        while let Some(check) = tokens.peek() {
            let sign = SIGNS.iter().find(|sign| check.starts_with(**sign));
            result = match (*check, sign) {
                (check, Some(sign)) => {
                    Some(compare(value, sign, &without_quotes(&check[sign.len()..])))
                }
                ("exists", _) => Some(exists(value)),
                ("istrue", _) => Some(result.unwrap_or(is_true(value) == Some(true))),
                ("isfalse", _) => {
                    Some(result.map_or(is_true(value) == Some(false), |result: bool| !result))
                }
                ("", _) => result,
                _ => break,
            };
            tokens.next();
        }
        let by_itself = || match value {
            Some(Value::Number(number)) => *number != 0.,
            value => is_true(value).unwrap_or_else(|| exists(value)),
        };
        if let Some(group) = groups.last_mut() {
            group.push(result.unwrap_or_else(by_itself));
        }
    }
    groups
        .iter()
        .any(|group| !group.is_empty() && group.iter().all(|holds| *holds))
}

fn bytes(size: f64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let (mut size, mut unit) = (size, 0);
    while size.abs() >= 1024. && unit < UNITS.len() - 1 {
        size /= 1024.;
        unit += 1;
    }
    let size = if unit == 0 || size.abs() >= 10. {
        size.trunc()
    } else {
        (size * 10.).round() / 10.
    };
    format!("{size} {}", UNITS[unit])
}

fn change(value: Option<Value>, how: &str) -> Option<Value> {
    let now = || text(value.as_ref());
    let new = match how {
        "title" => {
            let mut start = true;
            let text = now().to_lowercase();
            let letters = text.chars().flat_map(|letter| {
                let upper = start && !letter.is_whitespace();
                start = letter.is_whitespace();
                if upper {
                    letter.to_uppercase().collect::<Vec<_>>()
                } else {
                    vec![letter]
                }
            });
            letters.collect()
        }
        "lower" => now().to_lowercase(),
        "upper" => now().to_uppercase(),
        "bytes" => number(value.as_ref()).map(bytes).unwrap_or_default(),
        "time" => match number(value.as_ref()).map(|seconds| seconds as i64) {
            Some(time) if time >= 3600 => format!("{}h {}m", time / 3600, time % 3600 / 60),
            Some(time) if time >= 60 => format!("{}m {}s", time / 60, time % 60),
            Some(time) if time >= 0 => format!("{time}s"),
            _ => String::new(),
        },
        _ => {
            let inside = |name: &str| how.strip_prefix(name)?.strip_suffix(')');
            if let (Some(between), Some(Value::List(list))) = (inside("join("), &value) {
                let between = if between.is_empty() {
                    ", ".into()
                } else {
                    without_quotes(split(between, ",")[0])
                };
                let list = list.iter().filter(|one| !one.trim().is_empty());
                list.map(String::as_str).collect::<Vec<_>>().join(&between)
            } else if let Some([from, to]) =
                inside("replace(").map(|both| split(both, ",")).as_deref()
            {
                let from = without_quotes(from);
                if from.is_empty() {
                    return value;
                }
                now().replace(&from, &without_quotes(to))
            } else {
                return value;
            }
        }
    };
    Some(Value::Text(new))
}

/// What can't be read stays as it is, so that the person sees the mistake.
pub fn render(template: &str, values: &Values) -> String {
    inner(template, values, 0)
}

fn inner(template: &str, values: &Values, depth: usize) -> String {
    if depth >= DEEPEST {
        return template.into();
    }
    let (mut out, mut rest) = (String::new(), template);
    while let Some(start) = rest.find('{') {
        out += &rest[..start];
        let after = &rest[start + 1..];
        let end = open_places(after, false)
            .into_iter()
            .find(|place| after[*place..].starts_with(['{', '}']));
        let Some(end) = end.filter(|end| after[*end..].starts_with('}')) else {
            return out + &rest[start..];
        };
        let expression = &after[..end];
        let branch = open_places(expression, true)
            .into_iter()
            .find(|place| expression[*place..].starts_with('['));
        let choices = branch.and_then(|branch| {
            let choices = expression.trim_end()[branch + 1..].strip_suffix(']')?;
            Some((&expression[..branch], choices))
        });
        if let Some((condition, choices)) = choices {
            let place = usize::from(!holds(condition, values));
            if let Some(choice) = split(choices, "||").get(place) {
                out += &inner(&without_quotes(choice), values, depth + 1);
            }
        } else {
            let mut parts = split(expression, "::").into_iter();
            let value = parts.next().and_then(|name| values.get(name).cloned());
            out += &text(parts.fold(value, change).as_ref());
        }
        rest = &after[end + 1..];
    }
    out + rest
}

type Table = Vec<(&'static str, Regex)>;

struct Words {
    resolutions: Table,
    qualities: Table,
    visual: Table,
    encodes: Table,
    audio: Table,
    channels: Table,
    languages: Table,
    title_end: Regex,
    year: Regex,
    size: Regex,
    group_end: Regex,
    group: Regex,
    indexer: Regex,
    language: Regex,
    ending: Regex,
}

static WORDS: LazyLock<Words> = LazyLock::new(|| {
    let table = |rows: &[(&'static str, &str)]| -> Table {
        let rows = rows.iter();
        rows.map(|(name, words)| (*name, regex(&format!("(?i){words}"))))
            .collect()
    };
    let languages = [
        "English",
        "Japanese",
        "Spanish",
        "French",
        "German",
        "Italian",
        "Portuguese",
        "Arabic",
        "Hindi",
        "Chinese",
        "Korean",
        "Turkish",
        "Indonesian",
        "Russian",
    ];
    Words {
        resolutions: table(&[
            ("2160p", r"\b(?:2160p|4k)\b"),
            ("1080p", r"\b1080p\b"),
            ("720p", r"\b720p\b"),
        ]),
        qualities: table(&[
            ("BluRay REMUX", r"\bremux\b"),
            ("WEB-DL", r"\bweb[ .-]*dl\b"),
            ("BluRay", r"\b(?:blu[ .-]*ray|bdrip)\b"),
            ("WEBRip", r"\bweb[ .-]*rip\b"),
        ]),
        visual: table(&[
            ("DV", r"\b(?:dv|dovi|dolby[ .-]*vision)\b"),
            ("HDR10+", r"\bhdr10(?:\+|[ .-]*plus\b)"),
            ("HDR", r"\bhdr(?:10)?(?:[^a-z0-9+]|$)"),
            ("10bit", r"\b(?:10[ .-]*bit|hi10p)\b"),
        ]),
        encodes: table(&[
            ("HEVC", r"\b(?:hevc|[xh][ .-]?265)\b"),
            ("AVC", r"\b(?:avc|[xh][ .-]?264)\b"),
            ("AV1", r"\bav1\b"),
        ]),
        audio: table(&[
            ("Atmos", r"\batmos\b"),
            ("TrueHD", r"\btrue[ .-]*hd\b"),
            ("DTS-HD MA", r"\bdts[ .-]*hd[ .-]*ma\b"),
            ("DDP", r"\b(?:ddp|dd\+|e[ .-]*ac[ .-]*3)"),
            ("AAC", r"\baac(?:2\.0)?\b"),
            ("FLAC", r"\bflac\b"),
        ]),
        channels: table(&[
            ("7.1", r"(?:^|\D)7[ .]1(?:\D|$)"),
            ("5.1", r"(?:^|\D)5[ .]1(?:\D|$)"),
            ("2.0", r"(?:^|\D)2[ .]0(?:\D|$)"),
        ]),
        languages: languages
            .into_iter()
            .map(|name| (name, regex(&format!(r"(?i)\b{name}\b"))))
            .collect(),
        title_end: regex(
            r"(?i)(?:[ ._-]+|\s*\()(?:19\d{2}|20\d{2}|s\d{2}e\d{2}|2160p|4k|1080p|720p)\b",
        ),
        year: regex(r"\b(?:19|20)\d{2}\b"),
        size: regex(r"(?i)\b(\d+(?:[.,]\d+)?)\s*(tib|tb|gib|gb|mib|mb|kib|kb)\b"),
        group_end: regex(r"(?i)-([a-z0-9][a-z0-9._]*)$"),
        group: regex(r"(?im)^\s*(?:release group|group)\s*:\s*(.+)$"),
        indexer: regex(r"(?im)^\s*(?:indexer|tracker)\s*:\s*(.+)$"),
        language: regex(r"(?im)^\s*(?:audio languages?|languages?)\s*:\s*(.+)$"),
        ending: regex(r"(?i)\.(mkv|mp4|m4v|webm|mov|avi|ts|m2ts)$"),
    }
});

/// What a template can use of a link.
pub fn values(link: &Link<'_>, addon: &str) -> Values {
    let words = &*WORDS;
    let (name, description) = (link.name.trim(), link.description.trim());
    let release = link
        .file_name
        .map(|name| name.trim().rsplit(['/', '\\']).next().unwrap_or(name));
    let stem = release.map(|release| words.ending.replace(release, "").into_owned());
    let facts = [stem.as_deref().unwrap_or_default(), name, description]
        .join("\n")
        .replace('_', " ");
    let tags = |table: &Table| -> Vec<String> {
        let found = table.iter().filter(|(_, words)| words.is_match(&facts));
        found.map(|(name, _)| (*name).to_owned()).collect()
    };
    let first = |table: &Table| tags(table).into_iter().next().map(Value::Text);
    let line = |words: &Regex| {
        let found = words.captures(description)?;
        Some(found[1].trim().to_owned())
    };
    let title = stem.as_deref().map(|stem| {
        let end = words
            .title_end
            .find(stem)
            .map_or(stem.len(), |end| end.start());
        let words = stem[..end]
            .split(['.', '_'])
            .filter(|word| !word.is_empty());
        words.collect::<Vec<_>>().join(" ").trim().to_owned()
    });
    let title = title.filter(|title| !title.is_empty());
    let size = link.size.filter(|size| *size > 0).map(|size| size as f64);
    let size = size.or_else(|| {
        let found = words.size.captures(&facts)?;
        let amount: f64 = found[1].replace(',', ".").parse().ok()?;
        let power = match found[2].to_lowercase().chars().next() {
            Some('t') => 4,
            Some('g') => 3,
            Some('m') => 2,
            _ => 1,
        };
        Some((amount * 1024_f64.powi(power)).round())
    });
    let mut languages: Vec<String> = line(&words.language)
        .iter()
        .flat_map(|line| line.split([',', '/', '|']))
        .map(|name| name.trim().to_owned())
        .filter(|name| !name.is_empty())
        .collect();
    for language in tags(&words.languages) {
        if !languages.contains(&language) {
            languages.push(language);
        }
    }
    let group = line(&words.group).or_else(|| {
        let found = words.group_end.captures(stem.as_deref()?)?;
        Some(found[1].to_owned())
    });
    let year = words.year.find(stem.as_deref().unwrap_or(&facts));
    let year = year.and_then(|year| year.as_str().parse().ok());
    let all = [
        (
            "stream.title",
            Some(Value::Text(title.unwrap_or_else(|| name.to_owned()))),
        ),
        ("stream.year", year.map(Value::Number)),
        ("stream.resolution", first(&words.resolutions)),
        ("stream.quality", first(&words.qualities)),
        ("stream.visualTags", Some(Value::List(tags(&words.visual)))),
        ("stream.encode", first(&words.encodes)),
        ("stream.audioTags", Some(Value::List(tags(&words.audio)))),
        (
            "stream.audioChannels",
            Some(Value::List(tags(&words.channels))),
        ),
        ("stream.languages", Some(Value::List(languages))),
        ("stream.size", size.map(Value::Number)),
        ("stream.releaseGroup", group.map(Value::Text)),
        ("stream.indexer", line(&words.indexer).map(Value::Text)),
        (
            "stream.filename",
            release.map(|release| Value::Text(release.into())),
        ),
        (
            "stream.type",
            Some(Value::Text(
                if link.is_ready { "Debrid" } else { "p2p" }.into(),
            )),
        ),
        ("service.cached", Some(Value::Yes(link.is_ready))),
        ("service.shortName", Some(Value::Text("TB".into()))),
        ("service.name", Some(Value::Text("TorBox".into()))),
        ("addon.name", Some(Value::Text(addon.into()))),
    ];
    all.into_iter()
        .filter_map(|(name, value)| Some((name, value?)))
        .collect()
}

/// An example for the settings page.
pub fn example() -> Values {
    values(
        &Link {
            name: "Example",
            description: "English\nIndexer: Example Indexer\nAtmos TrueHD 7.1",
            file_name: Some(
                "Example.Film.2024.2160p.BluRay.REMUX.DV.HDR10+.10bit.HEVC-EXAMPLE.mkv",
            ),
            size: Some(64 << 30),
            is_ready: true,
        },
        "Example Addon",
    )
}

/// Both templates of the person. An empty one changes nothing.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Templates {
    pub name: String,
    pub description: String,
}

impl Templates {
    pub fn load(settings: &Settings<'_>) -> Self {
        let read = |name: &str| settings.get(&format!("torbox_prefs.{name}"));
        Self {
            name: read("streamNameTemplate").unwrap_or_default(),
            description: read("streamDescriptionTemplate").unwrap_or_default(),
        }
    }

    pub fn save(&self, settings: &Settings<'_>) -> Result<(), base::store::Error> {
        settings.set("torbox_prefs.streamNameTemplate", &self.name)?;
        settings.set("torbox_prefs.streamDescriptionTemplate", &self.description)
    }

    /// The new name and description. `None` where the addon's own one stays.
    pub fn write(&self, values: &Values) -> (Option<String>, Option<String>) {
        let name = render(&self.name, values);
        let name = name.split_whitespace().collect::<Vec<_>>().join(" ");
        let description = render(&self.description, values);
        let lines = description.lines().map(str::trim);
        let lines: Vec<_> = lines.filter(|line| !line.is_empty()).collect();
        let filled = |text: String| (!text.is_empty()).then_some(text);
        (filled(name), filled(lines.join("\n")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The tests of the mobile app, so that a template gives the same there.
    #[test]
    fn writes_the_same_as_the_phones() {
        let text = |text: &str| Value::Text(text.into());
        let values = Values::from([
            ("stream.title", text("a mIXED title")),
            ("stream.size", Value::Number(1_610_612_736.)),
            ("stream.year", Value::Number(2024.)),
            ("stream.resolution", text("2160p")),
            (
                "stream.visualTags",
                Value::List(["DV", "HDR10+", ""].map(str::to_owned).into()),
            ),
            ("stream.duration", Value::Number(3720.)),
            ("service.cached", Value::Yes(true)),
            ("service.name", text("TorBox")),
            ("addon.name", text("")),
        ]);
        for (template, written) in [
            ("{stream.title}", "a mIXED title"),
            (r#"{addon.name::exists["exists"||"missing"]}"#, "missing"),
            (
                r#"{service.cached::istrue["{stream.year::>=2024['{stream.resolution}'||'old']}"||"miss"]}"#,
                "2160p",
            ),
            (r#"{service.cached::isfalse["miss"||"hit"]}"#, "hit"),
            (r#"{stream.title::exists::isfalse["no"||"yes"]}"#, "yes"),
            (
                r#"{service.name::=torbox::and::stream.year::>2020["yes"||"no"]}"#,
                "yes",
            ),
            (
                r#"{service.cached::istrue::or::stream.year::<2000::and::addon.name::exists["yes"||"no"]}"#,
                "yes",
            ),
            (r#"{stream.visualTags::~=hdr10["yes"||"no"]}"#, "yes"),
            (
                r#"{stream.title::~MIXED::and::stream.year::<=2024["yes"||"no"]}"#,
                "yes",
            ),
            (
                r#"{stream.year::>2030::or::addon.name::exists["yes"||"no"]}"#,
                "no",
            ),
            ("{stream.title::title}", "A Mixed Title"),
            ("{stream.title::upper::lower}", "a mixed title"),
            (
                "{stream.title::lower::replace('mixed', 'new, improved')::upper}",
                "A NEW, IMPROVED TITLE",
            ),
            ("{stream.visualTags::join(' | ')}", "DV | HDR10+"),
            ("{stream.visualTags::join('::')}", "DV::HDR10+"),
            ("{stream.size::bytes}", "1.5 GB"),
            ("{stream.duration::time}", "1h 2m"),
            (
                "Good {stream.year} {stream.title",
                "Good 2024 {stream.title",
            ),
            (
                r#"{stream.year::exists["unclosed]}"#,
                r#"{stream.year::exists["unclosed]}"#,
            ),
            ("{stream.title::replace('x')}", "a mIXED title"),
            ("{bogus::bytes}", ""),
            ("é{stream.year}é", "é2024é"),
        ] {
            assert_eq!(render(template, &values), written, "{template}");
        }
    }

    #[test]
    fn reads_what_a_link_says() {
        let link = Link {
            name: "Original name",
            description: "English audio\nIndexer: Fixture Indexer",
            file_name: Some(
                "Folder/Example.Film.2024.2160p.BluRay.REMUX.DV.HDR10+.10bit.HEVC.Atmos.TrueHD.7.1-TEAM.mkv",
            ),
            size: Some(2_147_483_648),
            is_ready: true,
        };
        let found = values(&link, "Fixture");
        assert_eq!(found["stream.title"], Value::Text("Example Film".into()));
        assert_eq!(
            found["stream.languages"],
            Value::List(vec!["English".into()])
        );
        let templates = Templates {
            name: COMPACT_NAME.into(),
            description: DETAILED_DESCRIPTION.into(),
        };
        let (name, description) = templates.write(&found);
        assert_eq!(name.as_deref(), Some("2160p TB Instant"));
        assert_eq!(
            description.unwrap().lines().collect::<Vec<_>>(),
            [
                "BluRay REMUX",
                "DV | HDR10+ | 10bit",
                "HEVC",
                "Atmos | TrueHD 7.1",
                "2 GB",
                "TEAM",
                "Fixture Indexer",
                "Example.Film.2024.2160p.BluRay.REMUX.DV.HDR10+.10bit.HEVC.Atmos.TrueHD.7.1-TEAM.mkv",
            ]
        );
        assert_eq!(Templates::default().write(&example()), (None, None));
        let tags = |name| values(&Link { name, ..link }, "")["stream.audioTags"].clone();
        let none = Link {
            file_name: None,
            ..link
        };
        let hdr = values(
            &Link {
                name: "x HDR10 DD+ 5.1",
                ..none
            },
            "",
        );
        assert_eq!(hdr["stream.visualTags"], Value::List(vec!["HDR".into()]));
        assert_eq!(hdr["stream.audioTags"], Value::List(vec!["DDP".into()]));
        assert_eq!(
            tags("x"),
            Value::List(vec!["Atmos".into(), "TrueHD".into()])
        );
    }
}
