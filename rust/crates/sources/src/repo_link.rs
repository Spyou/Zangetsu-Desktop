//! Makes a link out of what people paste to add a repo.

use std::time::Duration;

use base::proxy::Proxy;
use ureq::Agent;

use crate::{Error, Result};

const PAIRS: [(char, char); 6] = [
    ('<', '>'),
    ('"', '"'),
    ('\'', '\''),
    ('`', '`'),
    ('\u{201c}', '\u{201d}'),
    ('\u{2018}', '\u{2019}'),
];

fn without_start<'a>(text: &'a str, start: &str) -> Option<&'a str> {
    let begin = text.get(..start.len())?;
    begin
        .eq_ignore_ascii_case(start)
        .then(|| &text[start.len()..])
}

/// Links come from chats with quotes, a full stop or characters nobody sees.
pub fn tidy(pasted: &str) -> String {
    let hidden = |letter: char| matches!(letter, '\u{200b}'..='\u{200d}' | '\u{feff}');
    let text: String = pasted.chars().filter(|letter| !hidden(*letter)).collect();
    let mut text = text.trim();
    loop {
        let wrapped = PAIRS.iter().find_map(|(open, close)| {
            let inner = text.strip_prefix(*open)?.strip_suffix(*close)?;
            Some(inner.trim())
        });
        let stray = match text.chars().last() {
            Some('.' | ',' | ';' | '!') => true,
            Some(')') => !text.contains('('),
            Some(']') => !text.contains('['),
            _ => false,
        };
        text = match wrapped {
            Some(inner) => inner,
            None if stray => text[..text.len() - 1].trim_end(),
            None => break,
        };
    }
    let starts = ["cloudstreamrepo://", "https://cs.repo/", "http://cs.repo/"];
    let inner = starts.iter().find_map(|start| without_start(text, start));
    let is_repo_link = inner.is_some();
    let text = inner.map_or(text, |inner| inner.trim_start_matches('?'));
    let host = text.split('/').next().unwrap_or_default();
    let looks_like_host = host.contains('.')
        && !host.starts_with('.')
        && !host.ends_with('.')
        && host
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-' | b':'));
    if !text.is_empty() && !text.contains("://") && (is_repo_link || looks_like_host) {
        return format!("https://{text}");
    }
    text.to_owned()
}

fn is_link(text: &str) -> bool {
    ["http://", "https://"]
        .iter()
        .any(|start| without_start(text, start).is_some())
}

/// A link, or the link that a short code such as `code` or `!code` stands for.
pub fn resolve(pasted: &str, proxy: Option<&Proxy>) -> Result<String> {
    let text = tidy(pasted);
    if is_link(&text) {
        return Ok(text);
    }
    let is_code = |byte: u8| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-');
    let (service, code) = match text.strip_prefix('!') {
        Some(code) => ("https://py.md", code),
        None => ("https://cutt.ly", text.as_str()),
    };
    if code.is_empty() || !code.bytes().all(is_code) {
        return Err(Error::Wrong("This isn't a link or a short code".into()));
    }
    look_up(&format!("{service}/{code}"), proxy)
}

/// Where the service sends a browser to, without going there.
fn look_up(link: &str, proxy: Option<&Proxy>) -> Result<String> {
    let wrong = |error: ureq::Error| Error::Web(error.into());
    let mut settings = Agent::config_builder()
        .tls_config(base::http::tls())
        .timeout_global(Some(Duration::from_secs(15)))
        .max_redirects(0)
        .max_redirects_will_error(false)
        .http_status_as_error(false);
    if let Some(proxy) = proxy {
        settings = settings.proxy(Some(proxy.connect().map_err(wrong)?));
    }
    let agent: Agent = settings.build().into();
    let answer = agent
        .get(link)
        .header("User-Agent", "Mozilla/5.0")
        .call()
        .map_err(wrong)?;
    let target = answer.headers().get("location");
    let target = target.and_then(|target| target.to_str().ok());
    let service = link.rsplit_once('/').map_or(link, |(service, _)| service);
    target
        .map(str::trim)
        .filter(|target| is_link(target))
        // An unknown code leads to a page of the service itself.
        .filter(|target| {
            let rest = target.strip_prefix(service);
            !rest.is_some_and(|rest| rest.trim_matches('/').is_empty() || rest.starts_with("/404"))
        })
        .map(str::to_owned)
        .ok_or_else(|| Error::Wrong("This short code doesn't lead to a repo".into()))
}

#[cfg(test)]
mod tests {
    use std::{
        io::{Read, Write},
        net::TcpListener,
    };

    use super::*;

    #[test]
    fn tidies_what_was_pasted() {
        for (pasted, link) in [
            (
                " \u{200b}<https://a.test/r.json>. ",
                "https://a.test/r.json",
            ),
            ("\u{201c}https://a.test/r\u{201d}", "https://a.test/r"),
            ("a.test/r.json,", "https://a.test/r.json"),
            ("cloudstreamrepo://a.test/r", "https://a.test/r"),
            ("CloudstreamRepo://https://a.test/r", "https://a.test/r"),
            ("https://cs.repo/?a.test/r", "https://a.test/r"),
            ("https://a.test/r_(x)", "https://a.test/r_(x)"),
            ("code", "code"),
            ("é", "é"),
            ("", ""),
        ] {
            assert_eq!(tidy(pasted), link, "{pasted}");
        }
        assert!(resolve("two words", None).is_err());
        assert!(resolve("!", None).is_err());
    }

    #[test]
    fn reads_where_a_short_code_leads() {
        let server = TcpListener::bind("127.0.0.1:0").unwrap();
        let service = format!("http://{}", server.local_addr().unwrap());
        let targets = ["https://a.test/r.json".to_owned(), format!("{service}/404")];
        let answers = targets.clone();
        std::thread::spawn(move || {
            for target in answers {
                let (mut stream, _) = server.accept().unwrap();
                let _ = stream.read(&mut [0; 2000]).unwrap();
                write!(
                    stream,
                    "HTTP/1.1 301 Moved\r\nLocation: {target}\r\nContent-Length: 0\r\n\
                     Connection: close\r\n\r\n"
                )
                .unwrap();
            }
        });
        let link = format!("{service}/code");
        assert_eq!(look_up(&link, None).unwrap(), targets[0]);
        assert!(matches!(look_up(&link, None), Err(Error::Wrong(_))));
    }
}
