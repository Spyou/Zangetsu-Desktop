//! A website for the tests.

use std::{
    collections::HashMap,
    io::{BufRead, BufReader, Read, Write},
    net::TcpListener,
    sync::{Arc, Mutex},
};

#[derive(Default)]
struct Site {
    pages: HashMap<String, Vec<u8>>,
    asked: Vec<String>,
}

#[derive(Clone, Default)]
pub struct Pages(Arc<Mutex<Site>>);

impl Pages {
    /// A path without `?` counts for every question to it.
    pub fn set(&self, path: &str, text: impl Into<Vec<u8>>) {
        self.0
            .lock()
            .unwrap()
            .pages
            .insert(path.into(), text.into());
    }

    pub fn remove(&self, path: &str) {
        self.0.lock().unwrap().pages.remove(path);
    }

    /// The paths that were asked since the last time, with what was sent.
    pub fn asked(&self) -> Vec<String> {
        std::mem::take(&mut self.0.lock().unwrap().asked)
    }

    fn page(&self, path: &str, sent: &str) -> Option<Vec<u8>> {
        let mut site = self.0.lock().unwrap();
        site.asked
            .push(format!("{path} {sent}").trim_end().to_owned());
        let plain = path.split('?').next().unwrap_or(path);
        let page = site.pages.get(path).or_else(|| site.pages.get(plain));
        page.cloned()
    }
}

/// Gives the pages that are set, and 404 for the others.
pub fn website() -> (String, Pages) {
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = format!("http://{}", server.local_addr().unwrap());
    let pages = Pages::default();
    let shared = pages.clone();
    std::thread::spawn(move || {
        for stream in server.incoming() {
            let mut stream = stream.unwrap();
            let pages = shared.clone();
            std::thread::spawn(move || {
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut first = String::new();
                let _ = reader.read_line(&mut first);
                let Some(path) = first.split(' ').nth(1).map(str::to_owned) else {
                    return;
                };
                let mut length = 0;
                loop {
                    let mut line = String::new();
                    if reader.read_line(&mut line).is_err() || line.trim().is_empty() {
                        break;
                    }
                    if let Some(size) = line.to_lowercase().strip_prefix("content-length:") {
                        length = size.trim().parse().unwrap_or(0);
                    }
                }
                let mut sent = vec![0; length];
                let _ = reader.read_exact(&mut sent);
                let page = pages.page(&path, &String::from_utf8_lossy(&sent));
                let (status, bytes) = page.map_or(("404 X", Vec::new()), |page| ("200 OK", page));
                let _ = write!(
                    stream,
                    "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    bytes.len()
                );
                let _ = stream.write_all(&bytes);
            });
        }
    });
    (address, pages)
}
