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

#[test]
fn mangayomi_sources_find_their_classes() {
    let code = r##"
const mangayomiSources = [{ "name": "X" }];
class DefaultExtension extends MProvider {
  get html() { return `<html><body><div id="a" class="x y"><a href="/1" data-src="s">One</a><a href="/2">Two <b>B</b></a></div>
    <ul><li>1</li><li class="t">2</li><li>3</li></ul></body></html>`; }
  async getPopular(page) {
    const res = await new Client().get(this.source.baseUrl + "/p" + page, { A: 1 });
    return { code: res.statusCode, body: res.body.substringBefore(" "), agent: res.body.includes("Android") };
  }
  async getDetail() {
    const doc = new Document(this.html), a = doc.selectFirst("div.x > a");
    const none = doc.selectFirst("nothing").selectFirst("x");
    return [a.text, a.attr("href"), a.getHref, a.getDataSrc, a.nextElementSibling.text, a.hasAttr("href"), a.hasAttr("q"),
      doc.select("li").map(e => e.text).join(), doc.getElementById("a").className, doc.getElementsByClassName("x y").length,
      none.text, none.attr("x"), none.select("a").length, doc.select(":::").length, doc.body.children.length,
      doc.getElementById("a").innerHtml.length > 10, a.localName];
  }
  async search() {
    const doc = new Document(this.html), ul = doc.selectFirst("ul");
    return ['//a/@href', '//div[@id="a"]/a[2]/text()', "//li[contains(@class, 't')]", '//li[last()]', '//li[not(@class) and position()>1]',
      "//a[contains(text(),'Two')]/b", '//li[text()="2"]/following-sibling::li', '//b/..', '//li | //b'].map(x => doc.xpath(x).join())
      .concat(ul.xpath('./li').length, doc.xpathFirst('//a/@href'), doc.xpathFirst('//nothing'));
  }
  async getVideoList() {
    const p = new SharedPreferences(); const before = p.get("server");
    p.setString("extra", "e");
    return [before, p.getString("extra"), p.getString("none", "d"), p.get("multi")];
  }
  getSourcePreferences() { return [
    { key: "server", listPreference: { entryValues: ["s1", "s2"], valueIndex: 1 } },
    { key: "multi", multiSelectListPreference: { values: ["m"] } }]; }
}"##;
    let about = json!({ "name": "X", "baseUrl": website() });
    let start =
        |settings| Script::start_mangayomi("mg:1", &about, code, settings, Arc::default()).unwrap();
    let script = start(json!({}));
    let call = |name: &str| script.call(name, json!([1]), SECOND * 5).unwrap();
    assert_eq!(
        call("getPopular"),
        json!({ "code": 200, "body": "/p1", "agent": true })
    );
    assert_eq!(
        call("getDetail"),
        json!([
            "One", "/1", "/1", "s", "Two B", true, false, "1,2,3", "x y", 1, "", "", 0, 0, 2, true,
            "a"
        ])
    );
    assert_eq!(
        call("search"),
        json!([
            "/1,/2", "Two", "2", "3", "3", "B", "3", "Two B", "1,2,3,B", 3, "/1", ""
        ])
    );
    assert_eq!(call("getVideoList"), json!(["s2", "e", "d", ["m"]]));
    assert_eq!(
        script.call("getPageList", json!([]), SECOND),
        Err(Error::Missing)
    );
    let chosen = start(json!({ "server": "mine" }));
    assert_eq!(
        chosen.call("getVideoList", json!([]), SECOND).unwrap()[0],
        "mine"
    );
}
