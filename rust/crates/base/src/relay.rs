//! Lets the engines use the person's proxy. They are other programs that know
//! no SOCKS and no login, so they get a plain HTTP proxy on this PC, and this
//! passes everything on to the real one.

use std::{
    io::{self, Read, Write},
    net::{Ipv4Addr, Shutdown, TcpListener, TcpStream, ToSocketAddrs},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::Duration,
};

use base64::{Engine, prelude::BASE64_STANDARD};

use crate::proxy::Proxy;

const WAIT: Duration = Duration::from_secs(20);
const LONGEST_HEAD: usize = 64 << 10;

pub struct Relay {
    port: u16,
    stopped: Arc<AtomicBool>,
}

impl Relay {
    pub fn start(proxy: Proxy) -> io::Result<Self> {
        let server = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
        let port = server.local_addr()?.port();
        let stopped = Arc::new(AtomicBool::new(false));
        let ended = stopped.clone();
        let proxy = Arc::new(proxy);
        thread::spawn(move || {
            for stream in server.incoming() {
                if ended.load(Ordering::Relaxed) {
                    break;
                }
                let (Ok(stream), proxy) = (stream, proxy.clone()) else {
                    continue;
                };
                thread::spawn(move || {
                    // The engine sees a closed connection, and says so itself.
                    let _ = serve(&stream, &proxy);
                    let _ = stream.shutdown(Shutdown::Both);
                });
            }
        });
        Ok(Self { port, stopped })
    }

    pub fn port(&self) -> u16 {
        self.port
    }
}

impl Drop for Relay {
    fn drop(&mut self) {
        self.stopped.store(true, Ordering::Relaxed);
        // Wakes the thread, which waits for the next connection.
        let _ = TcpStream::connect((Ipv4Addr::LOCALHOST, self.port));
    }
}

fn wrong(reason: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, reason)
}

/// The lines before the body, and what came of the body already.
fn head(mut stream: &TcpStream) -> io::Result<(String, Vec<u8>)> {
    let mut bytes = Vec::new();
    let mut part = [0; 4096];
    loop {
        let end = bytes.windows(4).position(|four| four == b"\r\n\r\n");
        if let Some(end) = end {
            let rest = bytes.split_off(end + 4);
            let head = String::from_utf8(bytes).map_err(|_| wrong("not text"))?;
            return Ok((head.trim_end().to_owned(), rest));
        }
        if bytes.len() > LONGEST_HEAD {
            return Err(wrong("too long"));
        }
        match stream.read(&mut part)? {
            0 => return Err(io::ErrorKind::UnexpectedEof.into()),
            count => bytes.extend_from_slice(&part[..count]),
        }
    }
}

fn host_and_port(text: &str, usual: u16) -> io::Result<(&str, u16)> {
    let (host, port) = match text.rsplit_once(':') {
        Some((host, port)) if !port.ends_with(']') => {
            (host, port.parse().map_err(|_| wrong("no port"))?)
        }
        _ => (text, usual),
    };
    Ok((host.trim_start_matches('[').trim_end_matches(']'), port))
}

fn serve(mut stream: &TcpStream, proxy: &Proxy) -> io::Result<()> {
    stream.set_read_timeout(Some(WAIT))?;
    let (asked, rest) = head(stream)?;
    let mut lines = asked.split("\r\n");
    let first = lines.next().unwrap_or_default();
    let mut words = first.split(' ');
    let (Some(method), Some(target)) = (words.next(), words.next()) else {
        return Err(wrong("not a request"));
    };
    if method == "CONNECT" {
        let (host, port) = host_and_port(target, 443)?;
        let mut server = match reach(proxy, host, port) {
            Ok(server) => server,
            Err(error) => {
                stream.write_all(b"HTTP/1.1 502 Bad Gateway\r\nContent-Length: 0\r\n\r\n")?;
                return Err(error);
            }
        };
        stream.write_all(b"HTTP/1.1 200 Connection established\r\n\r\n")?;
        server.write_all(&rest)?;
        return join(stream, &server);
    }
    let address = target
        .strip_prefix("http://")
        .ok_or_else(|| wrong("not for a proxy"))?;
    let (site, path) = address.split_at(address.find('/').unwrap_or(address.len()));
    let path = if path.is_empty() { "/" } else { path };
    let (mut server, first) = if proxy.socks {
        let (host, port) = host_and_port(site, 80)?;
        let server = reach(proxy, host, port)?;
        (server, format!("{method} {path} HTTP/1.1"))
    } else {
        (open(proxy)?, format!("{method} {target} HTTP/1.1"))
    };
    let mut request = first;
    for line in lines {
        let name = line.split(':').next().unwrap_or_default().to_lowercase();
        // One request for each connection, or the next would go out unchanged.
        if !matches!(name.as_str(), "connection" | "keep-alive") && !name.starts_with("proxy-") {
            request += "\r\n";
            request += line;
        }
    }
    request += "\r\nConnection: close";
    if !proxy.socks {
        request += &login(proxy);
    }
    request += "\r\n\r\n";
    server.write_all(request.as_bytes())?;
    server.write_all(&rest)?;
    join(stream, &server)
}

fn login(proxy: &Proxy) -> String {
    if proxy.username.is_empty() {
        return String::new();
    }
    let login = format!("{}:{}", proxy.username, proxy.password);
    let login = BASE64_STANDARD.encode(login);
    format!("\r\nProxy-Authorization: Basic {login}")
}

fn open(proxy: &Proxy) -> io::Result<TcpStream> {
    let mut last = io::Error::from(io::ErrorKind::NotFound);
    for address in (proxy.host.as_str(), proxy.port).to_socket_addrs()? {
        match TcpStream::connect_timeout(&address, WAIT) {
            Ok(stream) => {
                stream.set_read_timeout(Some(WAIT))?;
                return Ok(stream);
            }
            Err(error) => last = error,
        }
    }
    Err(last)
}

/// A connection to the website, through the proxy.
fn reach(proxy: &Proxy, host: &str, port: u16) -> io::Result<TcpStream> {
    let mut stream = open(proxy)?;
    if !proxy.socks {
        let site = if host.contains(':') {
            format!("[{host}]:{port}")
        } else {
            format!("{host}:{port}")
        };
        let ask = format!(
            "CONNECT {site} HTTP/1.1\r\nHost: {site}{}\r\n\r\n",
            login(proxy)
        );
        stream.write_all(ask.as_bytes())?;
        let (answer, _) = head(&stream)?;
        let ok = answer.split(' ').nth(1) == Some("200");
        return ok
            .then_some(stream)
            .ok_or_else(|| wrong("the proxy said no"));
    }
    let short = |text: &str| u8::try_from(text.len()).map_err(|_| wrong("too long"));
    let read = |count: usize| {
        let mut bytes = vec![0; count];
        (&stream).read_exact(&mut bytes).map(|()| bytes)
    };
    let method = if proxy.username.is_empty() { 0 } else { 2 };
    (&stream).write_all(&[5, 1, method])?;
    if read(2)? != [5, method] {
        return Err(wrong("the proxy wants another login"));
    }
    if method == 2 {
        let mut login = vec![1, short(&proxy.username)?];
        login.extend(proxy.username.bytes());
        login.push(short(&proxy.password)?);
        login.extend(proxy.password.bytes());
        (&stream).write_all(&login)?;
        if read(2)?[1] != 0 {
            return Err(wrong("the proxy refused the login"));
        }
    }
    // By name, so that the proxy looks it up, and not this PC.
    let mut ask = vec![5, 1, 0, 3, short(host)?];
    ask.extend(host.bytes());
    ask.extend(port.to_be_bytes());
    (&stream).write_all(&ask)?;
    let answer = read(4)?;
    if answer[1] != 0 {
        return Err(wrong("the proxy can't reach the website"));
    }
    let length = match answer[3] {
        1 => 4,
        4 => 16,
        _ => read(1)?[0].into(),
    };
    read(length + 2)?;
    Ok(stream)
}

/// Passes bytes both ways until both sides are done.
fn join(left: &TcpStream, right: &TcpStream) -> io::Result<()> {
    // A film can pause for long.
    left.set_read_timeout(None)?;
    right.set_read_timeout(None)?;
    let pass = |mut from: &TcpStream, mut to: &TcpStream| {
        let _ = io::copy(&mut from, &mut to);
        let _ = to.shutdown(Shutdown::Write);
    };
    thread::scope(|scope| {
        scope.spawn(|| pass(left, right));
        pass(right, left);
        // The engine may keep its side open although nothing more comes.
        let _ = left.shutdown(Shutdown::Both);
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::http::Http;

    /// A proxy that only answers itself: with what it was asked.
    fn real_proxy(times: usize) -> (u16, thread::JoinHandle<Vec<String>>) {
        let server = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = server.local_addr().unwrap().port();
        let heard = thread::spawn(move || {
            let mut heard = Vec::new();
            for _ in 0..times {
                let (stream, _) = server.accept().unwrap();
                let stream = &stream;
                let say = |bytes: &[u8]| {
                    let mut stream = stream;
                    stream.write_all(bytes).unwrap();
                };
                let mut first = [0];
                stream.peek(&mut first).unwrap();
                if first[0] == 5 {
                    let read = |count: usize| {
                        let mut bytes = vec![0; count];
                        let mut stream = stream;
                        stream.read_exact(&mut bytes).unwrap();
                        bytes
                    };
                    assert_eq!(read(3), [5, 1, 2]);
                    say(&[5, 2]);
                    assert_eq!(read(11), b"\x01\x02me\x06secret"[..]);
                    say(&[1, 0]);
                    let length = read(5)[4];
                    let host = String::from_utf8(read(length.into())).unwrap();
                    let port = u16::from_be_bytes(read(2).try_into().unwrap());
                    heard.push(format!("{host} {port}"));
                    say(&[5, 0, 0, 1, 1, 2, 3, 4, 0, 80]);
                }
                let (asked, _) = head(stream).unwrap();
                heard.push(asked);
                say(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nhi");
            }
            heard
        });
        (port, heard)
    }

    #[test]
    fn passes_requests_on_with_the_login() {
        let (port, heard) = real_proxy(2);
        let proxy = |socks| Proxy {
            socks,
            host: "127.0.0.1".into(),
            port,
            username: "me".into(),
            password: "secret".into(),
        };
        for socks in [true, false] {
            let relay = Relay::start(proxy(socks)).unwrap();
            let mut stream = TcpStream::connect(("127.0.0.1", relay.port())).unwrap();
            stream
                .write_all(
                    b"GET http://site.invalid/a?b HTTP/1.1\r\nHost: site.invalid\r\n\
                      Connection: keep-alive\r\nProxy-Connection: x\r\n\r\n",
                )
                .unwrap();
            let mut answer = String::new();
            stream.read_to_string(&mut answer).unwrap();
            assert!(answer.ends_with("hi"), "{answer}");
        }
        let heard = heard.join().unwrap();
        assert_eq!(heard[0], "site.invalid 80");
        assert_eq!(
            heard[1],
            "GET /a?b HTTP/1.1\r\nHost: site.invalid\r\nConnection: close"
        );
        assert_eq!(
            heard[2],
            "GET http://site.invalid/a?b HTTP/1.1\r\nHost: site.invalid\r\n\
             Connection: close\r\nProxy-Authorization: Basic bWU6c2VjcmV0"
        );
    }

    #[test]
    fn opens_tunnels() {
        let (port, heard) = real_proxy(1);
        let relay = Relay::start(Proxy {
            socks: true,
            host: "127.0.0.1".into(),
            port,
            username: "me".into(),
            password: "secret".into(),
        })
        .unwrap();
        let http = Http::new("test");
        http.set_proxy(Some(&Proxy {
            socks: false,
            host: "127.0.0.1".into(),
            port: relay.port(),
            username: String::new(),
            password: String::new(),
        }))
        .unwrap();
        // ureq opens a tunnel for these too.
        let answer = http.get("http://site.invalid:81/x", &[]).unwrap();
        assert_eq!(answer, b"hi");
        let heard = heard.join().unwrap();
        assert_eq!(heard[0], "site.invalid 81");
        assert!(heard[1].starts_with("GET /x HTTP/1.1"), "{}", heard[1]);
    }
}
