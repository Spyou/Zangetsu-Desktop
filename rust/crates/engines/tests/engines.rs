//! Starts the real engines. The engine files aren't in this repository, so these
//! run only when asked: `cargo test -p engines -- --ignored`, with
//!
//! - `JAVA`: a Java 21 program (default `java`)
//! - `CLOUDSTREAM_ENGINE`: `cloudstream-engine/assets/engine`
//! - `CLOUDSTREAM_TEST_PLUGIN`: `SkyStreamTest.cs3` in `cloudstream-engine/engine/test-fixtures`
//! - `DART_HELPER`: the program built from `dart-helper`
//! - `EXTENSION_ENGINE`: the path of `miwayomi-all.jar`

use std::{
    io::{BufRead, BufReader, Write},
    net::TcpListener,
    path::PathBuf,
    time::Duration,
};

use engines::{CloudStream, DartSources, Error, Extensions, Java, Kind, Needs};
use serde_json::{Value, json};

const LIMIT: Duration = Duration::from_secs(60);

fn needs(max_heap_mb: u32) -> Needs {
    Needs {
        max_heap_mb,
        proxy: None,
    }
}

fn java() -> Java {
    Java::new(std::env::var("JAVA").unwrap_or("java".into())).unwrap()
}

fn file(variable: &str) -> PathBuf {
    PathBuf::from(std::env::var_os(variable).unwrap_or_else(|| panic!("set {variable}")))
}

fn first_tappable(node: &Value) -> Option<u64> {
    if node["tappable"] == true {
        return node["id"].as_u64();
    }
    node["children"].as_array()?.iter().find_map(first_tappable)
}

#[test]
#[ignore = "needs the engine files"]
fn cloudstream_goes_from_its_home_page_to_a_link() {
    let data = tempfile::tempdir().unwrap();
    let (engine, events) = CloudStream::start(
        &java(),
        &file("CLOUDSTREAM_ENGINE"),
        data.path(),
        needs(512),
    )
    .unwrap();
    let plugin = file("CLOUDSTREAM_TEST_PLUGIN");
    let loaded = engine
        .call("loadPlugin", json!({ "path": plugin }), LIMIT)
        .unwrap();
    let provider = &loaded["providers"][0]["name"];
    let home = engine
        .call("mainPage", json!({ "provider": provider }), LIMIT)
        .unwrap();
    let url = &home["sections"][0]["items"][0]["url"];
    let page = engine
        .call("load", json!({ "provider": provider, "url": url }), LIMIT)
        .unwrap();
    assert_eq!(page["name"], "Test Movie");

    // This extension asks which server to use before it gives any links.
    let links = std::thread::scope(|scope| {
        let links = scope.spawn(|| {
            let links = json!({ "provider": provider, "data": page["dataUrl"] });
            engine.call("loadLinks", links, LIMIT).unwrap()
        });
        while !links.is_finished() {
            let Ok(event) = events.recv_timeout(Duration::from_millis(200)) else {
                continue;
            };
            let Some(window) = event["windows"]
                .as_array()
                .and_then(|windows| windows.last())
            else {
                continue;
            };
            if let Some(node) = first_tappable(&window["root"]) {
                let press = json!({ "session": event["session"], "node": node, "action": "click" });
                let _ = engine.call("uiAction", press, LIMIT);
            }
        }
        links.join().unwrap()
    });
    assert!(links["links"][0]["url"].is_string(), "{links}");

    let wrong = engine.call("nothing like this", json!({}), LIMIT);
    assert!(matches!(wrong, Err(Error::Failed { .. })), "{wrong:?}");
    assert!(engine.is_running());
}

#[test]
#[ignore = "needs the engine files"]
fn extension_engine_starts_and_answers() {
    let data = tempfile::tempdir().unwrap();
    let engine =
        Extensions::start(&java(), &file("EXTENSION_ENGINE"), data.path(), needs(768)).unwrap();
    for kind in [Kind::Aniyomi, Kind::Mihon] {
        let sources = engine.call(kind, "listSources", json!({})).unwrap();
        eprintln!("{kind:?}: {sources}");
        // Lists come back as JSON inside a string, as they did on Android.
        assert_eq!(sources, "[]");
        let wrong = engine.call(kind, "nothing like this", json!({}));
        assert!(matches!(wrong, Err(Error::Failed { .. })), "{wrong:?}");
    }
    assert!(engine.is_running());
}

/// A tiny website. `/protected` acts like a site behind Cloudflare.
fn website() -> String {
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = format!("http://{}", server.local_addr().unwrap());
    std::thread::spawn(move || {
        for stream in server.incoming() {
            let mut stream = stream.unwrap();
            let request: Vec<_> = BufReader::new(&stream)
                .lines()
                .map_while(Result::ok)
                .take_while(|line| !line.is_empty())
                .collect();
            let cleared = request.iter().any(|line| line.contains("clearance=yes"));
            let path = request[0].split(' ').nth(1).unwrap();
            let (status, body) = match path {
                "/search?q=test" => ("200 OK", r#"<a class="show" href="/show/1">Test Show</a>"#),
                "/show/1" => ("200 OK", r#"{"name": "Test Show", "episode": "/watch/1"}"#),
                "/protected" if cleared => ("200 OK", "Protected Show"),
                "/protected" => ("403 Forbidden\r\ncf-mitigated: challenge", ""),
                _ => ("404 Not Found", ""),
            };
            let length = body.len();
            let _ = write!(
                stream,
                "HTTP/1.1 {status}\r\nContent-Length: {length}\r\nConnection: close\r\n\r\n{body}"
            );
        }
    });
    address
}

#[test]
#[ignore = "needs the engine files"]
fn dart_source_goes_from_search_to_a_link() {
    let site = website();
    let helper = DartSources::start(&file("DART_HELPER"), None).unwrap();
    let code = include_str!("source.dart");
    let source = json!({ "id": 1, "name": "Test", "baseUrl": site, "hasCloudflare": true });
    for key in ["test", "other"] {
        helper.load(key, code, source.clone(), json!({})).unwrap();
    }
    let call = |operation, arguments| helper.call("test", operation, arguments, LIMIT);

    let found = call("search", json!(["test", 1])).unwrap();
    assert_eq!(found["list"][0]["name"], "Test Show", "{found}");
    let show = call("getDetail", json!([found["list"][0]["link"]])).unwrap();
    assert_eq!(show["status"], "ongoing");
    let videos = call("getVideoList", json!([show["chapters"][0]["url"]])).unwrap();
    assert_eq!(videos[0]["url"], format!("{site}/watch/1.mp4"));
    assert_eq!(videos[0]["headers"]["Referer"], format!("{site}/"));

    // The app has to know that it should open the Cloudflare window.
    let blocked = call("getLatestUpdates", json!([1]));
    assert!(
        matches!(&blocked, Err(Error::Failed { kind, .. }) if kind == "Cloudflare"),
        "{blocked:?}"
    );
    let cleared = json!({ "127.0.0.1": { "Cookie": "clearance=yes" } });
    helper.set_sessions(cleared).unwrap();
    let latest = call("getLatestUpdates", json!([1])).unwrap();
    assert_eq!(latest["list"][0]["name"], "Protected Show");

    // A source stuck in a loop is ended. It works again on the next call, and
    // the other source never notices.
    let limit = Duration::from_secs(2);
    std::thread::scope(|scope| {
        let stuck = scope.spawn(|| helper.call("test", "cleanHtmlContent", json!([""]), limit));
        let other = helper
            .call("other", "search", json!(["test", 1]), limit)
            .unwrap();
        assert_eq!(other["list"][0]["name"], "Test Show");
        let stuck = stuck.join().unwrap();
        assert!(
            matches!(&stuck, Err(Error::Failed { kind, .. }) if kind == "Timeout"),
            "{stuck:?}"
        );
    });
    assert_eq!(call("search", json!(["test", 1])).unwrap(), found);
    assert!(helper.is_running());
}
