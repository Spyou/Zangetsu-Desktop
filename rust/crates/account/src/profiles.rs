//! Viewer profiles: up to four people on one account, each with their own list
//! and history.
//!
//! Everything works offline. A change is saved on this PC first, marked as
//! waiting, and sent when the server can be reached. Without an account, the
//! profiles belong to the owner [`GUEST`], so what two accounts and a guest
//! save on the same PC never mixes.

use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{Mutex, MutexGuard, PoisonError},
};

use base::{settings::Settings, store::Store};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::cloud::{self, Cloud};

pub const GUEST: &str = "local";
/// The first profile. Every account has it, and it can't be deleted.
pub const DEFAULT: &str = "default";
pub const MOST: usize = 4;
pub const LONGEST_NAME: usize = 24;
pub const LONGEST_BIO: usize = 160;
const LAST_AVATAR: i64 = 11;
const ASK: &str = "profiles.askOnLaunch";

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Profile {
    pub id: String,
    pub name: String,
    pub bio: String,
    /// One of our own pictures, used when there is no `photo_url`.
    pub avatar: i64,
    /// Hides everything for adults.
    pub is_kids: bool,
    pub photo_url: Option<String>,
    pub cover_url: Option<String>,
    pub accent_color: Option<i64>,
    pub material_you: Option<bool>,
    pub amoled: Option<bool>,
}

impl Profile {
    fn first(name: &str) -> Self {
        let name: String = name.trim().chars().take(LONGEST_NAME).collect();
        Self {
            id: DEFAULT.into(),
            name: if name.is_empty() { "Home".into() } else { name },
            ..Default::default()
        }
    }

    fn from_row(row: &Value) -> Option<Self> {
        let text = |name: &str| row[name].as_str().map(str::to_owned);
        let name = text("name").filter(|name| !name.trim().is_empty())?;
        Some(Self {
            id: text("profile_id")?,
            name,
            bio: text("bio").unwrap_or_default(),
            avatar: row["avatar"].as_i64().unwrap_or(0),
            is_kids: row["is_kids"] == true,
            photo_url: text("photo_url"),
            cover_url: text("cover_url").filter(|url| !url.is_empty()),
            accent_color: row["accent_color"].as_i64(),
            material_you: row["material_you"].as_bool(),
            amoled: row["amoled"].as_bool(),
        })
    }

    fn to_row(&self, owner: &str) -> Value {
        json!({
            "user_key": owner,
            "profile_id": self.id,
            "name": self.name,
            "bio": self.bio,
            "avatar": self.avatar,
            "is_kids": self.is_kids,
            "photo_url": self.photo_url,
            // The server keeps the old cover when this is null.
            "cover_url": self.cover_url.as_deref().unwrap_or_default(),
            "accent_color": self.accent_color,
            "material_you": self.material_you,
            "amoled": self.amoled,
        })
    }

    fn tidy(&mut self) -> Result<()> {
        self.name = self.name.trim().into();
        self.bio = self.bio.trim().into();
        self.avatar = self.avatar.clamp(0, LAST_AVATAR);
        if self.name.is_empty() || self.name.encode_utf16().count() > LONGEST_NAME {
            return Err(Error::Name);
        }
        if self.bio.chars().count() > LONGEST_BIO {
            return Err(Error::Bio);
        }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    /// Empty or too long.
    Name,
    /// Too long.
    Bio,
    TooMany,
    /// It is gone, or it can't be deleted.
    NotFound,
    /// The account changed while waiting.
    AccountChanged,
    Cloud(cloud::Error),
    Storage(String),
}

pub type Result<T> = std::result::Result<T, Error>;

impl From<base::store::Error> for Error {
    fn from(error: base::store::Error) -> Self {
        Self::Storage(error.to_string())
    }
}

impl From<cloud::Error> for Error {
    fn from(error: cloud::Error) -> Self {
        Self::Cloud(error)
    }
}

/// What the server doesn't know yet.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Waiting {
    Create,
    Update,
}

/// Everything about one account's profiles, saved together.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Book {
    profiles: Vec<Profile>,
    active: String,
    waiting: BTreeMap<String, Waiting>,
    /// Only on this PC: the server doesn't know them, and nobody said they
    /// were deleted. The person decides.
    recoverable: Vec<Profile>,
    dismissed: BTreeSet<String>,
}

impl Book {
    fn find(&self, id: &str) -> Option<&Profile> {
        self.profiles.iter().find(|profile| profile.id == id)
    }
}

/// A deleted profile's pictures that no other profile uses.
pub type Unused = Vec<String>;

pub struct Profiles<'a> {
    store: &'a Store,
    cloud: &'a Cloud<'a>,
    changing: Mutex<()>,
}

impl<'a> Profiles<'a> {
    pub fn new(store: &'a Store, cloud: &'a Cloud<'a>) -> Self {
        Self {
            store,
            cloud,
            changing: Mutex::new(()),
        }
    }

    /// Whose data to show and save.
    pub fn owner(&self) -> String {
        self.cloud.user_id().unwrap_or_else(|| GUEST.into())
    }

    fn session(&self, owner: &str) -> Result<cloud::Session<'_, 'a>> {
        let session = self.cloud.session()?;
        if session.owner != owner {
            return Err(Error::AccountChanged);
        }
        Ok(session)
    }

    fn lock(&self) -> MutexGuard<'_, ()> {
        self.changing.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn key(owner: &str) -> String {
        format!("profiles.of.{owner}")
    }

    fn read(&self, owner: &str) -> Book {
        let mut book: Book = Settings::new(self.store)
            .get(&Self::key(owner))
            .unwrap_or_default();
        put_first(&mut book, "");
        book
    }

    fn write(&self, owner: &str, book: &Book) -> Result<()> {
        Ok(Settings::new(self.store).set(&Self::key(owner), book)?)
    }

    fn change<T>(&self, owner: &str, change: impl FnOnce(&mut Book) -> Result<T>) -> Result<T> {
        let _one_at_a_time = self.lock();
        let mut book = self.read(owner);
        let answer = change(&mut book)?;
        self.write(owner, &book)?;
        Ok(answer)
    }

    pub fn list(&self) -> Vec<Profile> {
        self.read(&self.owner()).profiles
    }

    pub fn active(&self) -> Profile {
        let book = self.read(&self.owner());
        book.find(&book.active)
            .or(book.profiles.first())
            .cloned()
            .unwrap_or_else(|| Profile::first(""))
    }

    pub fn recoverable(&self) -> Vec<Profile> {
        let book = self.read(&self.owner());
        let dismissed = book.dismissed;
        let mut found = book.recoverable;
        found.retain(|profile| !dismissed.contains(&profile.id));
        found
    }

    pub fn dismiss_recoverable(&self, id: &str) -> Result<()> {
        self.change(&self.owner(), |book| {
            book.dismissed.insert(id.into());
            Ok(())
        })
    }

    pub fn ask_on_launch(&self) -> bool {
        Settings::new(self.store).get(ASK).unwrap_or(true)
    }

    pub fn set_ask_on_launch(&self, ask: bool) -> Result<()> {
        Ok(Settings::new(self.store).set(ASK, &ask)?)
    }

    /// Check its PIN first.
    pub fn switch_to(&self, id: &str) -> Result<()> {
        self.change(&self.owner(), |book| {
            book.find(id).ok_or(Error::NotFound)?;
            book.active = id.into();
            Ok(())
        })
    }

    /// Profiles of a backup that are missing here. A guest gets them at once.
    /// With an account the person decides, as for [`Self::recoverable`].
    pub fn take_backup(&self, profiles: Vec<Profile>) -> Result<()> {
        let owner = self.owner();
        self.change(&owner, |book| {
            for mut profile in profiles {
                let known = book.find(&profile.id).is_some()
                    || book.recoverable.iter().any(|old| old.id == profile.id);
                if known || profile.id.is_empty() || profile.tidy().is_err() {
                    continue;
                }
                if owner == GUEST && book.profiles.len() < MOST {
                    book.profiles.push(profile);
                } else if owner != GUEST {
                    book.recoverable.push(profile);
                }
            }
            Ok(())
        })
    }

    /// Gives the new profile, and whether the server has it already.
    pub fn create(&self, mut profile: Profile) -> Result<(Profile, bool)> {
        profile.tidy()?;
        profile.id = new_id()?;
        let owner = self.owner();
        self.change(&owner, |book| {
            if book.profiles.len() >= MOST {
                return Err(Error::TooMany);
            }
            book.profiles.push(profile.clone());
            if owner != GUEST {
                book.waiting.insert(profile.id.clone(), Waiting::Create);
            }
            Ok(())
        })?;
        let sent = self.send(&owner, &profile);
        Ok((profile, sent))
    }

    /// Says whether the server has the change already. It is kept anyway.
    pub fn edit(&self, id: &str, edit: impl FnOnce(&mut Profile)) -> Result<bool> {
        let owner = self.owner();
        let profile = self.change(&owner, |book| {
            let mut profiles = book.profiles.iter_mut();
            let profile = profiles
                .find(|profile| profile.id == id)
                .ok_or(Error::NotFound)?;
            let mut changed = profile.clone();
            edit(&mut changed);
            changed.id = id.into();
            changed.tidy()?;
            *profile = changed.clone();
            if owner != GUEST {
                book.waiting.entry(id.into()).or_insert(Waiting::Update);
            }
            Ok(changed)
        })?;
        Ok(self.send(&owner, &profile))
    }

    fn send(&self, owner: &str, profile: &Profile) -> bool {
        if owner == GUEST {
            return true;
        }
        let sent = self
            .session(owner)
            .and_then(|session| Ok(session.upsert("viewer_profiles", &profile.to_row(owner))?))
            .is_ok();
        sent && self
            .change(owner, |book| {
                // Unless it was changed again while sending.
                if book.find(&profile.id) == Some(profile) {
                    book.waiting.remove(&profile.id);
                }
                Ok(())
            })
            .is_ok()
    }

    /// With an account, the server has to agree first. Otherwise another device
    /// would bring the profile back.
    pub fn delete(&self, id: &str) -> Result<Unused> {
        let owner = self.owner();
        let found = self.read(&owner).find(id).cloned();
        let profile = found
            .filter(|profile| profile.id != DEFAULT)
            .ok_or(Error::NotFound)?;
        if owner != GUEST {
            self.session(&owner)?.delete(
                "viewer_profiles",
                &[
                    ("user_key", &format!("eq.{owner}")),
                    ("profile_id", &format!("eq.{id}")),
                ],
            )?;
        }
        let unused = self.change(&owner, |book| {
            forget(book, id);
            let mut urls: Unused = [profile.photo_url, profile.cover_url]
                .into_iter()
                .flatten()
                .collect();
            urls.dedup();
            urls.retain(|url| {
                !book.profiles.iter().any(|other| {
                    other.photo_url.as_ref() == Some(url) || other.cover_url.as_ref() == Some(url)
                })
            });
            Ok(urls)
        })?;
        self.store.forget_profile(&owner, id)?;
        Ok(unused)
    }

    /// Brings back a profile that only this PC has.
    pub fn restore(&self, id: &str) -> Result<()> {
        let owner = self.owner();
        let book = self.read(&owner);
        if book.profiles.len() >= MOST {
            return Err(Error::TooMany);
        }
        let profile = book
            .recoverable
            .into_iter()
            .find(|profile| profile.id == id)
            .ok_or(Error::NotFound)?;
        self.session(&owner)?
            .upsert("viewer_profiles", &profile.to_row(&owner))?;
        self.change(&owner, |book| {
            book.recoverable.retain(|other| other.id != id);
            if book.find(id).is_none() {
                book.profiles.push(profile);
            }
            Ok(())
        })
    }

    /// Takes the server's profiles and sends ours. `name` is for an account
    /// that has no profile yet. Gives the ids that were deleted on another
    /// device; what they saved here is gone as well.
    pub fn refresh(&self, name: &str) -> Result<Vec<String>> {
        let owner = self.owner();
        if owner == GUEST {
            return Ok(Vec::new());
        }
        loop {
            let before = self.read(&owner);
            let (rows, deleted) = self.fetch(&owner)?;
            let mut book = before.clone();
            let gone = merge(&mut book, &rows, &deleted, name);
            {
                let _one_at_a_time = self.lock();
                if self.owner() != owner {
                    return Err(Error::AccountChanged);
                }
                if self.read(&owner) != before {
                    // Something was changed here meanwhile: ask again.
                    continue;
                }
                self.write(&owner, &book)?;
            }
            for id in &gone {
                self.store.forget_profile(&owner, id)?;
            }
            for id in book.waiting.keys() {
                if let Some(profile) = book.find(id) {
                    self.send(&owner, profile);
                }
            }
            return Ok(gone);
        }
    }

    fn fetch(&self, owner: &str) -> Result<(Vec<Profile>, BTreeSet<String>)> {
        let mine = format!("eq.{owner}");
        let mine = ("user_key", mine.as_str());
        let session = self.session(owner)?;
        let rows = session.select("viewer_profiles", &[mine, ("order", "created_at")])?;
        let deleted = session
            .select(
                "viewer_profile_deletions",
                &[("select", "profile_id"), mine],
            )
            .or_else(|error| match error {
                // An older server doesn't have this table.
                cloud::Error::Refused { code, .. } if code == "PGRST205" || code == "42P01" => {
                    Ok(Vec::new())
                }
                error => Err(error),
            })?;
        let deleted = deleted
            .iter()
            .filter_map(|row| row["profile_id"].as_str())
            .filter(|id| *id != DEFAULT)
            .map(str::to_owned)
            .collect();
        Ok((rows.iter().filter_map(Profile::from_row).collect(), deleted))
    }
}

fn forget(book: &mut Book, id: &str) {
    book.profiles.retain(|profile| profile.id != id);
    book.recoverable.retain(|profile| profile.id != id);
    book.waiting.remove(id);
    book.dismissed.remove(id);
    if book.active == id {
        book.active = DEFAULT.into();
    }
}

/// The default profile is always there, and always the first one.
fn put_first(book: &mut Book, name: &str) -> bool {
    let found = book
        .profiles
        .iter()
        .position(|profile| profile.id == DEFAULT);
    let first = match found {
        Some(0) => return false,
        Some(index) => book.profiles.remove(index),
        None => Profile::first(name),
    };
    book.profiles.insert(0, first);
    found.is_none()
}

/// Brings the book up to date, and gives the ids deleted on another device.
fn merge(
    book: &mut Book,
    cloud: &[Profile],
    deleted: &BTreeSet<String>,
    name: &str,
) -> Vec<String> {
    let known = |id: &str| cloud.iter().any(|profile| profile.id == id);
    let mut gone: Vec<String> = book
        .profiles
        .iter()
        .chain(&book.recoverable)
        .map(|profile| profile.id.clone())
        .filter(|id| {
            // We changed a profile that the server had, and now it is missing.
            let changed = book.waiting.get(id) == Some(&Waiting::Update);
            deleted.contains(id) || id != DEFAULT && changed && !known(id)
        })
        .collect();
    gone.sort();
    gone.dedup();
    for id in &gone {
        forget(book, id);
    }
    let old = std::mem::take(&mut book.profiles);
    book.recoverable.retain(|profile| !known(&profile.id));
    book.profiles = cloud
        .iter()
        .filter(|profile| !deleted.contains(&profile.id))
        .cloned()
        .collect();
    for profile in old {
        let same = book
            .profiles
            .iter_mut()
            .find(|other| other.id == profile.id);
        match (same, book.waiting.contains_key(&profile.id)) {
            (Some(same), true) => *same = profile,
            (Some(_), false) => {}
            (None, true) => book.profiles.push(profile),
            // The name was only made up here until the server answered.
            (None, false) if profile.id == DEFAULT => {}
            (None, false) => {
                book.recoverable.retain(|other| other.id != profile.id);
                book.recoverable.push(profile);
            }
        }
    }
    if put_first(book, name) {
        book.waiting.insert(DEFAULT.into(), Waiting::Create);
    }
    gone
}

/// A random UUID, version 4, as the phones make them.
pub fn new_id() -> Result<String> {
    let mut bytes = [0_u8; 16];
    getrandom::fill(&mut bytes).map_err(|error| Error::Storage(error.to_string()))?;
    bytes[6] = bytes[6] & 0x0f | 0x40;
    bytes[8] = bytes[8] & 0x3f | 0x80;
    let text: String = bytes.iter().map(|byte| format!("{byte:02x}")).collect();
    Ok(format!(
        "{}-{}-{}-{}-{}",
        &text[..8],
        &text[8..12],
        &text[12..16],
        &text[16..20],
        &text[20..]
    ))
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use base::http::Http;

    use super::*;
    use crate::cloud::fake::{Person, serve};

    /// The server's table, and what it was asked.
    #[derive(Default)]
    struct Table {
        rows: Vec<Value>,
        deleted: Vec<String>,
        offline: bool,
        asked: Vec<String>,
    }

    struct Setup {
        table: Arc<Mutex<Table>>,
        store: Store,
        http: Http,
        person: Person,
        url: String,
    }

    impl Setup {
        fn new() -> Self {
            let table = Arc::new(Mutex::new(Table::default()));
            let shared = table.clone();
            let url = serve(move |request, _, body| {
                let mut table = shared.lock().unwrap();
                table.asked.push(request.into());
                if table.offline {
                    return (503, json!({}));
                }
                let id = body["profile_id"].as_str().unwrap_or_default();
                if request.starts_with("GET /viewer_profile_deletions") {
                    let deleted = table.deleted.iter();
                    let rows = deleted.map(|id| json!({ "profile_id": id })).collect();
                    return (200, Value::Array(rows));
                }
                if request.starts_with("GET") {
                    return (200, table.rows.clone().into());
                }
                if request.starts_with("DELETE") {
                    let id = request.rsplit_once("eq.").unwrap().1.to_owned();
                    table.rows.retain(|row| row["profile_id"] != *id);
                    table.deleted.push(id);
                    return (204, Value::Null);
                }
                if table.deleted.iter().any(|deleted| deleted == id) {
                    return (400, json!({ "code": "23514" }));
                }
                table.rows.retain(|row| row["profile_id"] != *id);
                table.rows.push(body.clone());
                (201, Value::Null)
            });
            Self {
                table,
                store: Store::in_memory().unwrap(),
                http: Http::new("test"),
                person: Person::new("me"),
                url,
            }
        }

        fn cloud(&self) -> Cloud<'_> {
            Cloud::new(&self.http, &self.person, &self.url)
        }

        fn offline(&self, offline: bool) {
            self.table.lock().unwrap().offline = offline;
        }

        fn row(&self, id: &str) -> Option<Value> {
            let table = self.table.lock().unwrap();
            table
                .rows
                .iter()
                .find(|row| row["profile_id"] == id)
                .cloned()
        }
    }

    fn named(name: &str) -> Profile {
        Profile {
            name: name.into(),
            ..Default::default()
        }
    }

    fn names(profiles: &[Profile]) -> Vec<&str> {
        profiles
            .iter()
            .map(|profile| profile.name.as_str())
            .collect()
    }

    #[test]
    fn a_guest_has_profiles_without_the_server() {
        let setup = Setup::new();
        setup.person.change(None);
        let cloud = setup.cloud();
        let profiles = Profiles::new(&setup.store, &cloud);
        assert_eq!(names(&profiles.list()), ["Home"]);
        for name in ["A", "B", "C"] {
            profiles.create(named(name)).unwrap();
        }
        assert_eq!(profiles.create(named("D")), Err(Error::TooMany));
        let kid = profiles.list()[2].id.clone();
        profiles.switch_to(&kid).unwrap();
        assert_eq!(profiles.active().name, "B");
        profiles.delete(&kid).unwrap();
        assert_eq!(profiles.active().id, DEFAULT);
        assert_eq!(profiles.delete(DEFAULT), Err(Error::NotFound));
        assert!(setup.table.lock().unwrap().asked.is_empty());
        // An account on the same PC starts on its own.
        setup.person.change(Some("me"));
        assert_eq!(names(&profiles.list()), ["Home"]);
        setup.person.change(None);
        assert_eq!(names(&profiles.list()), ["Home", "A", "C"]);
    }

    #[test]
    fn names_and_bios_have_the_servers_limits() {
        let setup = Setup::new();
        let cloud = setup.cloud();
        let profiles = Profiles::new(&setup.store, &cloud);
        assert_eq!(profiles.create(named("  ")), Err(Error::Name));
        assert_eq!(profiles.create(named(&"x".repeat(25))), Err(Error::Name));
        let bio = |bio: String| profiles.edit(DEFAULT, |profile| profile.bio = bio);
        assert_eq!(bio("😀".repeat(160)), Ok(true));
        assert_eq!(bio("x".repeat(161)), Err(Error::Bio));
    }

    #[test]
    fn a_new_account_gets_its_default_profile_on_the_server() {
        let setup = Setup::new();
        let cloud = setup.cloud();
        let profiles = Profiles::new(&setup.store, &cloud);
        profiles.refresh("Mist").unwrap();
        assert_eq!(names(&profiles.list()), ["Mist"]);
        assert_eq!(setup.row(DEFAULT).unwrap()["name"], "Mist");
        // The next device takes that one, whatever it called its own.
        let store = Store::in_memory().unwrap();
        let other = Profiles::new(&store, &cloud);
        other.refresh("Other").unwrap();
        assert_eq!(names(&other.list()), ["Mist"]);
    }

    #[test]
    fn the_default_profile_comes_first_in_any_order() {
        let setup = Setup::new();
        let kid = Profile {
            id: "kid".into(),
            ..named("Kid")
        };
        setup.table.lock().unwrap().rows =
            vec![kid.to_row("me"), Profile::first("Main").to_row("me")];
        let cloud = setup.cloud();
        let profiles = Profiles::new(&setup.store, &cloud);
        profiles.refresh("x").unwrap();
        assert_eq!(names(&profiles.list()), ["Main", "Kid"]);
    }

    #[test]
    fn what_was_made_and_changed_offline_is_sent_later() {
        let setup = Setup::new();
        let cloud = setup.cloud();
        let profiles = Profiles::new(&setup.store, &cloud);
        profiles.refresh("Main").unwrap();
        setup.offline(true);
        let (kid, sent) = profiles.create(named("Kid")).unwrap();
        assert!(!sent);
        assert_eq!(
            profiles.edit(DEFAULT, |profile| {
                profile.cover_url = Some("https://a/c.jpg".into());
                profile.amoled = Some(true);
            }),
            Ok(false)
        );
        assert!(profiles.refresh("x").is_err());
        setup.offline(false);
        let again = Profiles::new(&setup.store, &cloud);
        assert_eq!(names(&again.list()), ["Main", "Kid"]);
        again.refresh("x").unwrap();
        assert_eq!(setup.row(&kid.id).unwrap()["name"], "Kid");
        let main = setup.row(DEFAULT).unwrap();
        assert_eq!(
            (&main["cover_url"], &main["amoled"]),
            (&json!("https://a/c.jpg"), &json!(true))
        );
        // Taking the cover away reaches the server as well.
        again
            .edit(DEFAULT, |profile| profile.cover_url = None)
            .unwrap();
        assert_eq!(setup.row(DEFAULT).unwrap()["cover_url"], "");
        again.refresh("x").unwrap();
        assert_eq!(again.list()[0].cover_url, None);
    }

    #[test]
    fn a_profile_deleted_on_another_device_goes_even_after_an_offline_change() {
        let setup = Setup::new();
        let cloud = setup.cloud();
        let profiles = Profiles::new(&setup.store, &cloud);
        profiles.refresh("Main").unwrap();
        let first = profiles.create(named("First")).unwrap().0.id;
        let second = profiles.create(named("Second")).unwrap().0.id;
        profiles.switch_to(&first).unwrap();
        setup.offline(true);
        profiles
            .edit(&first, |profile| profile.name = "New".into())
            .unwrap();
        profiles
            .edit(&second, |profile| profile.name = "New".into())
            .unwrap();
        setup.offline(false);
        {
            let mut table = setup.table.lock().unwrap();
            table.rows.retain(|row| row["profile_id"] == DEFAULT);
            // Older servers only miss the row, newer ones say it was deleted.
            table.deleted.push(first.clone());
        }
        let mut both = vec![first.clone(), second];
        both.sort();
        assert_eq!(profiles.refresh("x"), Ok(both));
        assert_eq!(names(&profiles.list()), ["Main"]);
        assert_eq!(profiles.active().id, DEFAULT);
        assert!(profiles.recoverable().is_empty());
        assert!(setup.row(&first).is_none());
    }

    #[test]
    fn a_profile_that_only_this_pc_has_can_be_brought_back() {
        let setup = Setup::new();
        let cloud = setup.cloud();
        let profiles = Profiles::new(&setup.store, &cloud);
        profiles.refresh("Main").unwrap();
        let old = profiles.create(named("Old")).unwrap().0.id;
        setup
            .table
            .lock()
            .unwrap()
            .rows
            .retain(|row| row["profile_id"] == DEFAULT);
        for _ in 0..2 {
            assert_eq!(profiles.refresh("x"), Ok(vec![]));
            assert_eq!(names(&profiles.list()), ["Main"]);
            assert_eq!(names(&profiles.recoverable()), ["Old"]);
        }
        profiles.restore(&old).unwrap();
        assert_eq!(names(&profiles.list()), ["Main", "Old"]);
        assert!(profiles.recoverable().is_empty() && setup.row(&old).is_some());

        setup
            .table
            .lock()
            .unwrap()
            .rows
            .retain(|row| row["profile_id"] == DEFAULT);
        profiles.refresh("x").unwrap();
        profiles.dismiss_recoverable(&old).unwrap();
        profiles.refresh("x").unwrap();
        assert!(profiles.recoverable().is_empty());
    }

    #[test]
    fn deleting_needs_the_server_and_tells_which_pictures_are_unused() {
        let setup = Setup::new();
        let cloud = setup.cloud();
        let profiles = Profiles::new(&setup.store, &cloud);
        let with = |name: &str, photo: &str| Profile {
            photo_url: Some(photo.into()),
            cover_url: Some("https://a/cover".into()),
            ..named(name)
        };
        profiles.refresh("Main").unwrap();
        profiles
            .edit(DEFAULT, |profile| {
                profile.photo_url = Some("https://a/1".into())
            })
            .unwrap();
        let first = profiles.create(with("A", "https://a/1")).unwrap().0.id;
        setup.offline(true);
        assert!(matches!(profiles.delete(&first), Err(Error::Cloud(_))));
        assert_eq!(profiles.list().len(), 2);
        setup.offline(false);
        assert_eq!(profiles.delete(&first), Ok(vec!["https://a/cover".into()]));
        profiles.refresh("x").unwrap();
        assert_eq!(names(&profiles.list()), ["Main"]);
    }

    #[test]
    fn a_late_answer_undoes_nothing_and_stays_with_its_account() {
        // Changes the profile here while the server is answering.
        struct Late {
            store: Store,
            person: Person,
        }
        let late = Arc::new(Late {
            store: Store::in_memory().unwrap(),
            person: Person::new("me"),
        });
        let http = Http::new("test");
        let (inside, mut count) = (late.clone(), 0);
        let url = serve(move |request, _, _| {
            if request.starts_with("GET /viewer_profiles") {
                count += 1;
                if count == 1 {
                    let http = Http::new("test");
                    let cloud = Cloud::new(&http, &inside.person, "http://127.0.0.1:9");
                    Profiles::new(&inside.store, &cloud)
                        .edit(DEFAULT, |profile| profile.name = "Mine".into())
                        .unwrap();
                }
                return (200, json!([Profile::first("Theirs").to_row("me")]));
            }
            (200, json!([]))
        });
        let cloud = Cloud::new(&http, &late.person, &url);
        let profiles = Profiles::new(&late.store, &cloud);
        profiles.refresh("x").unwrap();
        assert_eq!(names(&profiles.list()), ["Mine"]);
    }

    #[test]
    fn profiles_of_older_versions_still_load() {
        let old: Profile = serde_json::from_value(json!({ "id": "x", "name": "X" })).unwrap();
        assert_eq!((old.bio.as_str(), old.photo_url), ("", None));
    }
}
