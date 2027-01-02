use std::{
    io::{BufRead, BufReader, Write},
    net::TcpListener,
};

use serde_json::json;

use super::*;

const SECOND: Duration = Duration::from_secs(1);

/// Answers every path with itself, after a moment.
fn website() -> String {
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = format!("http://{}", server.local_addr().unwrap());
    std::thread::spawn(move || {
        for stream in server.incoming() {
            std::thread::spawn(move || {
                let mut stream = stream.unwrap();
                let mut lines = BufReader::new(stream.try_clone().unwrap()).lines();
                let Some(Ok(first)) = lines.next() else {
                    return;
                };
                let path = first.split(' ').nth(1).unwrap().to_owned();
                let browser = lines
                    .map_while(Result2::ok)
                    .take_while(|line| !line.is_empty())
                    .find(|line| line.to_lowercase().starts_with("user-agent"))
                    .unwrap_or_default();
                std::thread::sleep(Duration::from_millis(50));
                let (status, body) = match path.as_str() {
                    "/check" => ("403 Forbidden", "<title>Just a moment...</title>".into()),
                    "/moved" => ("302 Found\r\nLocation: /there", String::new()),
                    path => ("200 OK", format!("{path} {browser}")),
                };
                let _ = write!(
                    stream,
                    "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
            });
        }
    });
    address
}

use std::result::Result as Result2;

fn start(code: &str) -> Script {
    Script::start("test \"1\"", code, json!({ "base": "x" }), Arc::default()).unwrap()
}

#[test]
fn answers_in_every_way_that_sources_do() {
    let script = start(
        "function a(x, o) { return [x, o.n, __settings[__SOURCE_ID].base, __SOURCE_ID]; }
         async function b() { return JSON.stringify({ n: 1 }); }
         globalThis.leak = a;
         function getInfo() { return a('i', { n: 2 }); }
         function search(q) { return new Promise(r => setTimeout(() => r(q), 30)); }
         function popular() { return b(); }
         function getDetail() { throw new Error('no title'); }
         function getEpisodes() { return Promise.reject({ message: 'later' }); }
         function getText() { return null; }
         async function getPages() { return [
            await sha256Hex('abc'),
            await aesCtrDecrypt({ keyHex: '00'.repeat(32), counterHex: '00'.repeat(16), dataB64: bytesToB64([0xdc, 0x95]) }),
            unpackJs('x'), htmlText('a &amp; <b>b</b>') ]; }",
    );
    let call = |name: &str, arguments| script.call(name, arguments, SECOND);
    assert_eq!(
        call("getInfo", json!([])),
        Ok(json!(["i", 2, "x", "test \"1\""]))
    );
    assert_eq!(call("search", json!(["ü\u{2028}"])), Ok(json!("ü\u{2028}")));
    assert_eq!(call("popular", json!([])), Ok(json!({ "n": 1 })));
    assert_eq!(
        call("getDetail", json!([])),
        Err(Error::Source("no title".into()))
    );
    assert_eq!(
        call("getEpisodes", json!([])),
        Err(Error::Source("later".into()))
    );
    assert_eq!(call("getHome", json!([])), Err(Error::Missing));
    assert!(call("getText", json!([])).is_err());
    let hash = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
    // The start of AES with an empty key is dc95….
    assert_eq!(
        call("getPages", json!([])),
        Ok(json!([hash, "\0\0", "x", "a & b"]))
    );
    script.set_settings(json!({ "base": "new" }));
    assert_eq!(call("getInfo", json!([])).unwrap()[2], "new");
}

#[test]
fn a_hanging_source_is_stopped_and_works_again() {
    let script = start(
        "let n = 0;
         function search(q) { n++; if (q == 'hang') for (;;) {} return n; }
         function popular() { return new Promise(() => {}); }",
    );
    let began = Instant::now();
    let waiting = script.clone();
    let other = std::thread::spawn(move || waiting.call("popular", json!([]), SECOND * 30));
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(
        script.call("search", json!(["hang"]), SECOND),
        Err(Error::Timeout)
    );
    assert_eq!(other.join().unwrap(), Err(Error::Timeout));
    assert!(began.elapsed() < SECOND * 20);
    assert_eq!(script.call("search", json!(["x"]), SECOND), Ok(json!(1)));
    // One that never answers only costs its own time.
    let time = Duration::from_millis(100);
    assert_eq!(script.call("popular", json!([]), time), Err(Error::Timeout));
}

#[test]
fn a_broken_file_is_told_at_once() {
    let started = Script::start("x", "function (", Value::Null, Arc::default());
    assert!(matches!(started, Err(Error::Source(_))));
}

#[test]
fn reads_websites_many_at_once() {
    let script = start(
        "async function search(base) {
            const pages = await Promise.all([...Array(20).keys()].map(n => fetch(base + '/' + n)));
            return Promise.all(pages.map(p => p.text())); }
         async function getDetail(base) {
            const a = await fetch(base + '/moved', { headers: { 'User-Agent': 'Own', n: 5, 'Content-Length': 3 } });
            const b = await fetch(base + '/moved', { followRedirects: false });
            return [a.url, (await a.text()).split(' ')[2], b.status, b.headers.location]; }
         async function popular(base) {
            const page = await fetch(base + '/check'); throw new Error('status ' + page.status); }
         async function getHome() { await fetch('http://127.0.0.1:9/'); }
         async function getInfo(base) {
            const page = await extractVideo('https://nobody.example/x'); return page; }",
    );
    let base = website();
    let call = |name: &str| script.call(name, json!([base]), SECOND * 5);
    let pages = call("search").unwrap();
    assert_eq!(pages.as_array().unwrap().len(), 20);
    assert!(pages[7].as_str().unwrap().starts_with("/7 "));
    assert_eq!(
        call("getDetail").unwrap(),
        json!([format!("{base}/there"), "Own", 302, "/there"])
    );
    let url = format!("{base}/check");
    assert_eq!(call("popular"), Err(Error::Check { url }));
    assert!(matches!(call("getHome"), Err(Error::Source(_))));
    assert_eq!(
        call("getInfo"),
        Err(Error::Source(
            "No extractor for host: nobody.example".into()
        ))
    );
}

#[test]
fn the_same_page_is_read_once_at_a_time() {
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/", server.local_addr().unwrap());
    let web = Arc::new(Web::default());
    let request: Request = serde_json::from_value(json!({ "url": url })).unwrap();
    let calls: Vec<_> = (0..5)
        .map(|_| {
            let (web, request) = (web.clone(), request.clone());
            std::thread::spawn(move || web.fetch(&request).unwrap().body.clone())
        })
        .collect();
    std::thread::sleep(Duration::from_millis(200));
    let (mut stream, _) = server.accept().unwrap();
    let mut lines = BufReader::new(stream.try_clone().unwrap()).lines();
    while lines
        .next()
        .is_some_and(|line| line.is_ok_and(|line| !line.is_empty()))
    {}
    stream
        .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nhi")
        .unwrap();
    for call in calls {
        assert_eq!(call.join().unwrap(), "hi");
    }
    server.set_nonblocking(true).unwrap();
    assert!(server.accept().is_err(), "asked only once");
}
