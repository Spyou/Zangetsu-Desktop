//! Every kind of source together, for what counts for all of them.

use std::{path::PathBuf, sync::Arc, time::Duration};

use account::secrets::Secrets;
use base::{http::Http, proxy::Proxy, store::Store};
use engines::Programs;
use scripts::web::Web;
use serde_json::Value;

use crate::{
    Error, Ground, Result,
    cloudstream::{CloudStream, Event},
    extensions::{Extensions, Flavor},
    index,
    lane::Lane,
    mangayomi::Mangayomi,
    nuvio::Nuvio,
    passes::{Passes, Session},
    repo_link,
    shelf::{Kind, Shelf},
    stremio::{self, Stremio},
    zangetsu::Sources,
};

/// Extensions can have 20 MB, and some connections are slow.
const DOWNLOAD: Duration = Duration::from_secs(180);
pub(crate) const FLAVORS: [Flavor; 2] = [Flavor::Aniyomi, Flavor::Mihon];

pub struct Folders {
    /// The files of the sources.
    pub files: PathBuf,
    /// What the engines keep.
    pub data: PathBuf,
    /// Where the engines are.
    pub programs: PathBuf,
}

pub struct All {
    http: Http,
    pub shelf: Shelf,
    pub lane: Arc<Lane>,
    pub passes: Arc<Passes>,
    pub zangetsu: Sources,
    pub nuvio: Nuvio,
    pub stremio: Stremio,
    pub mangayomi: Mangayomi,
    pub cloudstream: CloudStream,
    pub extensions: Extensions,
}

impl All {
    /// Starts no engine yet. `event` is called from other threads.
    pub fn new(
        store: Arc<Store>,
        secrets: Arc<dyn Secrets>,
        folders: Folders,
        user_agent: &str,
        event: impl Fn(Event) + Send + Sync + 'static,
    ) -> Result<Self> {
        let passes = Arc::new(Passes::new(store.clone(), secrets.clone()));
        let known = passes.clone();
        let web = Arc::new(Web::new(move |url| known.for_url(url)));
        let http = Http::with_limit(user_agent, DOWNLOAD);
        let addons = Http::with_limit(user_agent, stremio::WAIT);
        let https = vec![http.clone(), addons.clone()];
        let ground = Ground {
            lane: Arc::new(Lane::new(secrets.clone(), https, web.clone())?),
            shelf: Shelf::new(store, folders.files),
            http: http.clone(),
            passes: passes.clone(),
            programs: Programs::new(folders.programs),
            data: folders.data,
        };
        let shelf = &ground.shelf;
        Ok(Self {
            http: http.clone(),
            shelf: shelf.clone(),
            lane: ground.lane.clone(),
            passes,
            zangetsu: Sources::new(shelf.clone(), http.clone(), web.clone()),
            nuvio: Nuvio::new(shelf.clone(), http, web.clone()),
            stremio: Stremio::new(shelf.clone(), addons, secrets),
            mangayomi: Mangayomi::new(&ground, web),
            cloudstream: CloudStream::new(ground.clone(), event),
            extensions: Extensions::new(ground),
        })
    }

    /// Adds a repo or addon of any kind, and says which kind it was. Short codes
    /// work too.
    pub fn add(&self, profile: &str, pasted: &str) -> Result<Kind> {
        self.shelf.check_own(profile)?;
        let link = repo_link::resolve(pasted, self.lane.proxy()?.as_ref())?;
        let link = link.replace("stremio://", "https://");
        let bytes = index::download(&self.http, &link);
        let kind = match &bytes {
            Ok(bytes) => kind_of(bytes),
            Err(_) => None,
        };
        let kind = match kind {
            Some(kind) => kind,
            // Perhaps the folder of an extension repo.
            None => {
                let folder = index::repo_folder(&link)?;
                let found = index::fetch(&self.http, &folder);
                // The first answer says best why it can't be reached.
                let found = bytes.and(found)?;
                extension_kind(found.iter().map(|one| one.package.as_str()))
            }
        };
        match kind {
            Kind::Zangetsu => drop(self.zangetsu.add_repo(profile, &link)?),
            Kind::Nuvio => drop(self.nuvio.add_repo(profile, &link)?),
            Kind::Stremio => drop(self.stremio.install(profile, &link)?),
            Kind::Mangayomi => drop(self.mangayomi.add_repo(profile, &link)?),
            Kind::CloudStream => drop(self.cloudstream.add_repo(profile, &link)?),
            Kind::Aniyomi => drop(self.extensions.add_repo(profile, Flavor::Aniyomi, &link)?),
            Kind::Mihon => drop(self.extensions.add_repo(profile, Flavor::Mihon, &link)?),
            Kind::LnReader => return Err(Error::Wrong("Novel plugins don't work yet".into())),
        }
        Ok(kind)
    }

    /// Nothing may go the old way any more, so the engines start again.
    pub fn set_proxy(&self, proxy: Option<Proxy>) -> Result<()> {
        let changed = self.lane.set_proxy(proxy);
        self.stop();
        changed
    }

    /// The person passed a site's check in the browser window.
    pub fn passed(&self, sessions: Vec<Session>) -> Result<()> {
        for session in sessions {
            self.passes.keep(session)?;
        }
        self.mangayomi.passes_changed()?;
        self.cloudstream.passes_changed()?;
        self.extensions.passes_changed()?;
        self.forget_checks()
    }

    /// Call it about once a minute: it gives the memory of unused ones back.
    pub fn stop_idle(&self) {
        self.zangetsu.stop_idle();
        self.mangayomi.stop_idle();
        self.cloudstream.stop_idle();
        self.extensions.stop_idle();
    }

    /// Ends the programs outside the app.
    pub fn stop(&self) {
        self.mangayomi.stop_helper();
        self.cloudstream.stop();
        self.extensions.stop();
    }

    /// Reads the repos of a profile again and updates what it has. `done` gets
    /// the name of each source, and why it failed if it did. Those keep their
    /// old version. Repos that can't be reached are left out.
    pub fn update_all(&self, profile: &str, mut done: impl FnMut(&str, Result<()>)) -> Result<()> {
        self.zangetsu.refresh_repos(profile)?;
        for (repo, offer) in self.zangetsu.updates(profile)? {
            done(&offer.name, self.zangetsu.update(&repo, &offer));
        }
        for repo in self.mangayomi.repos(profile)? {
            let _ = self.mangayomi.refresh_repo(&repo.url);
        }
        for (repo, offer) in self.mangayomi.updates(profile)? {
            done(&offer.name, self.mangayomi.update(&repo, &offer));
        }
        for repo in self.nuvio.repos(profile)? {
            let _ = self.nuvio.refresh_repo(&repo.url);
        }
        for repo in self.cloudstream.repos(profile)? {
            let _ = self.cloudstream.refresh_repo(&repo.url);
        }
        for (repo, plugin) in self.cloudstream.updates(profile)? {
            done(&plugin.name, self.cloudstream.update(&repo, &plugin));
        }
        for flavor in FLAVORS {
            for repo in self.extensions.repos(profile, flavor)? {
                let _ = self.extensions.refresh_repo(flavor, &repo.url);
            }
            for (repo, offer) in self.extensions.updates(profile, flavor)? {
                done(&offer.name, self.extensions.update(flavor, &repo, &offer));
            }
        }
        Ok(())
    }
}

/// Aniyomi and Mihon repos look the same, except for the names inside.
fn extension_kind<'a>(packages: impl Iterator<Item = &'a str>) -> Kind {
    let (mut video, mut all) = (0, 0);
    for package in packages {
        all += 1;
        video += usize::from(package.contains("animeextension"));
    }
    if video * 2 > all {
        Kind::Aniyomi
    } else {
        Kind::Mihon
    }
}

/// What the file behind a link is for.
fn kind_of(bytes: &[u8]) -> Option<Kind> {
    let file: Value = serde_json::from_slice(bytes).ok()?;
    let has = |name: &str| file[name].is_array();
    if has("pluginLists") {
        return Some(Kind::CloudStream);
    }
    if has("scrapers") {
        return Some(Kind::Nuvio);
    }
    if has("resources") && file["id"].is_string() {
        return Some(Kind::Stremio);
    }
    if has("sources") {
        return Some(Kind::Zangetsu);
    }
    let list = file.pointer("/extensionList/extensions").unwrap_or(&file);
    let list = list.as_array()?;
    let first = list.first()?;
    if first["sourceCodeUrl"].is_string() {
        return Some(Kind::Mangayomi);
    }
    if first["pkg"].is_string() || first["packageName"].is_string() {
        let name = |one: &'_ Value| -> Option<String> {
            let name = one["pkg"].as_str().or(one["packageName"].as_str())?;
            Some(name.to_owned())
        };
        let names: Vec<String> = list.iter().filter_map(name).collect();
        return Some(extension_kind(names.iter().map(String::as_str)));
    }
    // A novel plugin has its file, its site and a text for its id.
    let novel = first["id"].is_string() && first["site"].is_string() && first["url"].is_string();
    novel.then_some(Kind::LnReader)
}

#[cfg(test)]
mod tests;
