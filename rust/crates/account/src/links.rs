//! Links to a title: `https://zangetsu.online/open/…` for sharing, and
//! `zangetsu://open?…`, which that page opens in the app.

use base::models::{MediaItem, MediaType};
use url::Url;

const SITE: &str = "https://zangetsu.online/open/";
pub const SCHEME: &str = "zangetsu";

/// A file on this PC: useless to others, and it can hold the person's name.
fn is_private(path: &str) -> bool {
    let path = path.trim_start();
    let bytes = path.as_bytes();
    let drive = bytes.len() > 2
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && matches!(bytes[2], b'\\' | b'/');
    drive
        || path.starts_with("\\\\")
        // Other paths may be a source's own addresses, such as "/anime/1".
        || path.starts_with("/home/")
        || path.starts_with("/Users/")
        || path
            .get(..5)
            .is_some_and(|start| start.eq_ignore_ascii_case("file:"))
}

/// `None` when the title is only on this PC.
pub fn share(item: &MediaItem) -> Option<String> {
    if item.source_id.is_empty() || item.url.is_empty() || is_private(&item.url) {
        return None;
    }
    let movie = item.kind == MediaType::Movie;
    let mut parts = vec![
        ("s", item.source_id.as_str()),
        ("u", &item.url),
        ("t", &item.title),
        ("y", if movie { "m" } else { "a" }),
    ];
    if let Some(cover) = item.cover.as_deref()
        && !cover.is_empty()
        && !is_private(cover)
    {
        parts.push(("c", cover));
    }
    if let Some(from) = item.saved_from.as_deref().filter(|from| !from.is_empty()) {
        parts.push(("p", from));
    }
    Url::parse_with_params(SITE, parts).ok().map(String::from)
}

/// `zangetsu://open?…`. Anyone can make such a link, so the app only ever
/// opens the page of a title, and never plays or installs because of one.
pub fn parse(link: &str) -> Option<MediaItem> {
    let link = Url::parse(link).ok()?;
    if link.scheme() != SCHEME || link.host_str() != Some("open") {
        return None;
    }
    let part = |name: &str| {
        link.query_pairs()
            .find(|(key, value)| key == name && !value.is_empty())
            .map(|(_, value)| value.into_owned())
    };
    let url = part("u").filter(|url| !is_private(url))?;
    let kind = if part("y").as_deref() == Some("m") {
        MediaType::Movie
    } else {
        MediaType::Anime
    };
    Some(MediaItem {
        cover: part("c").filter(|cover| !is_private(cover)),
        saved_from: part("p"),
        ..MediaItem::new(part("s")?, kind, url, part("t").unwrap_or_default())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(url: &str, cover: Option<&str>) -> MediaItem {
        MediaItem {
            cover: cover.map(str::to_owned),
            ..MediaItem::new("stremio:a b", MediaType::Movie, url, "Bleach & co. — 1/2?")
        }
    }

    #[test]
    fn a_shared_title_comes_back_the_same() {
        let item = item("https://a.b/x?y=1&z=ü", Some("https://a.b/c.jpg"));
        let link = share(&item).unwrap();
        assert!(link.starts_with(SITE));
        let link = link.replace(SITE, "zangetsu://open");
        assert_eq!(parse(&link).unwrap(), item);
    }

    #[test]
    fn never_shares_a_path_of_this_pc() {
        for path in [
            "C:\\Users\\me\\a.mkv",
            "file:///home/me/a.mkv",
            "\\\\nas\\a.mkv",
            "/home/me/a",
        ] {
            assert_eq!(share(&item(path, None)), None, "{path}");
            let link = share(&item("https://a.b", Some(path))).unwrap();
            assert!(!link.contains("&c="), "{link}");
        }
    }

    #[test]
    fn other_links_are_ignored() {
        for link in [
            "https://open?s=a&u=b",
            "zangetsu://callback?s=a&u=b",
            "zangetsu://open?s=a",
            "zangetsu://open?u=b",
            "zangetsu://open?s=a&u=file:///etc/passwd",
            "x",
        ] {
            assert_eq!(parse(link), None, "{link}");
        }
    }
}
