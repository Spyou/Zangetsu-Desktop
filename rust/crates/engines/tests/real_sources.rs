//! Real websites through every engine (task 8). All of them are legal and free:
//! old films on archive.org and the Creative Commons comic Pepper&Carrot.
//!
//! They need the internet and the engine files, so they run only when asked. Set
//! what `engines.rs` lists, and `SOURCES`: a folder with
//! `InternetArchiveProvider.cs3`, `peppercarrot.apk` and `peppercarrot.jar`.

use std::{path::PathBuf, time::Duration};

use engines::{CloudStream, DartSources, Extensions, Java, Kind, Needs};
use serde_json::{Value, json};

const LIMIT: Duration = Duration::from_secs(90);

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

/// These answers are JSON inside a string.
fn parsed(answer: engines::Result<Value>) -> Value {
    let answer = answer.unwrap();
    serde_json::from_str(answer.as_str().unwrap()).unwrap()
}

#[test]
#[ignore = "needs the internet and the engine files"]
fn cloudstream_finds_a_film_on_the_internet_archive() {
    let data = tempfile::tempdir().unwrap();
    let (engine, _events) = CloudStream::start(
        &java(),
        &file("CLOUDSTREAM_ENGINE"),
        data.path(),
        needs(512),
    )
    .unwrap();
    let plugin = file("SOURCES").join("InternetArchiveProvider.cs3");
    let loaded = engine
        .call("loadPlugin", json!({ "path": plugin }), LIMIT)
        .unwrap();
    let provider = &loaded["providers"][0]["name"];
    let search = json!({ "provider": provider, "query": "night of the living dead", "page": 1 });
    let found = engine.call("search", search, LIMIT).unwrap();
    // The archive holds recordings and books as well.
    let films = found["items"].as_array().unwrap();
    let film = films.iter().find(|item| item["type"] == "Movie").unwrap();
    println!("found: {film}");
    let load = json!({ "provider": provider, "url": film["url"] });
    let page = engine.call("load", load, LIMIT).unwrap();
    println!("page: {} {}", page["name"], page["type"]);
    let data = page["dataUrl"]
        .as_str()
        .map_or_else(|| page["episodes"][0]["data"].clone(), Value::from);
    let links = json!({ "provider": provider, "data": data, "timeoutMs": 60000 });
    let links = engine.call("loadLinks", links, LIMIT).unwrap();
    println!("link: {}", links["links"][0]);
    assert!(
        links["links"][0]["url"]
            .as_str()
            .unwrap()
            .starts_with("https://")
    );
}

#[test]
#[ignore = "needs the internet and the engine files"]
fn mihon_reads_pepper_and_carrot() {
    let data = tempfile::tempdir().unwrap();
    let engine =
        Extensions::start(&java(), &file("EXTENSION_ENGINE"), data.path(), needs(768)).unwrap();
    // New extensions come with a ready-made jar. The engine uses it when it lies
    // beside the APK, and can't convert these APKs by itself.
    let apk = data.path().join("peppercarrot.apk");
    for name in ["peppercarrot.apk", "peppercarrot.jar"] {
        std::fs::copy(file("SOURCES").join(name), data.path().join(name)).unwrap();
    }
    let call = |method, args| engine.call(Kind::Mihon, method, args);
    call("installExtension", json!({ "apkPath": apk })).unwrap();
    let sources = parsed(call("listSources", json!({})));
    println!("source: {}", sources[0]);
    let id = &sources[0]["id"];
    let popular = parsed(call("getPopular", json!({ "sourceId": id, "page": 1 })));
    println!("found: {}", popular[0]);
    let url = &popular[0]["url"];
    let chapters = parsed(call("getChapters", json!({ "sourceId": id, "url": url })));
    println!(
        "{} chapters, first {}",
        chapters.as_array().unwrap().len(),
        chapters[0]
    );
    let chapter = &chapters[0]["url"];
    let pages = parsed(call("getPages", json!({ "sourceId": id, "url": chapter })));
    println!(
        "{} pages, first {}",
        pages.as_array().unwrap().len(),
        pages[0]
    );
    assert!(!pages.as_array().unwrap().is_empty());
}

#[test]
#[ignore = "needs the internet and the engine files"]
fn dart_source_finds_a_film_on_the_internet_archive() {
    let helper = DartSources::start(&file("DART_HELPER"), None).unwrap();
    let code = include_str!("internet_archive.dart");
    let source = json!({ "id": 1, "name": "Internet Archive", "baseUrl": "https://archive.org" });
    helper.load("ia", code, source, json!({})).unwrap();
    let call = |operation, arguments| helper.call("ia", operation, arguments, LIMIT).unwrap();
    let found = call("search", json!(["night of the living dead", 1]));
    println!("found: {}", found["list"][0]);
    let film = call("getDetail", json!([found["list"][0]["link"]]));
    let videos = call("getVideoList", json!([film["chapters"][0]["url"]]));
    println!("link: {}", videos[0]);
    assert!(videos[0]["url"].as_str().unwrap().ends_with(".mp4"));
}
