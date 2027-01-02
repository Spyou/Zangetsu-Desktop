//! Plays torrents: straight from other people's computers, or through TorBox,
//! which has many of them ready. Calls block, so make them from a background
//! thread.

pub mod choose;
pub mod rank;
pub mod stream;
pub mod template;
pub mod torbox;

#[derive(Debug)]
pub enum Error {
    /// The link isn't one for a torrent.
    Link,
    /// Nobody has it, or nobody answered in time.
    NoPeers,
    /// There is no video in it.
    NoVideo,
    /// The person stopped it.
    Stopped,
    /// The TorBox key is wrong or missing.
    Key,
    /// TorBox doesn't have this torrent ready.
    NotReady,
    Web(base::http::Error),
    Store(base::store::Error),
    File(std::io::Error),
    Other(String),
}

pub type Result<T> = std::result::Result<T, Error>;

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Link => f.write_str("This isn't a torrent link"),
            Self::NoPeers => f.write_str("Nobody is sharing this torrent right now"),
            Self::NoVideo => f.write_str("There is no video in this torrent"),
            Self::Stopped => f.write_str("Stopped"),
            Self::Key => f.write_str("TorBox didn't accept the key"),
            Self::NotReady => f.write_str("TorBox doesn't have this torrent ready"),
            Self::Web(error) => error.fmt(f),
            Self::Store(error) => error.fmt(f),
            Self::File(error) => error.fmt(f),
            Self::Other(reason) => f.write_str(reason),
        }
    }
}

impl std::error::Error for Error {}

impl From<base::http::Error> for Error {
    fn from(error: base::http::Error) -> Self {
        Self::Web(error)
    }
}

impl From<base::store::Error> for Error {
    fn from(error: base::store::Error) -> Self {
        Self::Store(error)
    }
}

impl From<std::io::Error> for Error {
    fn from(error: std::io::Error) -> Self {
        Self::File(error)
    }
}

/// A torrent, and which of its videos to play.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct Wanted {
    pub place: Place,
    /// The place of the file in the torrent, from 0.
    pub file: Option<usize>,
    pub file_name: Option<String>,
    pub season: Option<u32>,
    pub episode: Option<u32>,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Place {
    /// As 40 digits, and the trackers that know who has it.
    Hash(String, Vec<String>),
    /// The link of a `.torrent` file.
    File(String),
}

impl Default for Place {
    fn default() -> Self {
        Self::File(String::new())
    }
}

/// The 40 digits of a torrent. Some links write them in a shorter way.
pub fn hash(text: &str) -> Option<String> {
    let text = text.trim().to_lowercase();
    if text.len() == 40 && text.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Some(text);
    }
    if text.len() != 32 {
        return None;
    }
    let (mut hash, mut bits, mut held) = (String::new(), 0, 0_u32);
    for byte in text.bytes() {
        let digit = match byte {
            b'a'..=b'z' => byte - b'a',
            b'2'..=b'7' => byte - b'2' + 26,
            _ => return None,
        };
        held = held << 5 | u32::from(digit);
        bits += 5;
        if bits >= 8 {
            bits -= 8;
            hash += &format!("{:02x}", held >> bits & 0xff);
        }
    }
    Some(hash)
}

impl Wanted {
    /// Reads a magnet link, or the link of a `.torrent` file.
    pub fn read(link: &str) -> Result<Self> {
        let url = url::Url::parse(link.trim()).map_err(|_| Error::Link)?;
        if matches!(url.scheme(), "http" | "https") {
            return Ok(Self {
                place: Place::File(url.into()),
                ..Self::default()
            });
        }
        if url.scheme() != "magnet" {
            return Err(Error::Link);
        }
        let (mut found, mut trackers, mut file) = (None, Vec::<String>::new(), None);
        for (name, value) in url.query_pairs() {
            match &*name {
                "xt" => found = value.strip_prefix("urn:btih:").and_then(hash).or(found),
                "tr" if !trackers.iter().any(|one| *one == value) => {
                    trackers.push(value.into_owned())
                }
                // The first is from Aniyomi extensions, the second from Stremio.
                "index" | "so" => file = value.parse().ok().or(file),
                _ => {}
            }
        }
        Ok(Self {
            place: Place::Hash(found.ok_or(Error::Link)?, trackers),
            file,
            ..Self::default()
        })
    }

    pub fn hash(&self) -> Option<&str> {
        match &self.place {
            Place::Hash(hash, _) => Some(hash),
            Place::File(_) => None,
        }
    }

    fn magnet(&self) -> Option<String> {
        let Place::Hash(hash, trackers) = &self.place else {
            return None;
        };
        let mut magnet = format!("magnet:?xt=urn:btih:{hash}");
        for tracker in trackers {
            magnet += "&tr=";
            magnet.extend(url::form_urlencoded::byte_serialize(tracker.as_bytes()));
        }
        Some(magnet)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HASH: &str = "dd8255ecdc7ca55fb0bbf81323d87062db1f6d1c";

    #[test]
    fn reads_links() {
        let link = format!(
            "magnet:?xt=urn:btih:{}&tr=udp%3A%2F%2Fa.test%3A80&tr=udp%3A%2F%2Fa.test%3A80&index=3",
            HASH.to_uppercase()
        );
        let wanted = Wanted::read(&link).unwrap();
        assert_eq!(wanted.hash(), Some(HASH));
        assert_eq!(wanted.file, Some(3));
        let again = Wanted::read(&wanted.magnet().unwrap()).unwrap();
        assert_eq!(again.place, wanted.place);
        // The same number written with letters.
        assert_eq!(
            hash("3WBFL3G4PSSV7MF37AJSHWDQMLNR63I4").as_deref(),
            Some(HASH)
        );
        for bad in ["magnet:?dn=x", "file:///etc/passwd", "x", ""] {
            assert!(matches!(Wanted::read(bad), Err(Error::Link)), "{bad}");
        }
        let file = Wanted::read("https://a.test/x.torrent").unwrap();
        assert_eq!(file.hash(), None);
    }
}
