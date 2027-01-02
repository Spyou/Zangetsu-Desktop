//! Which sources a backup had, so that the app can offer to install them
//! again. Installing comes with the sources themselves (tasks 14 and 15).

use serde_json::Value;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    Zangetsu,
    CloudStream,
    Aniyomi,
    Mihon,
    LnReader,
    Mangayomi,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Wanted {
    pub kind: Kind,
    /// The source's id inside its repo.
    pub id: String,
    pub name: String,
    /// Empty when the backup doesn't say from which repo it is.
    pub repo: String,
}

pub(crate) fn wanted(sources: &Value) -> Vec<Wanted> {
    let rows = |name: &str| sources[name].as_array().cloned().unwrap_or_default();
    let text = |row: &Value, name: &str| row[name].as_str().unwrap_or_default().to_owned();
    let mut wanted = Vec::new();
    for row in rows("providers") {
        let id = text(&row, "name");
        let shown = text(&row, "displayName");
        wanted.push(Wanted {
            kind: Kind::Zangetsu,
            name: if shown.is_empty() { id.clone() } else { shown },
            id,
            repo: text(&row, "originRepoUrl"),
        });
    }
    for row in rows("csPlugins") {
        let id = text(&row, "internalName");
        wanted.push(Wanted {
            kind: Kind::CloudStream,
            name: id.clone(),
            id,
            repo: text(&row, "repoUrl"),
        });
    }
    for (kind, list) in [
        (Kind::Aniyomi, "aniyomiPkgs"),
        (Kind::Mihon, "mihonPkgs"),
        (Kind::LnReader, "lnreaderPkgs"),
        (Kind::Mangayomi, "mangayomiSourceKeys"),
    ] {
        for id in rows(list).iter().filter_map(Value::as_str) {
            wanted.push(Wanted {
                kind,
                id: id.into(),
                name: id.into(),
                repo: String::new(),
            });
        }
    }
    wanted.retain(|source| !source.id.is_empty());
    let mut seen = std::collections::HashSet::new();
    wanted.retain(|source| seen.insert((source.kind, source.id.clone(), source.repo.clone())));
    wanted
}
