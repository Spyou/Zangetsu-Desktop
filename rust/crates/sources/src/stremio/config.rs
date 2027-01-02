//! The addons of the main profile, the same on all devices of an account. The
//! server keeps them encrypted, because their links can hold keys.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use account::{
    cloud::{self, Cloud, refused},
    secrets::Vault,
};
use base::settings::Settings;
use serde_json::{Map, Value, json};

use super::{Addon, KIND, Stremio, digest_of, normalize};
use crate::{Error, Result, shelf::MAIN};

pub(super) const ALIASES: &str = "stremio.aliases";
pub(super) const INFO_REMOVED: &str = "stremio.infoRemoved";
/// Whose addons are on this PC now.
const OWNER: &str = "stremio.sync.owner";
const MOST_BYTES: usize = 1 << 20;
const MOST_ADDONS: usize = 200;
const SERVICE: &str = "stremio/v1/configuration";

fn empty() -> Value {
    json!({ "version": 1, "installations": [], "aliases": {}, "defaultMetadataRemoved": false })
}

fn wrong() -> Error {
    Error::Wrong("The saved addons can't be read".into())
}

fn is_id(id: &str) -> bool {
    id.strip_prefix("stremio_").is_some_and(|rest| {
        (1..=128).contains(&rest.len())
            && rest
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
    })
}

fn by_digest(state: &Value) -> BTreeMap<String, Value> {
    let installations = state["installations"].as_array().into_iter().flatten();
    installations
        .filter_map(|entry| {
            let digest = entry["metadata"]["urlDigest"].as_str()?;
            Some((digest.to_owned(), entry.clone()))
        })
        .collect()
}

fn texts(value: &Value) -> BTreeSet<String> {
    let list = value.as_array().into_iter().flatten();
    list.filter_map(|text| text.as_str().map(str::to_owned))
        .collect()
}

/// Joins what changed here and elsewhere since `base`, the last state that both
/// had. A deletion wins, and of a setting the side that changed it.
fn merge(base: &Value, local: &Value, remote: &Value) -> Value {
    let (before, here, mut there) = (by_digest(base), by_digest(local), by_digest(remote));
    let observed = texts(&base["deleted"]);
    let mut deleted = texts(&remote["deleted"]);
    deleted.extend(
        before
            .keys()
            .filter(|key| !here.contains_key(*key))
            .cloned(),
    );
    // Installed again after the deletion was seen.
    deleted.retain(|key| {
        !(observed.contains(key) && here.contains_key(key) && !before.contains_key(key))
    });
    for (key, entry) in here.iter().filter(|(key, _)| !deleted.contains(*key)) {
        let (old, id) = (before.get(key), &entry["metadata"]["id"]);
        let id_is_used = there.values().any(|other| other["metadata"]["id"] == *id);
        let Some(saved) = there.get_mut(key) else {
            if old.is_none() && !id_is_used {
                there.insert(key.clone(), entry.clone());
            }
            continue;
        };
        let Some(old) = old.filter(|old| *old != entry) else {
            continue;
        };
        let fields = entry["metadata"].as_object().into_iter().flatten();
        for (field, mine) in fields {
            if ["id", "urlDigest", "createdAt", "revision"].contains(&field.as_str()) {
                continue;
            }
            let (then, theirs) = (&old["metadata"][field], &saved["metadata"][field]);
            if field == "hiddenCatalogs" {
                let (then, mine, mut all) = (texts(then), texts(mine), texts(theirs));
                all.retain(|name| !(then.contains(name) && !mine.contains(name)));
                all.extend(mine.difference(&then).cloned());
                saved["metadata"][field] = json!(all);
            } else if then != mine && then == theirs {
                saved["metadata"][field] = mine.clone();
            }
        }
    }
    there.retain(|key, _| !deleted.contains(key));
    let id = |entry: &Value| {
        entry["metadata"]["id"]
            .as_str()
            .unwrap_or_default()
            .to_owned()
    };
    let ids: HashMap<String, String> = here
        .iter()
        .filter_map(|(key, entry)| Some((id(entry), id(there.get(key)?))))
        .collect();
    let mut aliases: BTreeMap<String, String> = BTreeMap::new();
    for state in [remote, local] {
        for (alias, target) in state["aliases"].as_object().into_iter().flatten() {
            let target = target.as_str().unwrap_or_default();
            let moved = ids.get(target).filter(|_| std::ptr::eq(state, local));
            aliases.insert(alias.clone(), moved.map_or(target, String::as_str).into());
        }
    }
    aliases.extend(
        ids.iter()
            .filter(|(old, new)| old != new)
            .map(|(old, new)| (old.clone(), new.clone())),
    );
    let valid: BTreeSet<String> = there.values().map(id).collect();
    aliases.retain(|alias, target| !valid.contains(alias) && valid.contains(target));
    let removed = [remote, local]
        .iter()
        .any(|state| state["defaultMetadataRemoved"] == true);
    json!({
        "version": 1,
        "installations": there.into_values().collect::<Vec<_>>(),
        "aliases": aliases,
        "defaultMetadataRemoved": removed,
        "deleted": deleted,
    })
}

/// The order of the addons in the list means nothing.
fn is_same(left: &Value, right: &Value) -> bool {
    let rest = |state: &Value| {
        let mut state = state.as_object().cloned().unwrap_or_default();
        state.remove("installations");
        state.retain(|_, value| !matches!(value, Value::Array(list) if list.is_empty()));
        state
    };
    by_digest(left) == by_digest(right) && rest(left) == rest(right)
}

fn without_deleted(state: &Value) -> Value {
    let mut state = state.clone();
    if let Some(state) = state.as_object_mut() {
        state.remove("deleted");
    }
    state
}

impl Stremio {
    /// The main profile's addons, for the account and for backups. It holds the
    /// links, so only give it away encrypted.
    pub fn export(&self) -> Result<Value> {
        let settings = Settings::new(self.shelf.store());
        let mut installations = Vec::new();
        for mut addon in self.addons(MAIN)? {
            let url = self.link(&addon.id)?;
            addon.revision = 0;
            installations.push(json!({ "metadata": addon, "url": url }));
        }
        let aliases: Map<String, Value> = settings.get(ALIASES).unwrap_or_default();
        Ok(json!({
            "version": 1,
            "defaultMetadataRemoved": settings.get(INFO_REMOVED).unwrap_or(false),
            "aliases": aliases,
            "installations": installations,
        }))
    }

    /// Adds the addons of a backup. With `replace`, the main profile has exactly
    /// these afterwards. Changes nothing when a part can't be read.
    pub fn restore(&self, state: &Value, replace: bool) -> Result<()> {
        let entries = state["installations"].as_array().ok_or_else(wrong)?;
        if state["version"] != 1
            || entries.len() > MOST_ADDONS
            || state.to_string().len() > MOST_BYTES
        {
            return Err(wrong());
        }
        let mut new = Vec::new();
        for entry in entries {
            let addon: Addon =
                serde_json::from_value(entry["metadata"].clone()).map_err(|_| wrong())?;
            let url = entry["url"].as_str().ok_or_else(wrong)?;
            let url = normalize(url).map_err(|_| wrong())?;
            if !is_id(&addon.id) || addon.url_digest != digest_of(&url) {
                return Err(wrong());
            }
            new.push((addon, url));
        }
        let _one_at_a_time = self.lock_changes();
        let all = self.shelf.all_sources::<Addon>(KIND)?;
        // Of the same addon, the account's id wins over the one on this PC.
        let mine: BTreeSet<String> = self
            .addons(MAIN)?
            .into_iter()
            .map(|addon| addon.id)
            .collect();
        let settings = Settings::new(self.shelf.store());
        let mut aliases: BTreeMap<String, String> = if replace {
            BTreeMap::new()
        } else {
            settings.get(ALIASES).unwrap_or_default()
        };
        let mut moved = HashMap::new();
        let mut kept = BTreeSet::new();
        for (mut addon, url) in new {
            let twin = all.iter().find(|other| {
                other.data.url_digest == addon.url_digest && !(replace && mine.contains(&other.id))
            });
            if let Some(twin) = twin.filter(|twin| twin.id != addon.id) {
                aliases.insert(addon.id.clone(), twin.id.clone());
                moved.insert(addon.id.clone(), twin.id.clone());
                addon.id = twin.id.clone();
            }
            let old = all.iter().find(|other| other.id == addon.id);
            addon.revision = old.map_or(0, |old| old.data.revision + 1);
            self.save_link(&addon.id, &url)?;
            self.shelf.put_source(MAIN, KIND, "", &addon.id, &addon)?;
            self.shelf
                .set_on(MAIN, KIND, "", &addon.id, addon.enabled)?;
            kept.insert(addon.id);
        }
        for (alias, target) in state["aliases"].as_object().into_iter().flatten() {
            let target = target.as_str().unwrap_or_default();
            let target = moved.get(target).map_or(target, String::as_str);
            if is_id(alias) && alias != target {
                aliases.insert(alias.clone(), target.into());
            }
        }
        if replace {
            for old in self.addons(MAIN)? {
                if !kept.contains(&old.id) {
                    self.shelf.remove_source(MAIN, KIND, "", &old.id)?;
                }
            }
            settings.set(INFO_REMOVED, &(state["defaultMetadataRemoved"] == true))?;
        }
        let there: BTreeSet<String> = self
            .shelf
            .all_sources::<Value>(KIND)?
            .into_iter()
            .map(|addon| addon.id)
            .collect();
        aliases.retain(|alias, target| !there.contains(alias) && there.contains(target));
        settings.set(ALIASES, &aliases)?;
        self.drop_unused_links()
    }

    fn state_key(owner: &str) -> String {
        format!("stremio.sync.state.{owner}")
    }

    /// The last state that the account and this PC both had, and what was here
    /// when the account was used last.
    fn saved(&self, owner: &str) -> Result<Option<Value>> {
        let settings = Settings::new(self.shelf.store());
        let Some(saved) = settings.get::<String>(&Self::state_key(owner)) else {
            return Ok(None);
        };
        let text = self.vault().unlock(&saved)?;
        Ok(text.and_then(|text| serde_json::from_str(&text).ok()))
    }

    fn save(&self, vault: &Vault<'_>, owner: &str, base: &Value, here: &Value) -> Result<()> {
        let state = json!({ "base": base, "configuration": here }).to_string();
        Ok(Settings::new(self.shelf.store()).set(&Self::state_key(owner), &vault.lock(&state)?)?)
    }

    /// Call it when another account, or none, is signed in. Every account has
    /// its own addons. The first one on this PC takes what is there.
    pub fn use_account(&self, owner: &str) -> Result<()> {
        let settings = Settings::new(self.shelf.store());
        let now: Option<String> = settings.get(OWNER);
        if now.as_deref() == Some(owner) {
            return Ok(());
        }
        if let Some(now) = now {
            let base = self.saved(&now)?.map(|mut saved| saved["base"].take());
            let here = self.export()?;
            self.save(&self.vault(), &now, &base.unwrap_or_default(), &here)?;
            let next = self.saved(owner)?;
            let first_time = next.is_none();
            let next = next.map_or_else(empty, |mut saved| saved["configuration"].take());
            self.restore(&next, true)?;
            if first_time {
                self.add_info()?;
            }
        }
        Ok(settings.set(OWNER, owner)?)
    }

    /// Joins the addons here with those of the account. Says whether something
    /// here changed.
    pub fn sync(&self, cloud: &Cloud<'_>) -> Result<bool> {
        let session = cloud.session().map_err(from_cloud)?;
        let owner = session.owner.clone();
        self.use_account(&owner)?;
        let ask = |body: &Value| session.service(SERVICE, body).map_err(from_cloud);
        let base = self.saved(&owner)?.map(|mut saved| saved["base"].take());
        let base = base.unwrap_or_default();
        let mut answer = ask(&json!({}))?;
        for _ in 0..3 {
            let remote = match &answer["configuration"] {
                Value::Null => empty(),
                remote => remote.clone(),
            };
            let local = self.export()?;
            let merged = merge(&base, &local, &remote);
            if !is_same(&merged, &remote) {
                answer = ask(&json!({
                    "expectedVersion": answer["version"], "configuration": merged,
                }))?;
                if answer["accepted"] != true {
                    // Another device was faster: join with its state.
                    continue;
                }
            }
            let accepted = match &answer["configuration"] {
                Value::Null => merged,
                accepted => accepted.clone(),
            };
            session.check().map_err(from_cloud)?;
            if self.export()? != local {
                // The person changed something meanwhile.
                continue;
            }
            let wanted = without_deleted(&accepted);
            let changed = !is_same(&local, &wanted);
            if changed {
                self.restore(&wanted, true)?;
            }
            self.save(&self.vault(), &owner, &accepted, &self.export()?)?;
            return Ok(changed);
        }
        Err(from_cloud(refused("busy")))
    }
}

fn from_cloud(error: cloud::Error) -> Error {
    Error::Account(error)
}
