//! Where titles and links come from: installing sources and asking them
//! (tasks 14 and 15). The app ships none, and names none.
//! Everything here can take a while, so call it from a background thread.

use base::{http, store};

#[cfg(test)]
mod fake;
pub mod mangayomi;
pub mod nuvio;
pub mod shelf;
pub mod stremio;
pub mod zangetsu;

#[derive(Debug)]
pub enum Error {
    /// The link isn't one, or what it leads to isn't a repo or source.
    Wrong(String),
    /// It is installed already.
    Known,
    /// This profile uses the sources of the main one.
    Shared,
    NotInstalled,
    Web(http::Error),
    Script(scripts::Error),
    Engine(engines::Error),
    Store(store::Error),
    File(std::io::Error),
    Account(account::cloud::Error),
}

pub type Result<T> = std::result::Result<T, Error>;

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Wrong(reason) => f.write_str(reason),
            Self::Known => f.write_str("This is installed already"),
            Self::Shared => f.write_str("This profile uses the main profile's sources"),
            Self::NotInstalled => f.write_str("This source isn't installed"),
            Self::Web(error) => error.fmt(f),
            Self::Script(error) => error.fmt(f),
            Self::Engine(error) => error.fmt(f),
            Self::Store(error) => error.fmt(f),
            Self::File(error) => error.fmt(f),
            Self::Account(error) => error.fmt(f),
        }
    }
}

impl std::error::Error for Error {}

impl From<http::Error> for Error {
    fn from(error: http::Error) -> Self {
        Self::Web(error)
    }
}

impl From<scripts::Error> for Error {
    fn from(error: scripts::Error) -> Self {
        Self::Script(error)
    }
}

impl From<engines::Error> for Error {
    fn from(error: engines::Error) -> Self {
        Self::Engine(error)
    }
}

impl From<store::Error> for Error {
    fn from(error: store::Error) -> Self {
        Self::Store(error)
    }
}

impl From<std::io::Error> for Error {
    fn from(error: std::io::Error) -> Self {
        Self::File(error)
    }
}

/// A row of titles on the page of a source.
#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub title: String,
    pub items: Vec<base::models::MediaItem>,
    /// For reading on, when the source can do that.
    pub more: Option<String>,
}

/// An image of a chapter.
#[derive(Clone, Debug, PartialEq, serde::Deserialize)]
pub struct Page {
    pub url: String,
    pub headers: Option<base::models::Headers>,
}

/// Whether `new` is a later version than `old`, such as 1.10 and 1.9.
pub fn is_newer(new: &str, old: &str) -> bool {
    let parts = |version: &str| -> Vec<u64> {
        version
            .trim()
            .trim_start_matches(['v', 'V'])
            .split(['.', '+', '-'])
            .map(|part| part.parse().unwrap_or(0))
            .collect()
    };
    let (mut new, mut old) = (parts(new), parts(old));
    let longest = new.len().max(old.len());
    new.resize(longest, 0);
    old.resize(longest, 0);
    new > old
}

/// A link that an app may open: no files, and no password inside.
pub(crate) fn web_link(text: &str) -> Result<url::Url> {
    let wrong = || Error::Wrong("This isn't a web address".into());
    let link = url::Url::parse(text.trim()).map_err(|_| wrong())?;
    let plain = matches!(link.scheme(), "http" | "https")
        && link.host_str().is_some()
        && link.username().is_empty()
        && link.password().is_none();
    plain.then_some(link).ok_or_else(wrong)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compares_versions_by_number() {
        for (new, old) in [
            ("1.10", "1.9"),
            ("2", "1.9.9"),
            ("v1.0.1", "1.0"),
            ("1.0.0+2", "1.0.0"),
        ] {
            assert!(is_newer(new, old) && !is_newer(old, new), "{new} {old}");
        }
        assert!(!is_newer("1.0", "1.0.0"));
    }
}
