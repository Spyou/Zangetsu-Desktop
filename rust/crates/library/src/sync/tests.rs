use std::sync::{Arc, Mutex};

use account::cloud::fake::{Person, serve};
use base::{
    http::Http,
    models::{MediaType, WatchStatus},
    store::Store,
};

use super::*;
use crate::{
    Who,
    history::tests::{read, watched},
};

type Interruption = Box<dyn FnOnce(&mut Server) + Send>;

/// A small PostgREST with the server's rules for My List.
#[derive(Default)]
struct Server {
    tables: HashMap<String, Vec<Value>>,
    next_id: i64,
    offline: bool,
    locked: bool,
    /// Runs once, before the answer to a request that starts with this.
    before: Option<(&'static str, Interruption)>,
    asked: Vec<String>,
}

const KEYS: [(&str, &[&str]); 8] = [
    ("mylist", &["source_id", "item_id"]),
    ("history", &["source_id", "show_id"]),
    ("reading_history", &["source_id", "show_id"]),
    ("list_categories", &["id"]),
    (
        "mylist_categories",
        &["source_id", "item_id", "category_id"],
    ),
    ("mylist_series_groups", &["id"]),
    ("mylist_sync_clock", &["profile_scope"]),
    (
        "mylist_sync_tombstones",
        &["profile_scope", "source_id", "item_id"],
    ),
];

fn same_key(table: &str, left: &Value, right: &Value) -> bool {
    let name = table.trim_start_matches("profile_");
    let (_, key) = KEYS.iter().find(|(key, _)| *key == name).expect(table);
    key.iter()
        .chain(&["user_key", "profile_id"])
        .all(|part| left[*part] == right[*part])
}

fn fits(row: &Value, column: &str, rule: &str) -> bool {
    let (how, value) = rule.split_once('.').unwrap();
    if how == "eq" {
        let here = &row[column];
        return here
            .as_str()
            .map_or_else(|| here.to_string(), str::to_owned)
            == value;
    }
    let (here, value) = (row[column].as_i64().unwrap(), value.parse().unwrap());
    match how {
        "gt" => here > value,
        "lte" => here <= value,
        _ => panic!("{how}"),
    }
}

impl Server {
    fn rows(&mut self, table: &str) -> &mut Vec<Value> {
        self.tables.entry(table.into()).or_default()
    }

    /// As the triggers do for both lists.
    fn bump(&mut self, row: &Value) -> i64 {
        let scope = row["profile_id"].as_str().unwrap_or_default();
        let clock = json!({ "user_key": row["user_key"], "profile_scope": scope, "version": 0 });
        let clocks = self.rows("mylist_sync_clock");
        if !clocks
            .iter()
            .any(|old| same_key("mylist_sync_clock", old, &clock))
        {
            clocks.push(clock.clone());
        }
        let clock = clocks
            .iter_mut()
            .find(|old| same_key("mylist_sync_clock", old, &clock))
            .unwrap();
        let version = clock["version"].as_i64().unwrap() + 1;
        clock["version"] = version.into();
        version
    }

    fn mark(row: &Value, version: i64) -> Value {
        json!({
            "user_key": row["user_key"], "sync_version": version,
            "profile_scope": row["profile_id"].as_str().unwrap_or_default(),
            "source_id": row["source_id"], "item_id": row["item_id"],
        })
    }

    fn put(&mut self, table: &str, new: &Value) -> std::result::Result<(), &'static str> {
        let mut new = new.clone();
        if table == "list_categories" {
            let taken = |old: &Value| old["name"] == new["name"] && old["id"] != new["id"];
            if self.rows(table).iter().any(taken) {
                return Err("23505");
            }
        }
        if new["title"] == "refused" {
            return Err("22P02");
        }
        if table.ends_with("mylist") {
            let version = self.bump(&new);
            new["sync_version"] = version.into();
            let mark = Self::mark(&new, 0);
            self.rows("mylist_sync_tombstones")
                .retain(|old| !same_key("mylist_sync_tombstones", old, &mark));
        }
        self.next_id += 1;
        let id = self.next_id;
        let rows = self.rows(table);
        if let Some(old) = rows.iter_mut().find(|old| same_key(table, old, &new)) {
            for (name, value) in new.as_object().unwrap() {
                old[name] = value.clone();
            }
        } else {
            new["sync_id"] = id.into();
            rows.push(new);
        }
        Ok(())
    }

    fn delete(&mut self, table: &str, which: impl Fn(&Value) -> bool) {
        let (gone, kept): (Vec<_>, Vec<_>) = std::mem::take(self.rows(table))
            .into_iter()
            .partition(which);
        *self.rows(table) = kept;
        for row in gone {
            if table.ends_with("mylist") {
                let version = self.bump(&row);
                self.rows("mylist_sync_tombstones")
                    .push(Self::mark(&row, version));
            }
        }
    }

    fn answer(&mut self, request: &str, body: &Value) -> (u16, Value) {
        self.asked.push(request.into());
        if self
            .before
            .as_ref()
            .is_some_and(|(start, _)| request.starts_with(start))
        {
            let (_, run) = self.before.take().unwrap();
            run(self);
        }
        if self.offline {
            return (503, json!({}));
        }
        if self.locked {
            return (403, json!({ "code": "PT403" }));
        }
        let (method, path) = request.split_once(" /").unwrap();
        let (table, query) = path.split_once('?').unwrap_or((path, ""));
        let query: Vec<(String, String)> = url::form_urlencoded::parse(query.as_bytes())
            .into_owned()
            .collect();
        let part = |name: &str| {
            query
                .iter()
                .find(|(key, _)| key == name)
                .map(|(_, value)| value)
        };
        let rules: Vec<_> = query
            .iter()
            .filter(|(name, _)| !["select", "order", "limit", "offset"].contains(&name.as_str()))
            .collect();
        let which = |row: &Value| rules.iter().all(|(column, rule)| fits(row, column, rule));
        match method {
            "GET" => {
                let mut rows: Vec<Value> = self
                    .rows(table)
                    .iter()
                    .filter(|row| which(row))
                    .cloned()
                    .collect();
                for column in part("order").map_or("", String::as_str).rsplit(',') {
                    let (name, down) = match column.strip_suffix(".desc") {
                        Some(name) => (name, true),
                        None => (column, false),
                    };
                    rows.sort_by(|left, right| {
                        let order = match (left[name].as_i64(), right[name].as_i64()) {
                            (Some(left), Some(right)) => left.cmp(&right),
                            _ => left[name].as_str().cmp(&right[name].as_str()),
                        };
                        if down { order.reverse() } else { order }
                    });
                }
                let number = |name| part(name).map(|value| value.parse().unwrap());
                let rows = rows.into_iter().skip(number("offset").unwrap_or(0));
                (
                    200,
                    rows.take(number("limit").unwrap_or(usize::MAX)).collect(),
                )
            }
            "POST" => {
                let rows = body
                    .as_array()
                    .cloned()
                    .unwrap_or_else(|| vec![body.clone()]);
                // All or nothing, as in one transaction.
                let before = self.tables.clone();
                for row in &rows {
                    if let Err(code) = self.put(table, row) {
                        self.tables = before;
                        return (400, json!({ "code": code }));
                    }
                }
                (201, Value::Null)
            }
            "DELETE" => {
                self.delete(table, which);
                (204, Value::Null)
            }
            _ => panic!("{request}"),
        }
    }
}

struct Setup {
    server: Arc<Mutex<Server>>,
    url: String,
    http: Http,
    person: Person,
}

/// A PC or a phone with the same account.
struct Device<'a> {
    setup: &'a Setup,
    library: Library,
}

impl Setup {
    fn new() -> Self {
        let server = Arc::new(Mutex::new(Server::default()));
        let shared = server.clone();
        Self {
            server,
            url: serve(move |request, _, body| shared.lock().unwrap().answer(request, body)),
            http: Http::new("test"),
            person: Person::new("me"),
        }
    }

    fn device(&self, profile: &str) -> Device<'_> {
        let who = Who {
            owner: "me".into(),
            profile: profile.into(),
        };
        Device {
            setup: self,
            library: Library::new(Arc::new(Store::in_memory().unwrap()), who),
        }
    }

    fn server(&self) -> std::sync::MutexGuard<'_, Server> {
        self.server.lock().unwrap()
    }
}

impl Device<'_> {
    fn sync(&self) -> Result<bool> {
        let cloud = Cloud::new(&self.setup.http, &self.setup.person, &self.setup.url);
        Sync::new(&self.library, &cloud)
            .expect("the same account")
            .run()
    }

    fn titles(&self) -> Vec<(String, Option<WatchStatus>)> {
        let list = self.library.list().unwrap();
        let mut list: Vec<_> = list
            .into_iter()
            .map(|saved| (saved.item.id, saved.status))
            .collect();
        list.sort_by(|left, right| left.0.cmp(&right.0));
        list
    }

    fn names(&self) -> Vec<String> {
        self.titles().into_iter().map(|(id, _)| id).collect()
    }

    fn add(&self, id: &str, status: Option<WatchStatus>) {
        let item = MediaItem::new("src", MediaType::Anime, id, format!("Title {id}"));
        self.library.add_to_list(&item, status).unwrap();
    }

    fn remove(&self, id: &str) {
        self.library.remove_from_list(&[("src", id)]).unwrap();
    }

    fn watch(&self, show: &str, time: i64, episode: &str) {
        let entry = Watched {
            episode_id: episode.into(),
            ..watched(show, time)
        };
        self.library.save_history(&entry).unwrap();
    }

    fn history(&self) -> Vec<(String, String)> {
        let history: Vec<Watched> = self.library.history().unwrap();
        history
            .into_iter()
            .map(|entry| (entry.show_id, entry.episode_id))
            .collect()
    }
}

use WatchStatus::{Completed, Dropped, Watching};

#[test]
fn two_devices_end_up_with_the_same_list() {
    for profile in ["default", "kid"] {
        let setup = Setup::new();
        let (pc, phone) = (setup.device(profile), setup.device(profile));
        pc.add("a", Some(Watching));
        pc.add("b", None);
        phone.add("c", None);
        pc.sync().unwrap();
        phone.sync().unwrap();
        pc.sync().unwrap();
        assert_eq!(pc.names(), ["a", "b", "c"]);
        assert_eq!(pc.titles(), phone.titles());
        // A status, a deletion, and one that comes back.
        phone.add("a", Some(Completed));
        phone.remove("b");
        phone.sync().unwrap();
        pc.sync().unwrap();
        assert_eq!(
            pc.titles(),
            [("a".into(), Some(Completed)), ("c".into(), None)]
        );
        pc.add("b", None);
        pc.sync().unwrap();
        phone.sync().unwrap();
        assert_eq!(phone.names(), ["a", "b", "c"]);
        assert!(!pc.library.is_waiting().unwrap() && !phone.library.is_waiting().unwrap());
        assert!(!pc.sync().unwrap(), "nothing is new");
    }
}

#[test]
fn nothing_made_offline_is_lost() {
    let setup = Setup::new();
    let (pc, phone) = (setup.device("default"), setup.device("default"));
    for id in ["a", "b", "c"] {
        pc.add(id, Some(Watching));
    }
    pc.sync().unwrap();
    phone.sync().unwrap();
    setup.server().offline = true;
    pc.add("d", None);
    pc.add("a", Some(Dropped));
    pc.remove("b");
    pc.watch("show", 5, "e5");
    assert!(pc.sync().is_err());
    setup.server().offline = false;
    phone.remove("c");
    phone.add("e", None);
    phone.sync().unwrap();
    pc.sync().unwrap();
    phone.sync().unwrap();
    assert_eq!(pc.names(), ["a", "d", "e"]);
    assert_eq!(pc.titles(), phone.titles());
    assert_eq!(pc.titles()[0].1, Some(Dropped));
    assert_eq!(phone.history(), [("show".into(), "e5".into())]);
}

#[test]
fn an_unsent_deletion_is_not_brought_back() {
    let setup = Setup::new();
    let pc = setup.device("default");
    pc.add("a", None);
    pc.sync().unwrap();
    pc.remove("a");
    // Only reading works.
    let cloud = Cloud::new(&setup.http, &setup.person, &setup.url);
    let sync = Sync::new(&pc.library, &cloud).unwrap();
    sync.set("list", 0).unwrap();
    sync.fetch().unwrap();
    assert!(pc.names().is_empty());
}

#[test]
fn a_new_status_survives_an_older_title_without_one() {
    let setup = Setup::new();
    let (pc, phone) = (setup.device("default"), setup.device("default"));
    pc.add("a", Some(Completed));
    pc.sync().unwrap();
    // This device adds the same title without knowing the status.
    phone.add("a", None);
    phone.sync().unwrap();
    pc.sync().unwrap();
    assert_eq!(phone.titles(), [("a".into(), Some(Completed))]);
    assert_eq!(pc.titles(), phone.titles());
}

#[test]
fn a_change_while_reading_the_whole_list_is_not_missed() {
    let setup = Setup::new();
    let (pc, phone) = (setup.device("default"), setup.device("default"));
    for id in ["a", "b"] {
        phone.add(id, None);
    }
    phone.sync().unwrap();
    setup.server().before = Some((
        "GET /mylist?user_key=eq.me&order=sync_id",
        Box::new(|server| {
            let row = server.rows("mylist")[0].clone();
            server.delete("mylist", |old| old["item_id"] == row["item_id"]);
            let mut new = row;
            new["item_id"] = "new".into();
            server.put("mylist", &new).unwrap();
        }),
    ));
    pc.sync().unwrap();
    assert!(setup.server().before.is_none());
    assert_eq!(pc.names(), ["b", "new"]);
}

#[test]
fn a_big_list_comes_in_pages() {
    let setup = Setup::new();
    let (pc, phone) = (setup.device("default"), setup.device("default"));
    for index in 0..1100 {
        pc.add(&format!("{index:04}"), None);
    }
    pc.sync().unwrap();
    phone.sync().unwrap();
    assert_eq!(phone.names(), pc.names());
    assert_eq!(phone.names().len(), 1100);
}

#[test]
fn one_refused_title_does_not_hold_up_the_others() {
    let setup = Setup::new();
    let pc = setup.device("default");
    let odd = MediaItem::new("src", MediaType::Anime, "odd", "refused");
    pc.add("a", None);
    pc.library.add_to_list(&odd, None).unwrap();
    pc.add("z", None);
    pc.sync().unwrap();
    assert_eq!(setup.server().rows("mylist").len(), 2);
    // It is still here, and still waits.
    assert_eq!(pc.names(), ["a", "odd", "z"]);
    assert!(pc.library.is_waiting().unwrap());
}

#[test]
fn a_locked_profile_or_another_account_deletes_nothing() {
    let setup = Setup::new();
    let pc = setup.device("default");
    pc.add("a", None);
    pc.sync().unwrap();
    setup.server().locked = true;
    assert!(matches!(pc.sync(), Err(Error::Cloud(cloud::Error::Locked))));
    setup.server().locked = false;
    // The account changes while the server answers with an empty list.
    let person = setup.person.clone();
    setup.server().tables.clear();
    setup.server().before = Some((
        "GET /mylist?",
        Box::new(move |_| person.change(Some("you"))),
    ));
    assert!(matches!(
        pc.sync(),
        Err(Error::Cloud(cloud::Error::AccountChanged))
    ));
    assert_eq!(pc.names(), ["a"]);
    let cloud = Cloud::new(&setup.http, &setup.person, &setup.url);
    assert!(Sync::new(&pc.library, &cloud).is_none());
}

#[test]
fn the_newest_history_wins_on_both_sides() {
    let setup = Setup::new();
    let (pc, phone) = (setup.device("default"), setup.device("default"));
    pc.watch("a", 10, "e1");
    pc.watch("b", 50, "e9");
    pc.sync().unwrap();
    phone.watch("a", 20, "e2");
    phone.watch("b", 40, "e8");
    phone.sync().unwrap();
    pc.sync().unwrap();
    let expected = [("b".into(), "e9".into()), ("a".into(), "e2".into())];
    assert_eq!(pc.history(), expected);
    assert_eq!(phone.history(), expected);
    assert!(!phone.library.is_waiting().unwrap());
    // An empty server never empties this PC.
    setup.server().rows("history").clear();
    pc.sync().unwrap();
    assert_eq!(pc.history(), expected);
}

#[test]
fn a_removed_entry_goes_everywhere_but_not_what_was_watched_later() {
    let setup = Setup::new();
    let (pc, phone) = (setup.device("default"), setup.device("default"));
    let later = now_ms() + 60_000;
    pc.watch("a", 10, "e1");
    pc.watch("b", 10, "e1");
    pc.sync().unwrap();
    phone.watch("b", later, "e2");
    phone.sync().unwrap();
    pc.library.remove_history(Kind::Watch, "src", "a").unwrap();
    pc.library.remove_history(Kind::Watch, "src", "b").unwrap();
    pc.sync().unwrap();
    assert_eq!(pc.history(), [("b".into(), "e2".into())]);
    assert_eq!(setup.server().rows("history").len(), 1);
}

#[test]
fn clearing_reaches_entries_this_pc_never_saw() {
    let setup = Setup::new();
    let (pc, phone) = (setup.device("kid"), setup.device("kid"));
    for index in 0..450 {
        let entry = read(&format!("{index:03}"), MediaType::Manga, index);
        phone.library.save_history(&entry).unwrap();
    }
    phone
        .library
        .save_history(&read("novel", MediaType::Novel, 9999))
        .unwrap();
    phone.sync().unwrap();
    pc.sync().unwrap();
    let count = || pc.library.history::<Read>().unwrap().len();
    assert_eq!(count(), 200);
    let cloud = Cloud::new(&setup.http, &setup.person, &setup.url);
    let sync = Sync::new(&pc.library, &cloud).unwrap();
    assert!(sync.fetch_older(Kind::Read).unwrap());
    assert!(!sync.fetch_older(Kind::Read).unwrap());
    assert_eq!(count(), 451);
    pc.library.clear_read(MediaType::Manga).unwrap();
    pc.sync().unwrap();
    assert_eq!(count(), 1);
    assert_eq!(setup.server().rows("profile_reading_history").len(), 1);
}

#[test]
fn half_episodes_fit_into_the_table_of_other_profiles() {
    let setup = Setup::new();
    for (profile, table, expected) in [
        ("default", "history", json!(12.5)),
        ("kid", "profile_history", Value::Null),
    ] {
        let pc = setup.device(profile);
        let entry = Watched {
            episode_number: Some(12.5),
            ..watched("a", 1)
        };
        pc.library.save_history(&entry).unwrap();
        pc.sync().unwrap();
        assert_eq!(setup.server().rows(table)[0]["episode_number"], expected);
    }
}

#[test]
fn categories_made_offline_on_two_devices_become_one() {
    let setup = Setup::new();
    let (pc, phone) = (setup.device("default"), setup.device("default"));
    for (device, title) in [(&pc, "a"), (&phone, "b")] {
        let category = device.library.add_category("Best", None).unwrap().unwrap();
        device.add(title, None);
        device
            .library
            .put_in_category(&category.id, "src", title, true)
            .unwrap();
        device.sync().unwrap();
    }
    pc.sync().unwrap();
    for device in [&pc, &phone] {
        assert_eq!(device.library.categories().unwrap().len(), 1);
        assert_eq!(device.library.category_items().unwrap().len(), 2);
        assert!(!device.library.is_waiting().unwrap());
    }
    // Removed on one, changed offline on the other.
    let id = pc.library.categories().unwrap()[0].id.clone();
    pc.library.put_in_category(&id, "src", "a", false).unwrap();
    pc.library.rename_category(&id, "Top").unwrap();
    pc.sync().unwrap();
    phone.sync().unwrap();
    assert_eq!(phone.library.categories().unwrap()[0].name, "Top");
    assert_eq!(phone.library.category_items().unwrap().len(), 1);
    phone.library.delete_category(&id).unwrap();
    phone.sync().unwrap();
    pc.sync().unwrap();
    assert!(pc.library.categories().unwrap().is_empty());
}

#[test]
fn groups_are_shared_and_the_old_table_is_never_used() {
    let setup = Setup::new();
    let (pc, phone) = (setup.device("default"), setup.device("default"));
    let id = pc.library.add_group("Show").unwrap().unwrap().id;
    let join = |device: &Device<'_>, key: &str| {
        device
            .library
            .change_group(&id, |group| group.member_keys.push(key.into()))
            .unwrap()
    };
    join(&pc, "src::1");
    pc.sync().unwrap();
    phone.sync().unwrap();
    join(&phone, "src::2");
    phone.sync().unwrap();
    pc.sync().unwrap();
    assert_eq!(
        pc.library.groups().unwrap()[0].member_keys,
        ["src::1", "src::2"]
    );
    pc.library.delete_group(&id).unwrap();
    pc.sync().unwrap();
    phone.sync().unwrap();
    assert!(phone.library.groups().unwrap().is_empty());
    let server = setup.server();
    assert!(
        !server
            .asked
            .iter()
            .any(|request| request.contains("/series_groups"))
    );
}
