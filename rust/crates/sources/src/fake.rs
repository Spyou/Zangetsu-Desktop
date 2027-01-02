//! A website for the tests.

use std::{
    collections::HashMap,
    io::{BufRead, BufReader, Write},
    net::TcpListener,
    sync::{Arc, Mutex},
};

#[derive(Clone, Default)]
pub struct Pages(Arc<Mutex<HashMap<String, Vec<u8>>>>);

impl Pages {
    pub fn set(&self, path: &str, text: impl Into<Vec<u8>>) {
        self.0.lock().unwrap().insert(path.into(), text.into());
    }

    pub fn remove(&self, path: &str) {
        self.0.lock().unwrap().remove(path);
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
                let mut lines = BufReader::new(stream.try_clone().unwrap()).lines();
                let Some(Ok(first)) = lines.next() else {
                    return;
                };
                let path = first.split(' ').nth(1).unwrap().to_owned();
                while lines
                    .next()
                    .is_some_and(|line| line.is_ok_and(|line| !line.is_empty()))
                {}
                let page = pages.0.lock().unwrap().get(&path).cloned();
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
