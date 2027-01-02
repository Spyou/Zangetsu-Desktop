//! What to play, taken from the command line.
//!
//! This is only for testing video (tasks 5 and 6). Task 19 builds the real player.

use std::{path::PathBuf, time::Duration};

use media_core::source::{ClearKey, Media, MediaCandidate, Source, StreamOptions};

pub const USAGE: &str = "\
Usage: zangetsu-rust [options] [file or link]

  --key KID:KEY          ClearKey pair, as hex or base64url. Repeat for more keys.
  --header 'Name: value' Extra request header. Repeat for more.
  --referer LINK         Referer for the request.
  --minutes MINUTES      Play the video again and again for this long, then quit.

  --poster-test [SECONDS]  Scroll through 1,000 posters, print the speed, and quit.";

/// Links that open a title in the app.
const LINK: &str = "zangetsu://";

pub struct Open {
    pub title: String,
    pub source: Source,
    /// For long tests: start over at the end until this much time has passed.
    pub repeat_for: Option<Duration>,
}

pub enum Request {
    Nothing,
    Video(Box<Open>),
    PosterTest(Duration),
    /// `zangetsu://…`, from a web page.
    Link(String),
}

pub fn parse(args: impl IntoIterator<Item = String>) -> Result<Request, String> {
    let mut args = args.into_iter();
    let mut stream = StreamOptions {
        styled_subtitles: true,
        ..Default::default()
    };
    let mut referer = String::new();
    let mut target = None;
    let mut repeat_for = None;
    while let Some(arg) = args.next() {
        if arg.starts_with(LINK) {
            // Anyone can make such a link, so it never comes with options.
            return Ok(Request::Link(arg));
        }
        let mut value = || args.next().ok_or(format!("{arg} needs a value"));
        match arg.as_str() {
            "--key" => {
                let value = value()?;
                let (kid, key) = value.split_once(':').ok_or("--key needs KID:KEY")?;
                let key = ClearKey::new(kid, key).ok_or("--key has a wrong KID or KEY")?;
                stream.clear_keys.push(key);
            }
            "--header" => {
                let value = value()?;
                let (name, value) = value
                    .split_once(':')
                    .ok_or("--header needs 'Name: value'")?;
                stream
                    .headers
                    .push((name.trim().into(), value.trim().into()));
            }
            "--referer" => referer = value()?,
            "--minutes" => {
                let minutes: u64 = value()?
                    .parse()
                    .map_err(|_| "--minutes needs a whole number")?;
                repeat_for = Some(Duration::from_secs(minutes * 60));
            }
            "--poster-test" => {
                let seconds = args.next().map_or(Ok(30), |seconds| seconds.parse());
                let seconds = seconds.map_err(|_| "--poster-test needs whole seconds")?;
                return Ok(Request::PosterTest(Duration::from_secs(seconds)));
            }
            option if option.starts_with("--") => return Err(format!("Unknown option {option}")),
            _ if target.is_some() => return Err("Only one file or link can be opened".into()),
            _ => target = Some(arg),
        }
    }
    Ok(target.map_or(Request::Nothing, |target| {
        Request::Video(Box::new(Open {
            title: target.clone(),
            source: source(target, referer, stream),
            repeat_for,
        }))
    }))
}

fn source(target: String, referer: String, stream: StreamOptions) -> Source {
    let online = target.contains("://");
    // A plain local file goes through the same path as a link, so that keys and
    // styled subtitles work for it too.
    let url = if online {
        target
    } else {
        std::path::absolute(PathBuf::from(&target))
            .map(|path| path.to_string_lossy().into_owned())
            .unwrap_or(target)
    };
    Source::Online(Media {
        audio_key: None,
        volume: None,
        candidates: vec![MediaCandidate { url, audio: None }],
        referer,
        stream,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse_words(words: &[&str]) -> Result<Request, String> {
        parse(words.iter().map(|word| word.to_string()))
    }

    #[test]
    fn reads_a_link_with_keys_and_headers() {
        let [a, b] = ["a", "b"].map(|digit| digit.repeat(32));
        let key = format!("{a}:{b}");
        let Ok(Request::Video(open)) = parse_words(&[
            "--key",
            &key,
            "--header",
            "Origin: https://x",
            "https://x/a.mpd",
        ]) else {
            panic!("expected a video")
        };
        let Source::Online(media) = open.source else {
            panic!("expected a link")
        };
        assert_eq!(media.candidates[0].url, "https://x/a.mpd");
        assert_eq!(
            media.stream.headers,
            [("Origin".into(), "https://x".into())]
        );
        assert_eq!(media.stream.clear_keys, [ClearKey::new(&a, &b).unwrap()]);
    }

    #[test]
    fn rejects_mistakes() {
        assert!(matches!(parse_words(&[]), Ok(Request::Nothing)));
        assert!(matches!(
            parse_words(&["--poster-test", "5"]),
            Ok(Request::PosterTest(length)) if length.as_secs() == 5
        ));
        for words in [
            &["--key"][..],
            &["--key", "1:2", "a"],
            &["--nope", "a"],
            &["a", "b"],
            &["--poster-test", "x"],
        ] {
            assert!(parse_words(words).is_err());
        }
    }
}
