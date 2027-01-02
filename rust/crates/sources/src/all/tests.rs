use std::sync::Arc;

use account::secrets::SecretFile;
use base::store::Store;
use serde_json::json;

use super::*;
use crate::{fake::website, shelf::MAIN};

fn all(folder: &std::path::Path) -> All {
    let folders = Folders {
        files: folder.join("files"),
        data: folder.join("data"),
        programs: std::env::var_os("ENGINES").unwrap_or_default().into(),
    };
    let secrets = Arc::new(SecretFile::new(folder.join("secrets")));
    let store = Arc::new(Store::in_memory().unwrap());
    All::new(store, secrets, folders, "test", |_| {}).unwrap()
}

#[test]
fn says_what_a_link_is_for() {
    for (file, kind) in [
        (json!({ "pluginLists": [] }), Some(Kind::CloudStream)),
        (json!({ "scrapers": [] }), Some(Kind::Nuvio)),
        (json!({ "id": "a", "resources": [] }), Some(Kind::Stremio)),
        (json!({ "sources": [] }), Some(Kind::Zangetsu)),
        (json!([{ "sourceCodeUrl": "x" }]), Some(Kind::Mangayomi)),
        (
            json!([{ "pkg": "eu.kanade.tachiyomi.animeextension.en.x" }]),
            Some(Kind::Aniyomi),
        ),
        (
            json!({ "extensionList": { "extensions": [{ "packageName": "a.extension.x" }] } }),
            Some(Kind::Mihon),
        ),
        (
            json!([{ "id": "a", "site": "b", "url": "c" }]),
            Some(Kind::LnReader),
        ),
        (json!({ "name": "x" }), None),
        (json!([]), None),
    ] {
        assert_eq!(kind_of(file.to_string().as_bytes()), kind, "{file}");
    }
}

#[test]
fn a_backup_brings_sources_back_for_the_right_profiles() {
    let (site, pages) = website();
    let repo = format!("{site}/repo/index.json");
    let offer = |id: &str| json!({ "id": id, "name": id, "file": format!("{id}.js") });
    let list = json!({ "sources": [offer("a"), offer("b"), offer("gone")] });
    pages.set("/repo/index.json", list.to_string());
    for id in ["a", "b", "gone"] {
        pages.set(&format!("/repo/{id}.js"), "function search() { return [] }");
    }
    let (old_folder, new_folder) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (old, new) = (all(old_folder.path()), all(new_folder.path()));
    for who in [MAIN, "kid"] {
        assert_eq!(old.add(who, &repo).unwrap(), Kind::Zangetsu);
    }
    let offers = old.zangetsu.repos(MAIN).unwrap().remove(0).data.sources;
    old.zangetsu.install(MAIN, &repo, &offers[0]).unwrap();
    old.zangetsu.install("kid", &repo, &offers[1]).unwrap();
    old.zangetsu.install(MAIN, &repo, &offers[2]).unwrap();
    old.zangetsu.set_on("kid", &repo, "b", false).unwrap();
    old.shelf.set_uses_main("guest", true).unwrap();
    let chosen = json!({ "server": "2" });
    old.zangetsu.save_settings(&repo, "a", &chosen).unwrap();

    let backup = old.backup().unwrap();
    assert_eq!(backup["jsRepoUrls"], json!([repo]));
    let key = format!("{repo}::b");
    assert_eq!(
        backup["profileSources"]["owners"]["js"][&key],
        json!(["kid"])
    );
    assert_eq!(backup["profileSources"]["off"]["js"][&key], json!(["kid"]));

    pages.remove("/repo/gone.js");
    let failed = new.restore(MAIN, &backup, |_| {}).unwrap();
    assert_eq!(failed, ["gone"]);
    let ids = |who: &str| -> Vec<(String, bool)> {
        let installed = new.zangetsu.installed(who).unwrap().into_iter();
        installed.map(|source| (source.id, source.on)).collect()
    };
    assert_eq!(ids(MAIN), [("a".into(), true)]);
    assert_eq!(ids("kid"), [("b".into(), false)]);
    assert!(new.shelf.uses_main("guest"));
    assert_eq!(new.zangetsu.settings("a"), chosen);

    // Backups from before there were profiles go to who restores them.
    let third_folder = tempfile::tempdir().unwrap();
    let third = all(third_folder.path());
    let mut backup = backup;
    backup.as_object_mut().unwrap().remove("profileSources");
    third.restore("kid", &backup, |_| {}).unwrap();
    assert_eq!(third.zangetsu.installed("kid").unwrap().len(), 2);
    assert!(third.zangetsu.installed(MAIN).unwrap().is_empty());
}
