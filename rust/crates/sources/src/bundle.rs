//! The sources part of a backup, in the form of the phones: links and ids, and
//! no code. Restoring downloads everything again.

use std::collections::BTreeSet;

use base::settings::Settings;
use serde_json::{Map, Value, json};

use crate::{
    Error, Result,
    all::{All, FLAVORS},
    cloudstream::{self, tag},
    extensions::{Extension, Flavor},
    mangayomi, nuvio,
    shelf::{Kind, MAIN},
    web_link, zangetsu,
};

/// Kinds with the phones' names for their sources, their repos and the list of
/// repos.
const KINDS: [(Kind, &str, &str, &str); 6] = [
    (Kind::Zangetsu, "js", "repo", "jsRepoUrls"),
    (Kind::CloudStream, "cs", "csrepo", "csRepoUrls"),
    (Kind::Aniyomi, "ani", "anirepo", "aniyomiRepoUrls"),
    (Kind::Mihon, "mihon", "mihonrepo", "mihonRepoUrls"),
    (Kind::Mangayomi, "mg", "mgrepo", "mangayomiRepoUrls"),
    (Kind::Nuvio, "nuvio", "nuviorepo", ""),
];

/// Nuvio fields that may leave the PC. Passwords may not.
const OPEN_FIELDS: [&str; 4] = ["text", "select", "toggle", "number"];

/// How the phones call a source in the lists of the profiles.
fn list_key(kind: Kind, repo: &str, id: &str) -> String {
    match kind {
        Kind::Zangetsu => format!("{repo}::{id}"),
        Kind::CloudStream => format!("{id}@{}", tag(repo)),
        Kind::Nuvio => format!("{}:{id}", repo.to_lowercase()),
        _ => id.to_owned(),
    }
}

struct Lists<'a> {
    lists: &'a Value,
    /// Who restores, when the backup doesn't say whose a source is.
    profile: &'a str,
}

impl Lists<'_> {
    fn owners(&self, name: &str, key: &str) -> Vec<String> {
        if self.lists["version"] != 1 {
            return vec![self.profile.into()];
        }
        let owners = self.lists["owners"][name][key].as_array();
        // Things from before there were profiles belong to the main one.
        owners.map_or_else(
            || vec![MAIN.into()],
            |owners| {
                let owners = owners.iter().filter_map(Value::as_str);
                owners.map(str::to_owned).collect()
            },
        )
    }

    fn is_on(&self, name: &str, key: &str, who: &str) -> bool {
        let off = self.lists["off"][name][key].as_array();
        !off.is_some_and(|off| off.iter().any(|one| one == who))
    }
}

fn texts(list: &Value) -> Vec<String> {
    let list = list.as_array().into_iter().flatten();
    list.filter_map(Value::as_str).map(str::to_owned).collect()
}

impl All {
    /// What a backup gets. Addons aren't in here: see `Stremio::export`.
    pub fn backup(&self) -> Result<Value> {
        let shelf = &self.shelf;
        let mut backup = json!({});
        let (mut owners, mut off) = (json!({}), json!({}));
        for (kind, name, repo_name, urls) in KINDS {
            let repos = shelf.all_repos::<Value>(kind)?;
            if !urls.is_empty() {
                backup[urls] = repos.iter().map(|repo| repo.url.as_str()).collect();
            }
            for user in shelf.all_users(kind)? {
                let (name, key) = if user.id.is_empty() {
                    (repo_name, user.repo)
                } else {
                    (name, list_key(kind, &user.repo, &user.id))
                };
                let add = |lists: &mut Value| {
                    let list = &mut lists[name][&key];
                    if !list.is_array() {
                        *list = json!([]);
                    }
                    if let Some(list) = list.as_array_mut() {
                        list.push(user.who.as_str().into());
                    }
                };
                if !user.on {
                    add(&mut off);
                }
                add(&mut owners);
            }
        }
        let uses: Map<String, Value> = shelf
            .all_shared()?
            .into_iter()
            .map(|(who, shared)| (who, shared.into()))
            .collect();
        backup["profileSources"] =
            json!({ "version": 1, "uses": uses, "owners": owners, "off": off });

        let mut settings = Map::new();
        let providers = shelf.all_sources::<zangetsu::Offer>(Kind::Zangetsu)?;
        backup["providers"] = providers
            .iter()
            .map(|source| {
                let offer = &source.data;
                let join = |file: &str| {
                    let link = web_link(&source.repo).ok()?.join(file.trim()).ok()?;
                    Some(String::from(link))
                };
                let changed = self.zangetsu.settings(&offer.id);
                if changed.as_object().is_some_and(|all| !all.is_empty()) {
                    settings.insert(offer.id.clone(), changed);
                }
                json!({
                    "name": offer.id, "url": join(&offer.file), "version": offer.version,
                    "enabled": true, "originRepoUrl": source.repo, "displayName": offer.name,
                    "logoUrl": offer.logo.as_deref().and_then(join).unwrap_or_default(),
                })
            })
            .collect();
        backup["settings"] = settings.into();
        let plugins = shelf.all_sources::<Value>(Kind::CloudStream)?;
        backup["csPlugins"] = plugins
            .iter()
            .map(|plugin| json!({ "internalName": plugin.id, "repoUrl": plugin.repo }))
            .collect();
        for (kind, name) in [
            (Kind::Aniyomi, "aniyomiPkgs"),
            (Kind::Mihon, "mihonPkgs"),
            (Kind::Mangayomi, "mangayomiSourceKeys"),
        ] {
            let sources = shelf.all_sources::<Value>(kind)?;
            backup[name] = sources.into_iter().map(|source| source.id).collect();
        }
        backup["nuvioState"] = self.nuvio_state()?;
        Ok(backup)
    }

    fn nuvio_state(&self) -> Result<Value> {
        let mut settings = Map::new();
        for plugin in self.shelf.all_sources::<nuvio::Scraper>(Kind::Nuvio)? {
            let changed = self.nuvio.settings(&plugin.repo, &plugin.id);
            let Some(mut changed) = changed.as_object().cloned().filter(|all| !all.is_empty())
            else {
                continue;
            };
            // One that can't say which fields are passwords keeps them here.
            let fields = self.nuvio.settings_fields(&plugin.repo, &plugin.id);
            let fields = fields.unwrap_or_default();
            changed.retain(|name, _| {
                let field = fields
                    .iter()
                    .find(|field| [&field["id"], &field["key"]].iter().any(|id| *id == name));
                field.is_some_and(|field| {
                    OPEN_FIELDS.contains(&field["type"].as_str().unwrap_or_default())
                })
            });
            if !changed.is_empty() {
                let key = list_key(Kind::Nuvio, &plugin.repo, &plugin.id);
                settings.insert(key, changed.into());
            }
        }
        let repos = self.shelf.all_repos::<nuvio::About>(Kind::Nuvio)?;
        let repos: Value = repos
            .iter()
            .map(|repo| json!({ "url": repo.url, "name": repo.data.name }))
            .collect();
        let users = self.shelf.all_users(Kind::Nuvio)?.into_iter();
        let off: BTreeSet<String> = users
            .filter(|user| !user.on && user.who == MAIN)
            .map(|user| list_key(Kind::Nuvio, &user.repo, &user.id))
            .collect();
        Ok(json!({ "repos": repos, "disabledScrapers": off, "settings": settings }))
    }

    /// Adds what a backup has, and removes nothing. Gives the names of what
    /// didn't work; the rest is there. `next` gets each name before it starts.
    pub fn restore(
        &self,
        profile: &str,
        backup: &Value,
        mut next: impl FnMut(&str),
    ) -> Result<Vec<String>> {
        self.shelf.check_own(profile)?;
        let lists = Lists {
            lists: &backup["profileSources"],
            profile,
        };
        let known = self.shelf.all_shared()?;
        for (who, shared) in lists.lists["uses"].as_object().into_iter().flatten() {
            let is_new = who != MAIN && !known.iter().any(|(other, _)| other == who);
            if let (true, Some(shared)) = (is_new, shared.as_bool()) {
                self.shelf.set_uses_main(who, shared)?;
            }
        }
        let mut failed = Vec::new();
        for (kind, _, name, urls) in KINDS {
            let urls = if kind == Kind::Nuvio {
                let repos = backup["nuvioState"]["repos"].as_array();
                let repos = repos.into_iter().flatten();
                repos
                    .filter_map(|repo| Some(repo["url"].as_str()?.to_owned()))
                    .collect()
            } else {
                texts(&backup[urls])
            };
            for url in urls {
                next(&url);
                let owners = lists.owners(name, &url);
                if self.restore_repo(kind, &url, &owners).is_err() {
                    failed.push(url);
                }
            }
        }
        for (kind, name, repo, id) in wanted(backup) {
            let shown = id.rsplit([':', '.']).next().unwrap_or(&id).to_owned();
            next(&shown);
            let key = list_key(kind, &repo, &id);
            let owners = lists.owners(name, &key);
            let done = self.restore_source(kind, &repo, &id, &owners);
            let Ok(repo) = done else {
                failed.push(shown);
                continue;
            };
            for who in &owners {
                if !lists.is_on(name, &key, who) && !self.shelf.uses_main(who) {
                    self.shelf.set_on(who, kind, &repo, &id, false)?;
                }
            }
        }
        self.restore_settings(backup, &lists)?;
        Ok(failed)
    }

    fn restore_repo(&self, kind: Kind, url: &str, owners: &[String]) -> Result<()> {
        let has = self.shelf.users(kind, url)?;
        for who in owners {
            if has.contains(who) || self.shelf.uses_main(who) {
                continue;
            }
            if !self.shelf.users(kind, url)?.is_empty() && kind != Kind::Nuvio {
                self.shelf.give(who, kind, url, "")?;
                continue;
            }
            match kind {
                Kind::Zangetsu => drop(self.zangetsu.add_repo(who, url)?),
                Kind::CloudStream => drop(self.cloudstream.add_repo(who, url)?),
                Kind::Aniyomi => drop(self.extensions.add_repo(who, Flavor::Aniyomi, url)?),
                Kind::Mihon => drop(self.extensions.add_repo(who, Flavor::Mihon, url)?),
                Kind::Mangayomi => drop(self.mangayomi.add_repo(who, url)?),
                Kind::Nuvio => drop(self.nuvio.add_repo(who, url)?),
                Kind::Stremio | Kind::LnReader => {}
            }
        }
        Ok(())
    }

    /// Gives the repo under which it is saved here.
    fn restore_source(
        &self,
        kind: Kind,
        repo: &str,
        id: &str,
        owners: &[String],
    ) -> Result<String> {
        let users = || self.shelf.all_users(kind);
        let is_it = |other_repo: &str, other: &str| {
            other == id && (repo.is_empty() || other_repo == repo || other_repo.is_empty())
        };
        for who in owners {
            if self.shelf.uses_main(who) {
                continue;
            }
            let users = users()?;
            let mut here = users.iter().filter(|user| is_it(&user.repo, &user.id));
            match here.next() {
                Some(here) => self.shelf.give(who, kind, &here.repo, id)?,
                None => self.install(kind, who, repo, id)?,
            }
        }
        let users = users()?;
        let here = users.iter().find(|user| is_it(&user.repo, &user.id));
        // Nobody of them has a list of their own.
        Ok(here.map(|here| here.repo.clone()).unwrap_or_default())
    }

    fn install(&self, kind: Kind, who: &str, repo: &str, id: &str) -> Result<()> {
        let shelf = &self.shelf;
        let gone = || Error::Wrong("No repo has this source any more".into());
        match kind {
            Kind::Zangetsu => {
                let repos = shelf.all_repos::<zangetsu::Manifest>(kind)?;
                let found = repos.iter().find(|one| one.url == repo);
                let offer = found.and_then(|repo| {
                    let mut offers = repo.data.sources.iter();
                    offers.find(|offer| offer.id == id)
                });
                self.zangetsu.install(who, repo, offer.ok_or_else(gone)?)
            }
            Kind::CloudStream => {
                let repos = shelf.all_repos::<cloudstream::Plugins>(kind)?;
                let found = repos.iter().find(|one| one.url == repo);
                let plugin = found.and_then(|repo| {
                    let mut plugins = repo.data.plugins.iter();
                    plugins.find(|plugin| plugin.internal_name == id)
                });
                self.cloudstream
                    .install(who, repo, plugin.ok_or_else(gone)?)
            }
            Kind::Aniyomi | Kind::Mihon => {
                let flavor = FLAVORS[usize::from(kind == Kind::Mihon)];
                let repos = shelf.all_repos::<Vec<Extension>>(kind)?;
                let offers = repos.iter().flat_map(|repo| {
                    let offers = repo.data.iter().filter(|offer| offer.package == id);
                    offers.map(move |offer| (repo, offer))
                });
                let newest = offers.max_by_key(|(_, offer)| offer.code);
                let (repo, offer) = newest.ok_or_else(gone)?;
                self.extensions.install(who, flavor, &repo.url, offer)
            }
            Kind::Mangayomi => {
                let repos = shelf.all_repos::<Vec<mangayomi::Offer>>(kind)?;
                let mut offers = repos
                    .iter()
                    .flat_map(|repo| repo.data.iter().map(move |offer| (repo, offer)));
                let found = offers.find(|(repo, offer)| offer.key(&repo.url) == id);
                let (repo, offer) = found.ok_or_else(gone)?;
                self.mangayomi.install(who, &repo.url, offer)
            }
            Kind::Nuvio | Kind::Stremio | Kind::LnReader => Ok(()),
        }
    }

    fn restore_settings(&self, backup: &Value, lists: &Lists<'_>) -> Result<()> {
        let settings = Settings::new(self.shelf.store());
        for (id, changed) in backup["settings"].as_object().into_iter().flatten() {
            if changed.is_object() {
                settings.set(&format!("source.settings.{id}"), changed)?;
            }
        }
        let state = &backup["nuvioState"];
        let off = texts(&state["disabledScrapers"]);
        for plugin in self.shelf.all_sources::<nuvio::Scraper>(Kind::Nuvio)? {
            let key = list_key(Kind::Nuvio, &plugin.repo, &plugin.id);
            let changed = &state["settings"][&key];
            if changed.is_object() {
                let mut all = self.nuvio.settings(&plugin.repo, &plugin.id);
                for (name, value) in changed.as_object().into_iter().flatten() {
                    all[name] = value.clone();
                }
                self.nuvio.save_settings(&plugin.repo, &plugin.id, &all)?;
            }
            for who in self.shelf.users(Kind::Nuvio, &plugin.repo)? {
                let main_off = who == MAIN || lists.lists["version"] != 1;
                let is_off = main_off && off.contains(&key) || !lists.is_on("nuvio", &key, &who);
                if is_off {
                    self.nuvio.set_on(&who, &plugin.repo, &plugin.id, false)?;
                }
            }
        }
        Ok(())
    }
}

/// Every source in the backup: kind, name of its list, repo and id. The repo is
/// empty when the backup doesn't say it.
fn wanted(backup: &Value) -> Vec<(Kind, &'static str, String, String)> {
    let mut found = Vec::new();
    let rows = |name: &str| backup[name].as_array().cloned().unwrap_or_default();
    for (list, kind, name, repo, id) in [
        ("providers", Kind::Zangetsu, "js", "originRepoUrl", "name"),
        (
            "csPlugins",
            Kind::CloudStream,
            "cs",
            "repoUrl",
            "internalName",
        ),
    ] {
        for row in rows(list) {
            let text = |name: &str| row[name].as_str().unwrap_or_default().to_owned();
            found.push((kind, name, text(repo), text(id)));
        }
    }
    for (list, kind, name) in [
        ("aniyomiPkgs", Kind::Aniyomi, "ani"),
        ("mihonPkgs", Kind::Mihon, "mihon"),
        ("mangayomiSourceKeys", Kind::Mangayomi, "mg"),
    ] {
        for id in texts(&backup[list]) {
            found.push((kind, name, String::new(), id));
        }
    }
    found.retain(|(_, _, _, id)| !id.is_empty());
    found
}
