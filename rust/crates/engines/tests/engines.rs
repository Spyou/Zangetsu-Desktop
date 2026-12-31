//! Starts the real engines. The engine files aren't in this repository, so these
//! run only when asked: `cargo test -p engines -- --ignored`, with
//!
//! - `JAVA`: a Java 21 program (default `java`)
//! - `CLOUDSTREAM_ENGINE`: the folder with the CloudStream engine's jars
//! - `CLOUDSTREAM_TEST_PLUGIN`: `SkyStreamTest.cs3` from the old app's repository
//! - `EXTENSION_ENGINE`: the path of `miwayomi-all.jar`

use std::{path::PathBuf, time::Duration};

use engines::{CloudStream, Error, Extensions, Java, Kind};
use serde_json::{Value, json};

const LIMIT: Duration = Duration::from_secs(60);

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
    let (engine, events) =
        CloudStream::start(&java(), &file("CLOUDSTREAM_ENGINE"), data.path(), 512).unwrap();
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
    let engine = Extensions::start(&java(), &file("EXTENSION_ENGINE"), data.path(), 768).unwrap();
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
