use std::sync::atomic::AtomicBool;

use account::{
    cloud::{Cloud, fake},
    secrets::SecretFile,
};

use super::*;
use crate::{
    fake::{Pages, website},
    shelf::test_shelf,
};

struct Setup {
    site: String,
    pages: Pages,
}

struct Device {
    stremio: Stremio,
    _folders: [tempfile::TempDir; 2],
}

fn device() -> Device {
    let (shelf, folder) = test_shelf();
    let secrets = tempfile::tempdir().unwrap();
    let store = Arc::new(SecretFile::new(secrets.path().join("secrets")));
    Device {
        stremio: Stremio::new(shelf, Http::with_limit("test", WAIT), store),
        _folders: [folder, secrets],
    }
}

fn manifest(name: &str, more: Value) -> String {
    let mut manifest = json!({ "id": format!("org.{name}"), "name": name, "version": "1.0.0" });
    let more = more.as_object().unwrap().clone();
    manifest.as_object_mut().unwrap().extend(more);
    manifest.to_string()
}

impl Setup {
    /// An addon with everything, one that only has links, and one for subtitles.
    fn new() -> Self {
        let (site, pages) = website();
        pages.set("/all/manifest.json", manifest("All", json!({
            "types": ["movie", "series"], "logo": "logo.png",
            "resources": ["catalog", { "name": "meta", "types": ["series", "movie"], "idPrefixes": ["tt", "x"] }, "stream"],
            "catalogs": [
                { "type": "series", "id": "top", "name": "Top", "extra": [{ "name": "search" }, { "name": "skip" }] },
                { "type": "movie", "id": "top", "name": "Top", "extraSupported": ["search"] },
                { "type": "series", "id": "genre", "name": "By genre",
                  "extra": [{ "name": "genre", "isRequired": true, "options": ["Sci & Fi"] }] },
                { "type": "series", "id": "broken", "name": "Broken" },
            ],
            "behaviorHints": { "configurable": true },
        })));
        let titles = json!({ "metas": [
            { "id": "tt1", "type": "series", "name": "One", "poster": "https://p/1", "logo": "https://l/1" },
            { "id": "x:5", "type": "series", "name": "Own" }, { "id": "tt1", "name": "One" }, { "name": "no id" }, null,
        ] });
        pages.set("/all/catalog/series/top.json", titles.to_string());
        pages.set(
            "/all/catalog/movie/top.json",
            json!({ "metas": [] }).to_string(),
        );
        pages.set(
            "/all/catalog/series/top/skip=100.json",
            json!({ "metas": [{ "id": "tt2", "name": "Two" }] }).to_string(),
        );
        pages.set(
            "/all/catalog/series/genre/genre=Sci%20%26%20Fi.json",
            titles.to_string(),
        );
        pages.set(
            "/all/catalog/series/top/search=a%2Fb%20c.json",
            titles.to_string(),
        );
        pages.set("/all/meta/series/tt1.json", json!({ "meta": {
            "id": "tt1", "type": "series", "name": "One", "releaseInfo": "2019–2021", "moviedb_id": 77, "genres": ["Drama"],
            "videos": [
                { "id": "tt1:1:1", "name": "First", "season": 1, "episode": 1, "released": "2019-01-01" },
                { "id": "tt1:1:2", "season": 1, "episode": 2.0,
                  "streams": [{ "url": "https://in.line/a.mp4" }] },
                { "title": "no id" },
            ] } }).to_string());
        pages.set("/all/stream/series/tt1%3A1%3A2.json", json!({ "streams": [
            { "url": "https://v/1.m3u8", "name": "A", "title": "1080p WEB", "behaviorHints": {
                "proxyHeaders": { "request": { "Referer": "r", "n": 5 } }, "bingeGroup": "g" } },
            { "url": "https://v/1.m3u8", "name": "again", "behaviorHints": { "proxyHeaders": { "request": { "Referer": "r" } } } },
            { "infoHash": "ABCDEF0123456789ABCDEF0123456789ABCDEF01", "fileIdx": 3, "sources": ["tracker:udp://t:1", "dht:x"] },
            { "url": "magnet:?xt=urn:btih:abcdef0123456789abcdef0123456789abcdef02&tr=https%3A%2F%2Ft&so=2" },
            { "infoHash": "short" }, { "infoHash": "ABCDEF0123456789ABCDEF0123456789ABCDEF01", "fileIdx": -1 },
            { "ytId": "abc" }, { "externalUrl": "https://page" }, { "url": "file:///etc/passwd" }, 7,
        ] }).to_string());
        pages.set(
            "/links/secret-key/manifest.json",
            manifest(
                "Links",
                json!({
            "types": ["series"], "idPrefixes": ["tt"], "resources": ["stream"] }),
            ),
        );
        pages.set(
            "/subs/manifest.json",
            manifest("Subs", json!({ "resources": ["subtitles"] })),
        );
        pages.set("/subs/subtitles/series/tt1%3A1%3A2/filename=a%20b.mkv&videoSize=5.json", json!({ "subtitles": [
            { "url": "https://s/1.SRT", "lang": "eng" }, { "url": "https://s/1.SRT", "lang": "eng" }, { "url": "https://s/2" },
        ] }).to_string());
        Self { site, pages }
    }

    fn link(&self, name: &str) -> String {
        format!("{}/{name}/manifest.json", self.site)
    }
}

/// Made with the mobile app's code and the real Dart.
#[test]
fn links_are_written_exactly_as_on_the_phones() {
    for (link, expected) in [
        ("https://a.b/manifest.json", "https://a.b"),
        ("https://A.B:443/", "https://a.b"),
        ("stremio://a.b/x/manifest.json", "https://a.b/x"),
        ("http://a.b:8080/x//y/manifest.json", "http://a.b:8080/x/y"),
        (
            "https://t.s/providers=yts,eztv|sort=quality size|key='a\"b'/manifest.json",
            "https://t.s/providers=yts,eztv%7Csort=quality%20size%7Ckey='a%22b'",
        ),
        (
            "https://a.b/%7B%22k%22%3A%22v%2Fw%22%7D/manifest.json",
            "https://a.b/%7B%22k%22:%22v%2Fw%22%7D",
        ),
        (
            "https://a.b/{\"a\":\"b\"}/manifest.json",
            "https://a.b/%7B%22a%22:%22b%22%7D",
        ),
        (
            "https://a.b/ü/%c3%bc/manifest.json",
            "https://a.b/%C3%BC/%C3%BC",
        ),
        (
            "https://a.b/x/manifest.json?k=a|b c&q='z'&p=%41%2f%7c",
            "https://a.b/x?k=a%7Cb%20c&q='z'&p=A%2F%7C",
        ),
        ("https://a.b?k=1", "https://a.b?k=1"),
        ("https://a.b/manifest.json?k=1#f", "https://a.b?k=1"),
        (
            "https://a.b/a%20b+c!$&()*;:@~/manifest.json",
            "https://a.b/a%20b+c!$&()*;:@~",
        ),
        ("https://a.b/x/manifest.json/", "https://a.b/x"),
        (
            "https://a.b/a^b`c[d]\\e/manifest.json",
            "https://a.b/a%5Eb%60c%5Bd%5D/e",
        ),
        ("https://a.b/x/../y/manifest.json", "https://a.b/y"),
        (
            "https://a.b/q?x={\"a\":1}&y=ü[]",
            "https://a.b/q?x=%7B%22a%22:1%7D&y=%C3%BC%5B%5D",
        ),
        ("https://a.b/%zz/x", "https://a.b/%25zz/x"),
    ] {
        assert_eq!(normalize(link).unwrap(), expected, "{link}");
    }
    let link = Ref {
        addon: "a b/ü~!*'()".into(),
        kind: "x&y=z+".into(),
        item: "tt1".into(),
        video: Some("tt1:1:2".into()),
    };
    let text =
        "stremio://ref?v=1&i=a+b%2F%C3%BC~%21%2A%27%28%29&t=x%26y%3Dz%2B&m=tt1&e=tt1%3A1%3A2";
    assert_eq!(link.encode(), text);
    assert_eq!(Ref::read(text), Some(link));
    for wrong in [
        "stremio://ref?v=2&i=a&t=b&m=c",
        "stremio://ref?v=1&i=a&t=b",
        "https://ref?v=1&i=a&t=b&m=c",
    ] {
        assert_eq!(Ref::read(wrong), None);
    }
}

#[test]
fn addons_give_rows_titles_links_and_subtitles() {
    let setup = Setup::new();
    let device = device();
    let stremio = &device.stremio;
    let all = stremio.install(MAIN, &setup.link("all")).unwrap();
    assert!(matches!(
        stremio.install(MAIN, &setup.link("all")),
        Err(Error::Known)
    ));
    assert!(stremio.install(MAIN, &setup.link("nothing")).is_err());
    stremio
        .install(MAIN, &setup.link("links/secret-key"))
        .unwrap();
    stremio.install(MAIN, &setup.link("subs")).unwrap();
    assert_eq!(all.logo, Some(format!("{}/all/logo.png", setup.site)));

    let home = stremio.home(MAIN).unwrap();
    let titles: Vec<&str> = home
        .iter()
        .map(|(shown, _)| shown.row.title.as_str())
        .collect();
    // The empty row is left out, and the broken one says why.
    assert_eq!(titles, ["Top · Series", "Broken"]);
    assert!(home[0].1.is_none() && home[1].1.is_some());
    let items = &home[0].0.row.items;
    assert_eq!(items.len(), 2);
    assert_eq!(items[0].id, "series:tt1");
    assert_eq!(items[1].id, format!("series:{}:x:5", all.id));
    assert_eq!(items[0].imdb_id.as_deref(), Some("tt1"));
    let catalog = &home[0].0.catalog;
    assert_eq!(
        stremio.browse(&all.id, catalog, None, 2).unwrap()[0].title,
        "Two"
    );
    assert_eq!(
        stremio
            .browse(&all.id, &all.catalogs[2], None, 1)
            .unwrap()
            .len(),
        2
    );
    assert!(
        stremio
            .browse(&all.id, &all.catalogs[1], None, 2)
            .unwrap()
            .is_empty()
    );
    let found = stremio.search(MAIN, "a/b c").unwrap();
    assert_eq!(
        found.iter().filter(|(_, failed)| failed.is_none()).count(),
        1
    );
    stremio.show_catalog(&all.id, catalog, false).unwrap();
    assert_eq!(stremio.home(MAIN).unwrap().len(), 1);

    let detail = stremio.detail(MAIN, &items[0].url).unwrap();
    assert_eq!(
        (detail.id.as_str(), detail.year.as_deref()),
        ("series:tt1", Some("2019"))
    );
    assert_eq!((detail.tmdb_id, detail.tmdb_is_tv), (Some(77), true));
    assert_eq!(detail.episodes.len(), 2);
    assert_eq!(detail.episodes[1].title, "Episode 2");
    assert!(stremio.detail(MAIN, &items[1].url).is_err());

    let answers = Mutex::new(Vec::new());
    let keep = |links: Links| answers.lock().unwrap().push(links);
    stremio
        .links(MAIN, &detail.episodes[1].url, &AtomicBool::new(false), keep)
        .unwrap();
    let answers = answers.into_inner().unwrap();
    let of = |name: &'static str| answers.iter().filter(move |links| links.name == name);
    assert_eq!(
        of("All").count(),
        2,
        "the links inside the episode come first"
    );
    let failed = of("Links")
        .next()
        .unwrap()
        .links
        .as_ref()
        .unwrap_err()
        .to_string();
    assert!(
        !failed.contains("secret-key") && !failed.contains("127.0.0.1"),
        "{failed}"
    );
    let links = of("All").nth(1).unwrap().links.as_ref().unwrap();
    assert_eq!(links.len(), 3);
    let video = links[0].video("All").unwrap();
    assert_eq!(
        (video.quality.as_deref(), video.label.as_deref()),
        (Some("1080p"), Some("A · 1080p WEB"))
    );
    assert_eq!(video.headers.unwrap().len(), 1);
    let torrent = links[1].video("All").unwrap();
    assert_eq!(torrent.torrent_file_index, Some(3));
    assert_eq!(
        torrent.url,
        "magnet:?xt=urn:btih:abcdef0123456789abcdef0123456789abcdef01&tr=udp%3A%2F%2Ft%3A1"
    );
    assert_eq!(links[2].video("All").unwrap().torrent_file_index, Some(2));

    let playing = Stream {
        file_name: Some("a b.mkv".into()),
        video_size: Some(5),
        ..links[0].clone()
    };
    let subtitles = stremio
        .subtitles(MAIN, &detail.episodes[1].url, Some(&playing))
        .unwrap();
    assert_eq!(subtitles.len(), 1);
    assert_eq!(subtitles[0].format.as_deref(), Some("srt"));
}

#[test]
fn the_link_is_never_saved_readable() {
    let setup = Setup::new();
    let device = device();
    let addon = device
        .stremio
        .install(MAIN, &setup.link("links/secret-key"))
        .unwrap();
    let saved = Settings::new(device.stremio.shelf.store()).all("").unwrap();
    let addons = device.stremio.shelf.all_sources::<Value>(KIND).unwrap();
    assert!(!format!("{saved:?}{addons:?}").contains("secret-key"));
    assert!(
        device
            .stremio
            .link(&addon.id)
            .unwrap()
            .contains("secret-key")
    );
    device.stremio.remove(MAIN, &addon.id).unwrap();
    assert!(device.stremio.link(&addon.id).is_err());
}

#[test]
fn an_update_keeps_what_the_person_chose() {
    let setup = Setup::new();
    let device = device();
    let stremio = &device.stremio;
    let all = stremio.install(MAIN, &setup.link("all")).unwrap();
    let links = stremio
        .install(MAIN, &setup.link("links/secret-key"))
        .unwrap();
    stremio.sort(MAIN, &[&links.id]).unwrap();
    stremio.set_on(MAIN, &all.id, false).unwrap();
    setup.pages.set(
        "/all/manifest.json",
        manifest("New", json!({ "resources": ["meta"] })),
    );
    stremio.update(&all.id, None).unwrap();
    setup.pages.remove("/all/manifest.json");
    assert!(stremio.update(&all.id, None).is_err());
    let addons = stremio.addons(MAIN).unwrap();
    let names: Vec<_> = addons
        .iter()
        .map(|addon| (addon.name.as_str(), addon.enabled))
        .collect();
    assert_eq!(names, [("Links", true), ("New", false)]);
}

/// The server's service for addons.
fn service() -> String {
    let (mut version, mut saved) = (0, Value::Null);
    fake::serve(move |request, _, body| {
        assert_eq!(request, "POST /stremio/v1/configuration");
        let mut accepted = true;
        if let Some(expected) = body["expectedVersion"].as_i64() {
            accepted = expected == version;
            if accepted {
                version += 1;
                saved = body["configuration"].clone();
            }
        }
        (
            200,
            json!({ "version": version, "accepted": accepted, "configuration": saved }),
        )
    })
}

#[test]
fn all_devices_of_an_account_have_the_same_addons() {
    let setup = Setup::new();
    let url = service();
    let (http, person) = (Http::new("test"), fake::Person::new("me"));
    let cloud = Cloud::new(&http, &person, &url);
    let (pc, phone) = (device(), device());
    let names = |device: &Device| -> Vec<(String, bool)> {
        let addons = device.stremio.addons(MAIN).unwrap();
        let mut names: Vec<_> = addons
            .into_iter()
            .map(|addon| (addon.name, addon.enabled))
            .collect();
        names.sort();
        names
    };
    let on = |names: &[&str]| -> Vec<(String, bool)> {
        names
            .iter()
            .map(|name| ((*name).to_owned(), true))
            .collect()
    };
    let all = pc.stremio.install(MAIN, &setup.link("all")).unwrap();
    assert!(!pc.stremio.sync(&cloud).unwrap());
    // Both have the same addon under another id, and one that is new.
    let twin = phone.stremio.install(MAIN, &setup.link("all")).unwrap();
    assert_ne!(all.id, twin.id);
    phone.stremio.install(MAIN, &setup.link("subs")).unwrap();
    assert!(phone.stremio.sync(&cloud).unwrap());
    assert!(pc.stremio.sync(&cloud).unwrap());
    assert!(!pc.stremio.sync(&cloud).unwrap(), "nothing is new");
    assert_eq!(names(&pc), on(&["All", "Subs"]));
    assert_eq!(names(&phone), names(&pc));
    // What was saved with the other id still opens.
    assert_eq!(phone.stremio.addon(&twin.id).unwrap().id, all.id);

    // Different changes on both are joined.
    let catalog = all.catalogs[0].clone();
    pc.stremio.show_catalog(&all.id, &catalog, false).unwrap();
    phone.stremio.set_on(MAIN, &all.id, false).unwrap();
    let subs = pc.stremio.addons(MAIN).unwrap();
    let subs = subs.iter().find(|addon| addon.name == "Subs").unwrap();
    phone.stremio.remove(MAIN, &subs.id).unwrap();
    pc.stremio.sync(&cloud).unwrap();
    phone.stremio.sync(&cloud).unwrap();
    pc.stremio.sync(&cloud).unwrap();
    assert_eq!(names(&pc), [("All".into(), false)]);
    assert_eq!(names(&phone), names(&pc));
    assert_eq!(
        phone.stremio.addons(MAIN).unwrap()[0].hidden_catalogs.len(),
        1
    );

    // Installing it again works after the deletion was seen.
    pc.stremio.install(MAIN, &setup.link("subs")).unwrap();
    pc.stremio.sync(&cloud).unwrap();
    phone.stremio.sync(&cloud).unwrap();
    assert_eq!(names(&phone).len(), 2);

    // Another account has its own, and the first one's come back later.
    person.change(Some("you"));
    pc.stremio.use_account("you").unwrap();
    assert_eq!(names(&pc), on(&["Cinemeta"]));
    person.change(Some("me"));
    pc.stremio.use_account("me").unwrap();
    assert_eq!(names(&pc).len(), 2);
}

#[test]
fn a_broken_backup_changes_nothing() {
    let setup = Setup::new();
    let device = device();
    device.stremio.install(MAIN, &setup.link("all")).unwrap();
    let good = device.stremio.export().unwrap();
    let mut wrong_link = good.clone();
    wrong_link["installations"][0]["url"] = "https://other".into();
    let mut wrong_id = good.clone();
    wrong_id["installations"][0]["metadata"]["id"] = "../x".into();
    for wrong in [
        json!({}),
        json!({ "version": 2, "installations": [] }),
        wrong_link,
        wrong_id,
    ] {
        assert!(device.stremio.restore(&wrong, true).is_err());
        assert_eq!(device.stremio.addons(MAIN).unwrap().len(), 1);
    }
    device.stremio.restore(&good, false).unwrap();
    assert_eq!(device.stremio.export().unwrap(), good);
}
