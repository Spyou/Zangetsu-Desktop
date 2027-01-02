//! The proxy for sources: the person's own HTTP or SOCKS5 server. Only what
//! sources ask for goes through it, and never the account.

use serde::{Deserialize, Serialize};
use ureq::ProxyProtocol;

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Proxy {
    /// Otherwise HTTP.
    pub socks: bool,
    pub host: String,
    pub port: u16,
    /// Both empty when the server needs no login.
    pub username: String,
    pub password: String,
}

/// Without the login, so that it can't end up in the log.
impl std::fmt::Debug for Proxy {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let kind = if self.socks { "SOCKS5" } else { "HTTP" };
        write!(f, "{kind} proxy at {}:{}", self.host, self.port)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Wrong {
    Host,
    Port,
    Login,
}

impl Proxy {
    /// Tidies what the person typed, or says which field is wrong.
    pub fn check(mut self) -> Result<Self, Wrong> {
        let host = self.host.trim();
        let host = host
            .strip_prefix('[')
            .and_then(|host| host.strip_suffix(']'))
            .unwrap_or(host);
        let is_name = host.len() <= 253
            && host.trim_end_matches('.').split('.').all(|part| {
                let fits = |byte: u8| byte.is_ascii_alphanumeric() || byte == b'-';
                !part.is_empty() && part.bytes().all(fits)
            });
        if !is_name && host.parse::<std::net::IpAddr>().is_err() {
            return Err(Wrong::Host);
        }
        self.host = host.into();
        if self.port == 0 {
            return Err(Wrong::Port);
        }
        let half = self.username.is_empty() != self.password.is_empty();
        let too_long = self.username.len() > 255 || self.password.len() > 255;
        if half || too_long || (!self.socks && self.username.contains(':')) {
            return Err(Wrong::Login);
        }
        Ok(self)
    }

    pub fn connect(&self) -> Result<ureq::Proxy, ureq::Error> {
        // With the "h", the server looks up the names, and not this PC.
        let kind = if self.socks {
            ProxyProtocol::Socks5h
        } else {
            ProxyProtocol::Http
        };
        let host = if self.host.contains(':') {
            format!("[{}]", self.host)
        } else {
            self.host.clone()
        };
        let mut proxy = ureq::Proxy::builder(kind).host(&host).port(self.port);
        if !self.username.is_empty() {
            proxy = proxy.username(&self.username).password(&self.password);
        }
        proxy.build()
    }
}

#[cfg(test)]
mod tests {
    use std::{
        io::{BufRead, BufReader, Read, Write},
        net::{TcpListener, TcpStream},
    };

    use super::*;
    use crate::http::Http;

    fn proxy(host: &str) -> Proxy {
        Proxy {
            socks: false,
            host: host.into(),
            port: 8080,
            username: String::new(),
            password: String::new(),
        }
    }

    #[test]
    fn finds_what_was_typed_wrong() {
        for (typed, host) in [
            (" a.b-c ", "a.b-c"),
            ("[::1]", "::1"),
            ("1.2.3.4", "1.2.3.4"),
        ] {
            let good = proxy(typed).check().unwrap();
            assert_eq!(good.host, host);
            good.connect().unwrap();
        }
        for host in ["", "http://a", "a b", "a..b", "me@a"] {
            assert_eq!(proxy(host).check(), Err(Wrong::Host), "{host}");
        }
        let no_port = Proxy {
            port: 0,
            ..proxy("a")
        };
        assert_eq!(no_port.check(), Err(Wrong::Port));
        let half = Proxy {
            username: "me".into(),
            ..proxy("a")
        };
        assert_eq!(half.check(), Err(Wrong::Login));
        let secret = Proxy {
            password: "secret".into(),
            ..proxy("a")
        };
        assert!(!format!("{secret:?}").contains("secret"));
    }

    /// Answers one page, whatever the address is.
    fn page(stream: &mut TcpStream) -> String {
        let mut lines = BufReader::new(stream.try_clone().unwrap()).lines();
        let mut asked = String::new();
        while let Some(Ok(line)) = lines.next()
            && !line.is_empty()
        {
            asked += &format!("{line}\n");
        }
        asked
    }

    #[test]
    fn requests_go_through_it_with_the_login() {
        const ANSWER: &[u8] =
            b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nhi";
        let server = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = server.local_addr().unwrap().port();
        let seen = std::thread::spawn(move || {
            let (mut stream, _) = server.accept().unwrap();
            let mut asked = page(&mut stream);
            if asked.starts_with("CONNECT") {
                stream.write_all(b"HTTP/1.1 200 OK\r\n\r\n").unwrap();
                asked += &page(&mut stream);
            }
            stream.write_all(ANSWER).unwrap();
            // And now SOCKS5: hello, login, and the name to connect to.
            let (mut stream, _) = server.accept().unwrap();
            let read = |count: usize| {
                let mut bytes = vec![0; count];
                (&stream).read_exact(&mut bytes).unwrap();
                bytes
            };
            let methods = read(2)[1];
            read(methods.into());
            (&stream).write_all(&[5, 2]).unwrap();
            let name = read(2)[1];
            let name = read(name.into());
            let length = read(1)[0];
            let password = read(length.into());
            (&stream).write_all(&[1, 0]).unwrap();
            let head = read(5);
            let host = read(head[4].into());
            read(2);
            (&stream)
                .write_all(&[5, 0, 0, 1, 0, 0, 0, 0, 0, 0])
                .unwrap();
            page(&mut stream);
            stream.write_all(ANSWER).unwrap();
            (
                asked,
                [name, password, host].map(|text| String::from_utf8(text).unwrap()),
            )
        });
        let http = Http::new("test");
        let copy = http.clone();
        let proxy = Proxy {
            port,
            username: "me".into(),
            password: "pass:word".into(),
            ..proxy("127.0.0.1")
        };
        http.set_proxy(Some(&proxy)).unwrap();
        // The name doesn't exist, so only the proxy can answer.
        assert_eq!(copy.get("http://nowhere.invalid/x", &[]).unwrap(), b"hi");
        http.set_proxy(Some(&Proxy {
            socks: true,
            ..proxy
        }))
        .unwrap();
        assert_eq!(copy.get("http://nowhere.invalid/x", &[]).unwrap(), b"hi");
        let (asked, socks) = seen.join().unwrap();
        assert!(asked.contains("nowhere.invalid"), "{asked}");
        assert!(
            asked
                .to_lowercase()
                .contains("proxy-authorization: basic bwu6cgfzczp3b3jk"),
            "{asked}"
        );
        assert_eq!(socks, ["me", "pass:word", "nowhere.invalid"]);
    }
}
