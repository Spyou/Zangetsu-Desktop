use serde_json::json;

use super::*;
use crate::{
    fake::website,
    ground,
    shelf::{MAIN, test_shelf},
};

const OLD: &[u8] = include_bytes!("../../../../../extension-engine/test-extension/test-1.apk");
const NEW: &[u8] = include_bytes!("../../../../../extension-engine/test-extension/test-2.apk");
const ANIYOMI: Flavor = Flavor::Aniyomi;

fn offers(code: i64) -> String {
    json!([{ "name": "Test Show", "pkg": "zangetsu.test", "apk": format!("{code}.apk"),
        "lang": "en", "code": code, "version": format!("1.{code}"), "nsfw": 0,
        "sources": [{ "id": 4242, "name": "Test Show", "lang": "en", "baseUrl": "" }] }])
    .to_string()
}

/// Needs `ENGINES`, a folder with `miwayomi-all.jar`, and Java 21.
#[test]
#[ignore = "needs the engine files"]
fn an_extension_installs_updates_and_survives_a_crash() {
    let (site, pages) = website();
    let (shelf, _folder) = test_shelf();
    let all = Extensions::new(ground(shelf));
    pages.set("/index.min.json", offers(1));
    pages.set("/apk/1.apk", OLD);
    pages.set("/apk/2.apk", NEW);
    pages.set("/apk/3.apk", b"PK but not an extension".to_vec());

    let link = format!("{site}/index.min.json");
    let offer = all.add_repo(MAIN, ANIYOMI, &link).unwrap().remove(0);
    all.install(MAIN, ANIYOMI, &site, &offer).unwrap();
    all.set_on(MAIN, ANIYOMI, "zangetsu.test", false).unwrap();

    let source = all.open(ANIYOMI, 4242).unwrap();
    assert_eq!(source.about.website, "https://show.invalid");
    // Its latest shows always fail, and the page is still there.
    let home = source.home().unwrap();
    assert_eq!((home.len(), home[0].items.len()), (1, 1));
    let item = &home[0].items[0];
    assert_eq!((&*item.title, &*item.source_id), ("Popular 1", "ani:4242"));
    assert_eq!(item.genres, ["Action", "Comedy"]);
    assert_eq!(item.cover_headers.as_ref().unwrap()["x-ani-src"], "4242");
    let detail = source.detail(&item.url).unwrap();
    assert_eq!(
        (&*detail.title, detail.status),
        ("About 1", MediaStatus::Ongoing)
    );
    let ids: Vec<_> = detail.episodes.iter().map(|episode| &*episode.id).collect();
    assert_eq!(ids, ["ep-1.1", "ep-2.1"]);
    // The second one only gets its address when it is asked for.
    let videos = source.videos(&detail.episodes[0].url).unwrap();
    assert_eq!(videos[0].kind, AudioKind::Sub);
    assert_eq!(videos[0].container, Container::Hls);
    assert_eq!(videos[1].url, "https://show.invalid/b.mp4");
    assert_eq!(videos[1].kind, AudioKind::Dub);
    assert_eq!(videos[1].quality.as_deref(), Some("720p"));
    assert!(source.settings().unwrap().is_empty());

    // Broken files change nothing.
    let title = || {
        let source = all.open(ANIYOMI, 4242).unwrap();
        source.search("x", 1, None).unwrap().remove(0).title
    };
    pages.set("/index.min.json", offers(3));
    all.refresh_repo(ANIYOMI, &site).unwrap();
    let (repo, broken) = all.updates(MAIN, ANIYOMI).unwrap().remove(0);
    assert!(all.update(ANIYOMI, &repo, &broken).is_err());
    assert_eq!(title(), "x 1");
    assert_eq!(all.updates(MAIN, ANIYOMI).unwrap().len(), 1);

    pages.set("/index.min.json", offers(2));
    all.refresh_repo(ANIYOMI, &site).unwrap();
    let (repo, offer) = all.updates(MAIN, ANIYOMI).unwrap().remove(0);
    all.update(ANIYOMI, &repo, &offer).unwrap();
    assert_eq!(title(), "x 2");
    assert!(all.updates(MAIN, ANIYOMI).unwrap().is_empty());
    assert!(!all.installed(MAIN, ANIYOMI).unwrap()[0].on);

    // A source that ends the whole engine fails, and the next question works.
    let source = all.open(ANIYOMI, 4242).unwrap();
    assert!(source.search("crash", 1, None).is_err());
    assert_eq!(title(), "x 2");
    assert!(all.broken().is_empty());

    all.uninstall(MAIN, ANIYOMI, "zangetsu.test").unwrap();
    assert!(all.open(ANIYOMI, 4242).is_err());
    let folder = all.ground.shelf.folder(Kind::Aniyomi);
    assert_eq!(std::fs::read_dir(folder).unwrap().count(), 0);
}

#[test]
fn reads_names_of_videos_and_chapters() {
    for (title, kind, rest) in [
        ("Dub - 1080p", AudioKind::Dub, Some("1080p")),
        (
            "1080p [Hard-Sub] Server 2",
            AudioKind::Sub,
            Some("1080p - Server 2"),
        ),
        ("Dublin 720p", AudioKind::Unknown, Some("Dublin 720p")),
        ("RAW", AudioKind::Raw, None),
    ] {
        assert_eq!(audio(Some(title.into())), (kind, rest.map(str::to_owned)));
    }
    for (name, number) in [
        ("Vol. 2 Chapter 12.5: x", Some(12.5)),
        ("Ch.7", Some(7.)),
        ("3 - Dream", Some(3.)),
        ("#4 in 2020", Some(4.)),
        ("Special", None),
    ] {
        assert_eq!(chapter_number(name), number, "{name}");
    }
    assert_eq!(from_key("mihon:-5"), Some((Flavor::Mihon, -5)));
    assert_eq!(from_key(&key(ANIYOMI, 7)), Some((ANIYOMI, 7)));
    assert_eq!(from_key("cs:x"), None);
}
