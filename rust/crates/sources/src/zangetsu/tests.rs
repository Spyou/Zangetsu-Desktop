use super::*;
use crate::{
    fake::website,
    shelf::{MAIN, test_shelf},
};

const CODE: &str = r#"
function getInfo() { return { name: 'A', type: 'anime' }; }
function search(q) { return [
    { id: 5, title: q, url: '/a' }, { title: 'no url' }, { title: 'B', url: '/b', type: 'movie' }]; }
function getHome() { return [
    { title: ' Top ', id: 'top', items: search('x') }, { title: '', items: [] }, { title: 'New', items: null }]; }
function getHomePage(id, page) { return { items: [{ title: id + page, url: '/p' }] }; }
function getDetail(url) { return { id: 'a', title: 'A', url: url, chapters: [
    { url: '/1', number: '1.5', name: 'One' }, null] }; }
function getChapters() { return [{ id: 3, title: 'C', url: '/c', number: 2 }]; }
function getVideoSources(url, fast) { return [{ url: 'https://v' + url + fast, container: 'hls', headers: { a: 'b' } }]; }
function getPages() { return ['https://p/1', { url: 'https://p/2', headers: { r: 'x' } }]; }
function getChapterContent() { return '<p>Hi</p>'; }
function getSettings() { return [{ key: 'server', value: __settings[__SOURCE_ID].server }]; }
"#;

fn manifest(version: &str, file: &str) -> String {
    json!({ "name": "Repo", "sources": [
        { "id": " a ", "name": "A", "version": version, "file": file, "nsfw": true },
        { "name": "no id", "file": "x" },
    ] })
    .to_string()
}

#[test]
fn installs_asks_updates_and_removes_a_source() {
    let (site, pages) = website();
    let (shelf, _folder) = test_shelf();
    let sources = Sources::new(shelf, Http::new("test"), Arc::default());
    let link = format!("{site}/r/index.json");
    assert!(sources.add_repo(MAIN, "not a link").is_err());
    pages.set("/r/index.json", "<html>");
    assert!(matches!(
        sources.add_repo(MAIN, &link),
        Err(Error::Wrong(_))
    ));
    pages.set("/r/index.json", manifest("1.9", "js/a.js"));
    let repo = sources.add_repo(MAIN, &format!(" {link} ")).unwrap();
    assert_eq!(repo.sources.len(), 1);
    let offer = &repo.sources[0];
    assert!(sources.install(MAIN, &link, offer).is_err(), "no file yet");
    assert!(sources.installed(MAIN).unwrap().is_empty());
    pages.set("/r/js/a.js", CODE);
    sources.install(MAIN, &link, offer).unwrap();

    let source = sources.open(&link, "a").unwrap();
    let found = source.search("Q", 1).unwrap();
    assert_eq!(found.len(), 2, "the one without an address is left out");
    assert_eq!(
        (found[0].id.as_str(), found[0].source_id.as_str()),
        ("5", "a")
    );
    assert_eq!(
        (found[0].kind, found[1].kind),
        (MediaType::Anime, MediaType::Movie)
    );
    let home = source.home(Audio::Sub).unwrap().unwrap();
    assert_eq!(
        (home.len(), home[0].title.as_str(), home[0].items.len()),
        (2, "Top", 2)
    );
    assert_eq!(
        (home[0].more.as_deref(), &home[1].more),
        (Some("top"), &None)
    );
    assert_eq!(
        source.home_page("top", 2, Audio::Dub).unwrap()[0].title,
        "top2"
    );
    let detail = source.detail("/a", Audio::Sub).unwrap();
    assert_eq!(detail.episodes.len(), 1);
    assert_eq!(
        (detail.episodes[0].number, detail.episodes[0].title.as_str()),
        (Some(1.5), "One")
    );
    assert_eq!(source.episodes("/a", Audio::Sub).unwrap()[0].id, "3");
    let video = &source.videos("/1", true).unwrap()[0];
    assert_eq!(video.url, "https://v/1true");
    assert_eq!(
        source.pages("/c").unwrap()[1].headers.as_ref().unwrap()["r"],
        "x"
    );
    assert_eq!(source.text("/c").unwrap(), "<p>Hi</p>");
    assert!(source.popular(1, Audio::Sub).is_err());
    sources
        .save_settings(&link, "a", &json!({ "server": 2 }))
        .unwrap();
    assert_eq!(source.settings_fields().unwrap()[0]["value"], 2);

    // A broken update keeps the old version, and a source that is off stays off.
    assert!(sources.updates(MAIN).unwrap().is_empty());
    pages.set("/r/index.json", manifest("1.10", "js/b.js"));
    assert!(sources.refresh_repos(MAIN).unwrap().is_empty());
    let (repo, new) = sources.updates(MAIN).unwrap().remove(0);
    for broken in ["", "function ("] {
        pages.set("/r/js/b.js", broken);
        assert!(sources.update(&repo, &new).is_err());
        assert_eq!(
            sources
                .open(&link, "a")
                .unwrap()
                .search("Q", 1)
                .unwrap()
                .len(),
            2
        );
    }
    sources.set_on(MAIN, &link, "a", false).unwrap();
    pages.set("/r/js/b.js", "function search() { return []; }");
    sources.update(&repo, &new).unwrap();
    let installed = &sources.installed(MAIN).unwrap()[0];
    assert_eq!(
        (installed.data.version.as_str(), installed.on),
        ("1.10", false)
    );
    assert!(
        sources
            .open(&link, "a")
            .unwrap()
            .search("Q", 1)
            .unwrap()
            .is_empty()
    );

    // A repo that is gone keeps what it had.
    pages.remove("/r/index.json");
    assert_eq!(sources.refresh_repos(MAIN).unwrap().len(), 1);
    assert_eq!(sources.repos(MAIN).unwrap()[0].data.sources.len(), 1);
    sources.remove_repo(MAIN, &link).unwrap();
    assert_eq!(sources.installed(MAIN).unwrap().len(), 1);
    sources.uninstall(MAIN, &link, "a").unwrap();
    assert!(matches!(sources.open(&link, "a"), Err(Error::NotInstalled)));
    assert_eq!(sources.running(), 0);
}

#[test]
fn numbers_may_stand_for_texts() {
    let mut value = json!({ "title": 1917, "year": 2019, "genres": ["War", 1],
        "episodes": [{ "title": 1, "number": 2 }] });
    write_numbers(&mut value);
    assert_eq!(
        value,
        json!({ "title": "1917", "year": "2019", "genres": ["War", "1"],
            "episodes": [{ "title": "1", "number": 2 }] })
    );
}
