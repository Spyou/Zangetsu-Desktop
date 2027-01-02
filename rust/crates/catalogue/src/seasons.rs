//! The seasons of an anime. AniList has each as an entry of its own.

use std::{
    collections::{BTreeMap, HashMap, HashSet},
    time::Duration,
};

use base::answers::Answers;
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::{
    Result, Web, anilist, episodes,
    ids::{Kind, Show},
    json::{each, text, whole},
};

const MOST: usize = 8;
const FRESH: Duration = Duration::from_secs(7 * 24 * 60 * 60);

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Season {
    pub number: i64,
    pub title: String,
    /// Opens it.
    pub url: String,
    pub cover: Option<String>,
    pub episodes: Option<i64>,
    #[serde(default)]
    pub is_this: bool,
}

#[derive(Clone)]
struct Entry {
    id: i64,
    mal: Option<i64>,
    title: String,
    cover: Option<String>,
    episodes: Option<i64>,
}

impl Entry {
    fn show(&self) -> Show {
        let id = match self.mal {
            Some(mal) => format!("mal:{mal}"),
            None => format!("al:{}", self.id),
        };
        Show::new(Kind::Anime, id)
    }
}

#[derive(Default)]
struct Chart {
    /// By AniList's number.
    entries: HashMap<i64, Entry>,
    /// Those before and after each one that was looked at.
    near: HashMap<i64, Vec<(String, i64)>>,
}

impl Chart {
    fn read(&mut self, web: &Web<'_>, media: &serde_json::Value) -> Option<i64> {
        let id = whole(&media["id"])?;
        let entry = Entry {
            id,
            mal: whole(&media["idMal"]),
            title: anilist::names(&media["title"], web.language).0,
            cover: text(&media["coverImage"]["large"]),
            episodes: whole(&media["episodes"]),
        };
        self.entries.insert(id, entry);
        let edges = &media["relations"]["edges"];
        if edges.is_array() {
            let near = each(edges, |edge| {
                let relation = text(&edge["relationType"])?;
                let node = &edge["node"];
                let other = self.read(web, node)?;
                let format = text(&node["format"]);
                let is_season = format
                    .is_none_or(|format| matches!(format.as_str(), "TV" | "TV_SHORT" | "ONA"));
                is_season.then_some((relation, other))
            });
            self.near.insert(id, near);
        }
        Some(id)
    }

    /// Also reads the neighbours of the neighbours: AniList doesn't allow many
    /// questions in a minute.
    fn look(&mut self, web: &Web<'_>, name: &str, id: i64) -> Result<Option<i64>> {
        const ENTRY: &str =
            "id idMal format episodes title{romaji english native} coverImage{large}";
        let query = format!(
            "query($id:Int){{Media({name}:$id,type:ANIME){{{ENTRY} relations{{edges{{relationType \
             node{{{ENTRY} relations{{edges{{relationType node{{{ENTRY}}}}}}}}}}}}}}}}}"
        );
        let answer = anilist::ask(web, &query, &json!({ "id": id }))?;
        Ok(self.read(web, &answer["Media"]))
    }

    fn walk(&mut self, web: &Web<'_>, start: i64, relation: &str) -> Vec<i64> {
        let (mut found, mut seen, mut at) = (Vec::new(), HashSet::from([start]), start);
        while found.len() < MOST {
            if !self.near.contains_key(&at) && self.look(web, "id", at).is_err() {
                break;
            }
            let near = self.near.get(&at).into_iter().flatten();
            let next = near
                .filter(|(how, id)| how == relation && !seen.contains(id))
                .map(|(_, id)| *id)
                .next();
            let Some(next) = next else { break };
            seen.insert(next);
            found.push(next);
            at = next;
        }
        found
    }
}

/// Empty for an anime with a single season.
pub(crate) fn of(web: &Web<'_>, answers: Answers<'_>, show: &Show) -> Result<Vec<Season>> {
    let key = |show: &Show| format!("seasons.{:?}.{}", web.language, show.id);
    let marked = |mut seasons: Vec<Season>| {
        for season in &mut seasons {
            season.is_this = season.url == show.url();
        }
        seasons
    };
    if let Some(known) = answers.fresh::<Vec<Season>>(&key(show), FRESH) {
        return Ok(marked(known));
    }
    let (name, id) = match (show.number("mal"), show.number("al")) {
        (Some(id), _) => ("idMal", id),
        (None, Some(id)) => ("id", id),
        _ => return Ok(Vec::new()),
    };
    let mut chart = Chart::default();
    let Some(this) = chart.look(web, name, id)? else {
        return Ok(Vec::new());
    };
    let mut order = chart.walk(web, this, "PREQUEL");
    order.reverse();
    let after = chart.walk(web, this, "SEQUEL");
    order.push(this);
    order.extend(after);
    let entries: Vec<&Entry> = order
        .iter()
        .filter_map(|id| chart.entries.get(id))
        .collect();
    let seasons = if entries.len() > 1 {
        number(web, answers, &entries, this)
    } else {
        Vec::new()
    };
    if seasons.is_empty() {
        answers.put(&key(show), &seasons)?;
    }
    for entry in entries {
        answers.put(&key(&entry.show()), &seasons)?;
    }
    Ok(marked(seasons))
}

/// Some seasons are two entries on AniList. The real numbers only count when
/// they are known for all of them.
fn number(web: &Web<'_>, answers: Answers<'_>, entries: &[&Entry], this: i64) -> Vec<Season> {
    let real: Vec<Option<i64>> = std::thread::scope(|scope| {
        let asked: Vec<_> = entries
            .iter()
            .map(|entry| {
                let show = entry.show();
                scope.spawn(move || episodes::anime(web, answers, &show).ok()?.season())
            })
            .collect();
        let asked = asked.into_iter().map(|one| one.join().ok().flatten());
        asked.collect()
    });
    let mut numbered: BTreeMap<i64, &Entry> = BTreeMap::new();
    for (place, (entry, real)) in (1..).zip(entries.iter().zip(&real)) {
        let all_known = real.is_some() && entries.len() > 1;
        let number = real.filter(|_| all_known).unwrap_or(place);
        if entry.id == this {
            numbered.insert(number, entry);
        } else {
            numbered.entry(number).or_insert(entry);
        }
    }
    if real.iter().any(Option::is_none) {
        numbered = (1..).zip(entries.iter().copied()).collect();
    }
    numbered
        .into_iter()
        .map(|(number, entry)| Season {
            number,
            title: entry.title.clone(),
            url: entry.show().url(),
            cover: entry.cover.clone(),
            episodes: entry.episodes,
            is_this: false,
        })
        .collect()
}
