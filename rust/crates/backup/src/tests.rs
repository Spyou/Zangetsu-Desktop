use std::sync::{Arc, Mutex};

use account::{
    cloud::{Cloud, fake},
    profiles::Profile,
};
use base::{
    http::Http,
    models::{MediaItem, MediaType, WatchStatus},
};
use library::{
    Library, Who,
    history::{Kind, Read, Watched},
    list::{scoped, short},
    marks::Mark,
    undo::Before,
};

use super::*;

/// A PC with its own data. Runs the test with everything a backup needs.
fn on_a_pc<T>(owner: Option<&str>, test: impl FnOnce(&Backups<'_>, &Cloud<'_>) -> T) -> T {
    let http = Http::new("test");
    let person = fake::Person::new("x");
    person.change(owner);
    let saved = Arc::new(Mutex::new(Value::Null));
    let url = fake::serve(move |request, _, body| {
        if request.starts_with("POST /backups") {
            *saved.lock().unwrap() = body.clone();
            return (201, Value::Null);
        }
        if request.starts_with("GET /backups") {
            let row = saved.lock().unwrap().clone();
            return (
                200,
                if row.is_null() {
                    json!([])
                } else {
                    json!([row])
                },
            );
        }
        (503, json!({}))
    });
    let cloud = Cloud::new(&http, &person, &url);
    let store = Arc::new(Store::in_memory().unwrap());
    let profiles = Profiles::new(&store, &cloud);
    let backups = Backups {
        store: store.clone(),
        profiles: &profiles,
    };
    test(&backups, &cloud)
}

fn library(backups: &Backups<'_>, profile: &str) -> Library {
    let who = Who {
        owner: backups.profiles.owner(),
        profile: profile.into(),
    };
    Library::new(backups.store.clone(), who)
}

fn everything() -> BTreeSet<Part> {
    Part::ALL.into()
}

/// What a phone writes, with the odd cases of the mobile app.
fn phone_backup() -> Backup {
    let long = format!("https://a.b/{}", "x".repeat(300));
    let long_name = short(&format!("cs:S::{long}::e1"), 255);
    let long_title = short(&format!("cs:S::{long}"), 255);
    let item = |id: &str, title: &str| json!({ "id": id, "title": title, "url": id, "type": "anime", "sourceId": "cs:S", "savedAtMs": 5 });
    let watched = |show: &str, time: i64| {
        json!({ "sourceId": "cs:S", "showId": show, "showTitle": show, "showUrl": show,
            "category": "sub", "episodeId": "e1", "episodeNumber": 1, "episodeUrl": "e1",
            "positionMs": 10, "durationMs": 100, "updatedAt": time })
    };
    let backup = json!({
        "app": "zangetsu", "version": 1, "createdAt": "2026-12-01T10:00:00.000Z",
        "bundles": {
            "library": {
                "myList": [item("1", "One"), item(&long, "Long"), { "id": "bad" }],
                "profileMyList": { "p:kid::cs:S::2": item("2", "Two") },
                "history": [watched("1", 50)],
                "profileHistory": { "p:kid::cs:S::2": watched("2", 60) },
                "readHistory": { "mihon:M::m": {
                    "sourceId": "mihon:M", "showId": "m", "title": "M", "chapterId": "c",
                    "chapterNumber": 2.5, "chapterUrl": "c", "pos": 3, "total": 9,
                    "updatedMs": 70, "type": "novel" } },
                "listStatus": { "cs:S::1": "watching", (long_title.clone()): "completed",
                    "p:kid::cs:S::2": "dropped", "cs:S::nowhere": "paused" },
                "listCategories": {
                    "__categories__": [{ "id": "c1", "name": "Best", "position": 0 }],
                    "cs:S::1": ["c1", "unknown"], (long_title): ["c1"] },
                "resumePositions": {
                    "cs:S::1::e1": { "positionMs": 95, "durationMs": 100 },
                    "cs:S::1::https://x::y": { "positionMs": 7, "durationMs": 100, "markedWatched": true },
                    (long_name): { "positionMs": 33, "durationMs": 100 } },
                "readPositions": {
                    "mihon:M::m::c": { "pos": 3, "total": 9, "sentenceIndex": 4 },
                    "bookmark:h:0123": {} },
                "trackerBindings": { "cs:S::1": { "mal": 5 } },
                "statsActivity": { "2026-12-01": { "e": 4, "c": 1 } },
            },
            "settings": {
                "playback_prefs": { "speed": 1.5, "phoneThing": 1, "posterSize": 3 },
                "theme_prefs": { "accent": 7 },
                "torbox_prefs": { "enabled": true, "cached": true },
                "auth_cache": { "token": "x" },
                "zmode_matches": {
                    "anime:mal:1@cs:S": { "sourceId": "cs:S", "pinned": true },
                    "anime:mal:2@cs:S": { "sourceId": "cs:S", "pinned": false },
                    "label:anime:mal:1": { "title": "One" } },
                "viewer_profiles": {
                    "profiles:local": [{ "id": "default", "name": "Home" }, { "id": "kid", "name": "Kid", "isKids": true }],
                    "profiles:stranger": [{ "id": "s", "name": "Secret" }] },
            },
            "sources": {
                "providers": [{ "name": "z1", "displayName": "Z One", "originRepoUrl": "https://r/z" }],
                "csPlugins": [{ "internalName": "S", "repoUrl": "https://r/c" }],
                "mihonPkgs": ["pkg.m"], "mihonRepoUrls": ["https://r/m"],
                "stremio": { "format": "stremio-password-v1" } },
            "notifications": { "subscriptions": [{ "sourceId": "cs:S", "url": "1" }], "notifications": [] },
        },
    });
    Backup::read(backup.to_string().as_bytes()).unwrap()
}

#[test]
fn the_backup_of_a_phone_comes_back_whole() {
    let backup = phone_backup();
    let counts = backup.counts();
    assert_eq!((counts.sources, counts.repos, counts.list), (3, 1, 4));
    assert_eq!(
        (counts.history, counts.reading, counts.categories),
        (2, 1, 1)
    );
    assert_eq!(
        (counts.positions, counts.matches, counts.followed),
        (3, 2, 1)
    );
    assert_eq!(backup.device(), None);
    on_a_pc(Some("me"), |pc, _| {
        // Twice, because that must change nothing.
        for _ in 0..2 {
            pc.restore(&backup, &everything(), false).unwrap();
        }
        let home = library(pc, "default");
        let list = home.list().unwrap();
        // One of the four was broken, and one belongs to the other profile.
        assert_eq!(list.len(), 2);
        assert_eq!(
            home.status("cs:S", "1").unwrap(),
            Some(WatchStatus::Watching)
        );
        let long = list
            .iter()
            .find(|saved| saved.item.title == "Long")
            .unwrap();
        assert_eq!(long.status, Some(WatchStatus::Completed));
        assert_eq!(home.category_items().unwrap().len(), 2);
        assert_eq!(home.history::<Watched>().unwrap()[0].updated_at, 50);
        assert_eq!(home.history::<Read>().unwrap()[0].chapter_number, Some(2.5));
        let mark = |part: &str| home.mark(Kind::Watch, "cs:S", "1", part).unwrap().unwrap();
        assert_eq!(mark("e1").at, 95);
        assert!(mark("https://x::y").done);
        let mark = home.mark(Kind::Watch, "cs:S", &long.item.id, "e1").unwrap();
        assert_eq!(mark.unwrap().at, 33, "found by its short name");
        let mark = home.mark(Kind::Read, "mihon:M", "m", "c").unwrap().unwrap();
        assert_eq!((mark.at, mark.length, mark.sentence), (3, 9, Some(4)));
        let kid = library(pc, "kid");
        assert_eq!(kid.status("cs:S", "2").unwrap(), Some(WatchStatus::Dropped));
        assert_eq!(kid.history::<Watched>().unwrap().len(), 1);
        assert!(home.is_waiting().unwrap(), "sync sends what was restored");

        let settings = Settings::new(&pc.store);
        assert_eq!(settings.get::<f64>("playback_prefs.speed"), Some(1.5));
        for never in [
            "playback_prefs.phoneThing",
            "playback_prefs.posterSize",
            "theme_prefs.accent",
            "torbox_prefs.enabled",
            "auth_cache.token",
            "zmode_matches.anime:mal:2@cs:S",
        ] {
            assert_eq!(settings.get::<Value>(never), None, "{never}");
        }
        assert!(
            settings
                .get::<Value>("zmode_matches.anime:mal:1@cs:S")
                .is_some()
        );
        // With an account the person decides about the profiles.
        let found: Vec<String> = pc
            .profiles
            .recoverable()
            .into_iter()
            .map(|p| p.name)
            .collect();
        assert_eq!(found, ["Kid"]);
        assert!(len(&pc.waiting_sources()["providers"]) > 0);

        // And all of it goes into our own backup again.
        let ours = pc.make(&everything(), &Value::Null).unwrap();
        let (old, new) = (backup.counts(), ours.counts());
        assert_eq!(
            (
                new.list,
                new.history,
                new.reading,
                new.categories,
                new.positions
            ),
            (3, old.history, old.reading, old.categories, old.positions)
        );
        assert_eq!((new.sources, new.repos, new.followed), (3, 1, 1));
        for (section, name) in [
            ("trackerBindings", "cs:S::1"),
            ("statsActivity", "2026-12-01"),
            ("readPositions", "bookmark:h:0123"),
            ("resumePositions", "cs:S::1::https://x::y"),
        ] {
            let old = &backup.part(Part::Library)[section][name];
            assert_eq!(&ours.part(Part::Library)[section][name], old, "{section}");
        }
        assert!(!ours.text().contains("stranger") && !ours.text().contains("Secret"));
    });
}

#[test]
fn a_reset_app_gets_everything_back_in_every_way() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("a b/backup.json");
    let (from_file, from_cloud) = on_a_pc(Some("me"), |pc, cloud| {
        pc.restore(&phone_backup(), &everything(), true).unwrap();
        let category = library(pc, "kid")
            .add_category("Kids", Some("anime"))
            .unwrap()
            .unwrap();
        library(pc, "kid")
            .put_in_category(&category.id, "cs:S", "2", true)
            .unwrap();
        let backup = pc.make(&everything(), &Value::Null).unwrap();
        files::save(&backup, &path).unwrap();
        assert_eq!(cloud::load(cloud).unwrap(), None);
        cloud::save(cloud, &backup).unwrap();
        (
            files::open(&path).unwrap(),
            cloud::load(cloud).unwrap().unwrap(),
        )
    });
    assert_eq!(from_file, from_cloud);
    on_a_pc(Some("me"), |pc, _| {
        pc.restore(&from_file, &everything(), true).unwrap();
        let again = pc.make(&everything(), &Value::Null).unwrap();
        for part in [Part::Library, Part::Sources, Part::Notifications] {
            let sorted = |backup: &Backup| {
                let mut part = backup.part(part).clone();
                for name in ["myList", "history"] {
                    if let Some(rows) = part[name].as_array_mut() {
                        rows.sort_by_key(Value::to_string);
                    }
                }
                part
            };
            assert_eq!(sorted(&again), sorted(&from_file), "{part:?}");
        }
        assert_eq!(again.0[LOOK], from_file.0[LOOK]);
        assert_eq!(Settings::new(&pc.store).get("theme_prefs.accent"), Some(7));
    });
}

#[test]
fn a_restore_never_replaces_something_newer_and_can_be_undone() {
    on_a_pc(None, |pc, _| {
        let home = library(pc, "default");
        let item = MediaItem::new("cs:S", MediaType::Anime, "1", "Mine");
        home.add_to_list(&item, Some(WatchStatus::Completed))
            .unwrap();
        let mark = Mark {
            at: 50,
            length: 100,
            ..Default::default()
        };
        home.save_position(Kind::Watch, "cs:S", "1", "e1", &mark)
            .unwrap();
        home.add_category("best", None).unwrap();
        let before = Before::remember(&pc.store, &pc.profiles.owner()).unwrap();
        let made = pc.make(&everything(), &Value::Null).unwrap();
        pc.restore(&phone_backup(), &everything(), false).unwrap();
        assert_eq!(
            home.status("cs:S", "1").unwrap(),
            Some(WatchStatus::Completed)
        );
        assert_eq!(
            home.mark(Kind::Watch, "cs:S", "1", "e1")
                .unwrap()
                .unwrap()
                .at,
            50
        );
        assert_eq!(
            home.categories().unwrap().len(),
            1,
            "the same name in any case"
        );
        assert_eq!(home.category_items().unwrap().len(), 2);
        // Without an account the profile is there at once.
        assert_eq!(pc.profiles.list().len(), 2);
        before.go_back(&pc.store).unwrap();
        let again = pc.make(&everything(), &Value::Null).unwrap();
        let (old, new) = (made.part(Part::Library), again.part(Part::Library));
        for name in [
            "myList",
            "history",
            "listStatus",
            "listCategories",
            "resumePositions",
        ] {
            assert_eq!(old[name], new[name], "{name}");
        }
    });
}

#[test]
fn other_files_are_refused() {
    for text in [
        "",
        "[]",
        "{}",
        r#"{"app":"other","bundles":{}}"#,
        r#"{"app":"zangetsu"}"#,
    ] {
        assert!(
            matches!(Backup::read(text.as_bytes()), Err(Error::NotABackup)),
            "{text}"
        );
    }
    let newer = br#"{"app":"zangetsu","version":2,"bundles":{}}"#;
    assert!(matches!(Backup::read(newer), Err(Error::TooNew)));
    assert!(Backup::read(b"\xef\xbb\xbf{\"app\":\"zangetsu\",\"bundles\":{}}").is_ok());
}

#[test]
fn automatic_backups_come_on_time_and_old_ones_go() {
    let folder = tempfile::tempdir().unwrap();
    on_a_pc(None, |pc, _| {
        let mine = folder.path().join("zangetsu-backup-mine.json");
        files::save(&pc.make(&everything(), &Value::Null).unwrap(), &mine).unwrap();
        let mut auto = files::Automatic {
            folder: Some(folder.path().into()),
            keep: 2,
            ..Default::default()
        };
        let run = |auto: &mut files::Automatic| {
            auto.run_if_due(&pc.store, || pc.make(&everything(), &Value::Null))
                .unwrap()
        };
        assert_eq!(run(&mut auto), None, "it is off");
        auto.on = true;
        for _ in 0..4 {
            assert!(files::open(&run(&mut auto).unwrap()).is_ok());
            assert_eq!(run(&mut auto), None, "not due yet");
            let day = jiff::ToSpan::hours(24);
            auto.last = auto.last.map(|last| last - day);
        }
        assert_eq!(files::Automatic::load(&pc.store).keep, 2);
        let found = files::find(folder.path());
        assert_eq!(found.len(), 3, "{found:?}");
        assert!(found.contains(&mine), "only automatic ones are deleted");
    });
}

#[test]
fn profile_names_stay_apart() {
    let kid = Profile {
        id: "kid".into(),
        ..Default::default()
    };
    assert_eq!(scoped(&kid.id, "a::b"), "p:kid::a::b");
}

#[test]
fn sources_wait_until_they_are_installed() {
    on_a_pc(None, |pc, _| {
        let old = json!({ "app": APP, "bundles": { "sources": {
            "aniyomiPkgs": ["a"], "lnreaderPkgs": ["n"] } } });
        let old = Backup::read(old.to_string().as_bytes()).unwrap();
        pc.restore(&old, &everything(), false).unwrap();
        let now = json!({ "aniyomiPkgs": ["b"] });
        let made = pc.make(&everything(), &now).unwrap();
        assert_eq!(made.part(Part::Sources)["aniyomiPkgs"], json!(["a", "b"]));
        // One that was removed later doesn't come back.
        pc.sources_done().unwrap();
        let made = pc.make(&everything(), &now).unwrap();
        assert_eq!(made.part(Part::Sources)["aniyomiPkgs"], json!(["b"]));
        assert_eq!(made.part(Part::Sources)["lnreaderPkgs"], json!(["n"]));
    });
}
