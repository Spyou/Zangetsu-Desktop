use serde_json::json;

use super::*;
use crate::{
    fake::website,
    ground,
    shelf::{MAIN, test_shelf},
};

const FILE: &[u8] =
    include_bytes!("../../../../../cloudstream-engine/engine/test-fixtures/SkyStreamTest.cs3");

#[test]
fn ids_are_the_same_as_on_the_phones() {
    // Java: Integer.toHexString("https://a.test/Repo.json".toLowerCase().hashCode())
    assert_eq!(tag("https://a.test/Repo.json"), "bfe072a3");
}

#[test]
fn links_become_videos() {
    let link = json!({ "url": "https://a.test/x?y=.mp4", "name": "A", "type": "M3U8",
        "quality": 400, "referer": "https://b.test", "headers": { "Origin": "o" },
        "drm": { "kid": "k", "key": "s" } });
    let found = video(&link).unwrap();
    assert_eq!((found.container, found.quality), (Container::Hls, None));
    assert_eq!(found.headers.unwrap()["Referer"], "https://b.test/");
    assert_eq!(found.drm, Some(("k".into(), "s".into())));
    let magnet = json!({ "url": "magnet:?xt=1", "quality": 1080, "referer": "https://b.test/x" });
    let magnet = video(&magnet).unwrap();
    assert_eq!(magnet.container, Container::Torrent);
    assert_eq!(
        (magnet.quality.as_deref(), magnet.headers),
        (Some("1080p"), None)
    );
    assert!(video(&json!({ "url": "Ok" })).is_none());
}

fn first_button(node: &Value) -> Option<i64> {
    if node["tappable"] == true {
        return node["id"].as_i64();
    }
    node["children"].as_array()?.iter().find_map(first_button)
}

/// Needs `ENGINES`, a folder with `cloudstream`, and Java 21.
#[test]
#[ignore = "needs the engine files"]
fn an_extension_installs_plays_and_updates() {
    let (site, pages) = website();
    let (shelf, _folder) = test_shelf();
    let (sender, events) = mpsc::channel();
    let all = CloudStream::new(ground(shelf), move |event| {
        let _ = sender.send(event);
    });
    let list = |version: i64, file: &str| {
        json!([{ "internalName": "Test", "name": "Test", "version": version, "url": file,
            "tvTypes": ["Movie"] }, { "internalName": "Test", "version": 0, "url": "old.cs3" }])
        .to_string()
    };
    let repo = format!("{site}/repo/repo.json");
    pages.set(
        "/repo/repo.json",
        json!({ "name": "Mine", "pluginLists": ["plugins.json"] }).to_string(),
    );
    pages.set("/repo/plugins.json", list(1, "test.cs3"));
    pages.set("/repo/test.cs3", FILE);
    pages.set("/repo/broken.cs3", "PK no");
    let offers = all.add_repo(MAIN, &repo).unwrap();
    assert_eq!((&*offers.name, offers.plugins.len()), ("Mine", 1));
    all.install(MAIN, &repo, &offers.plugins[0]).unwrap();
    all.set_on(MAIN, &repo, "Test", false).unwrap();

    let sources = all.sources().unwrap();
    let source = &sources[0];
    assert_eq!(source.key, format!("cs:{}", source.provider.name));
    let home = source.home().unwrap();
    let item = &home[0].items[0];
    let (detail, _) = source.detail(&item.url, false).unwrap();
    assert_eq!(detail.title, "Test Movie");
    assert_eq!(detail.episodes.len(), 1);

    // This one asks which server to use, in a window of its own.
    let mut early = 0;
    let videos = std::thread::scope(|scope| {
        let videos = scope.spawn(|| {
            source
                .videos(&detail.episodes[0].url, |_| {
                    early += 1;
                    true
                })
                .unwrap()
        });
        while !videos.is_finished() {
            let Ok(Event::Window { session, windows }) =
                events.recv_timeout(Duration::from_millis(100))
            else {
                continue;
            };
            let window = windows.as_array().and_then(|windows| windows.last());
            if let Some(button) = window.and_then(|window| first_button(&window["root"])) {
                let _ = all.press(session, button, "click", &Value::Null);
            }
        }
        videos.join().unwrap()
    });
    assert!(!videos.is_empty());
    assert_eq!(early, videos.len());
    assert!(videos[0].url.starts_with("http"), "{}", videos[0].url);

    // A broken file changes nothing.
    let update = |version, file| {
        pages.set("/repo/plugins.json", list(version, file));
        all.refresh_repo(&repo).unwrap();
        let (repo, plugin) = all.updates(MAIN).unwrap().remove(0);
        all.update(&repo, &plugin)
    };
    assert!(update(2, "broken.cs3").is_err());
    assert!(!source.home().unwrap().is_empty());
    update(3, "test.cs3").unwrap();
    assert!(!source.home().unwrap().is_empty());
    let installed = all.installed(MAIN).unwrap();
    assert_eq!(
        (installed[0].data.about.version, installed[0].on),
        (3, false)
    );
    assert!(all.broken().is_empty());

    all.uninstall(MAIN, &repo, "Test").unwrap();
    assert!(all.sources().unwrap().is_empty());
    let folder = all.ground.shelf.folder(KIND);
    assert_eq!(std::fs::read_dir(folder).unwrap().count(), 0);
}
