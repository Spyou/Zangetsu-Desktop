//! The lists of extensions that Aniyomi and Mihon repos have, in the three
//! forms that are around.

use std::io::Read;

use base::http::Http;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use url::Url;

use crate::{Error, Result, web_link};

/// The newest form first. The last one often only says "use a newer app".
const FILES: [&str; 3] = ["index.pb", "index.json", "index.min.json"];
const MOST_BYTES: u64 = 64 << 20;

/// An extension as its repo describes it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Extension {
    /// Its id: the name of the Android package.
    pub package: String,
    pub name: String,
    /// `all` when it has several.
    pub lang: String,
    pub version: String,
    /// Goes up with every version.
    pub code: i64,
    pub is_adult: bool,
    pub apk: String,
    /// The same as code for Java. Converting the `.apk` ourselves doesn't work
    /// with all of them.
    pub jar: Option<String>,
    pub icon: String,
    pub sources: Vec<Inside>,
}

/// A source inside an extension.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Inside {
    pub id: i64,
    pub name: String,
    pub lang: String,
    pub website: String,
}

/// People also paste the link of the list itself.
pub(crate) fn repo_folder(link: &str) -> Result<String> {
    let mut url = web_link(link)?;
    url.set_query(None);
    url.set_fragment(None);
    let text = String::from(url);
    let text = text.trim_end_matches('/');
    let folder = FILES.iter().find_map(|file| text.strip_suffix(file));
    Ok(folder.unwrap_or(text).trim_end_matches('/').to_owned())
}

/// The same file from a public copy of GitHub, which some networks block.
pub(crate) fn mirror(link: &str) -> Option<String> {
    let url = Url::parse(link).ok()?;
    if url.host_str() != Some("raw.githubusercontent.com") {
        return None;
    }
    let mut parts = url.path().trim_start_matches('/').splitn(4, '/');
    let (owner, repo, branch) = (parts.next()?, parts.next()?, parts.next()?);
    let path = parts.next()?;
    Some(format!(
        "https://cdn.jsdelivr.net/gh/{owner}/{repo}@{branch}/{path}"
    ))
}

pub(crate) fn download(http: &Http, link: &str) -> Result<Vec<u8>> {
    http.get(link, &[])
        .or_else(|error| match mirror(link) {
            Some(mirror) => http.get(&mirror, &[]).map_err(|_| error),
            None => Err(error),
        })
        .map_err(Error::Web)
}

pub(crate) fn fetch(http: &Http, folder: &str) -> Result<Vec<Extension>> {
    let mut last = None;
    for file in FILES {
        let bytes = match download(http, &format!("{folder}/{file}")) {
            Ok(bytes) if bytes.is_empty() => continue,
            Ok(bytes) => bytes,
            Err(error) => {
                last = Some(error);
                continue;
            }
        };
        if file == "index.pb" {
            // The next file has the same in it.
            let list = from_protobuf(&bytes).map(|list| read(&list, folder));
            if let Some(list) = list.filter(|list| !list.is_empty()) {
                return Ok(list);
            }
            continue;
        }
        let list: Value = serde_json::from_slice(&bytes).unwrap_or_default();
        let list = list.pointer("/extensionList/extensions").unwrap_or(&list);
        if list.is_array() {
            return Ok(read(list, folder));
        }
        return Err(Error::Wrong("This repo has a form we don't know".into()));
    }
    Err(last.unwrap_or_else(|| Error::Wrong("This link isn't an extension repo".into())))
}

/// Ids are also written as text, because JavaScript can't hold them.
fn number(value: &Value) -> i64 {
    value
        .as_i64()
        .or_else(|| value.as_str()?.trim().parse().ok())
        .unwrap_or_default()
}

fn read(list: &Value, folder: &str) -> Vec<Extension> {
    let list = list.as_array().into_iter().flatten();
    list.filter_map(|entry| one(entry, folder)).collect()
}

fn one(entry: &Value, folder: &str) -> Option<Extension> {
    let first = |names: [&str; 2]| {
        let found = names.iter().find_map(|name| entry[*name].as_str());
        found.unwrap_or_default().to_owned()
    };
    let package = first(["packageName", "pkg"]);
    // It becomes part of what the engine is asked, so nothing else may be in it.
    let is_name = |byte: u8| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-');
    if package.is_empty() || !package.bytes().all(is_name) {
        return None;
    }
    let files = &entry["resources"];
    let whole = |link: &str| web_link(link).ok().map(String::from);
    let apk = files["apkUrl"].as_str().or(entry["apk"].as_str())?;
    let file = apk.split('?').next()?.rsplit('/').next()?;
    let sources = entry["sources"].as_array().into_iter().flatten();
    let sources: Vec<Inside> = sources
        .map(|source| {
            let text = |names: [&str; 2]| {
                let found = names.iter().find_map(|name| source[*name].as_str());
                found.unwrap_or_default().to_owned()
            };
            Inside {
                id: number(&source["id"]),
                name: text(["name", "name"]),
                lang: text(["language", "lang"]),
                website: text(["homeUrl", "baseUrl"]),
            }
        })
        .collect();
    let mut langs: Vec<_> = sources.iter().map(|source| &source.lang).collect();
    langs.retain(|lang| !lang.is_empty());
    langs.sort();
    langs.dedup();
    let lang = match (entry["lang"].as_str(), &langs[..]) {
        (Some(lang), _) => lang.to_owned(),
        (None, [lang]) => (*lang).clone(),
        _ => "all".into(),
    };
    let apk = whole(apk).unwrap_or_else(|| format!("{folder}/apk/{file}"));
    Some(Extension {
        // Some have it without saying so.
        jar: files["jarUrl"].as_str().and_then(whole).or_else(|| {
            let start = apk.strip_suffix(".apk")?;
            Some(format!("{start}.jar"))
        }),
        name: first(["name", "name"]),
        lang,
        version: first(["versionName", "version"]),
        code: number(&entry["versionCode"]).max(number(&entry["code"])),
        is_adult: entry["contentWarning"] == "CONTENT_WARNING_NSFW" || number(&entry["nsfw"]) != 0,
        apk,
        icon: files["iconUrl"]
            .as_str()
            .and_then(whole)
            .unwrap_or_else(|| format!("{folder}/icon/{package}.png")),
        package,
        sources,
    })
}

enum Part<'a> {
    Number(u64),
    Bytes(&'a [u8]),
    Other,
}

/// Reads the fields of a protobuf message. `None` when it is broken.
fn fields(mut bytes: &[u8]) -> Option<Vec<(u64, Part<'_>)>> {
    fn varint(bytes: &mut &[u8]) -> Option<u64> {
        let mut number = 0;
        for shift in (0..64).step_by(7) {
            let (first, rest) = bytes.split_first()?;
            *bytes = rest;
            number |= u64::from(first & 0x7f) << shift;
            if first & 0x80 == 0 {
                return Some(number);
            }
        }
        None
    }
    fn take<'a>(bytes: &mut &'a [u8], count: u64) -> Option<&'a [u8]> {
        let (taken, rest) = bytes.split_at_checked(usize::try_from(count).ok()?)?;
        *bytes = rest;
        Some(taken)
    }
    let mut found = Vec::new();
    while !bytes.is_empty() {
        let tag = varint(&mut bytes)?;
        let part = match tag & 7 {
            0 => Part::Number(varint(&mut bytes)?),
            1 => take(&mut bytes, 8).map(|_| Part::Other)?,
            2 => {
                let length = varint(&mut bytes)?;
                Part::Bytes(take(&mut bytes, length)?)
            }
            5 => take(&mut bytes, 4).map(|_| Part::Other)?,
            _ => return None,
        };
        found.push((tag >> 3, part));
    }
    Some(found)
}

/// Names the fields, so that the rest reads it like `index.json`.
fn named(bytes: &[u8], names: &[(u64, &str)]) -> Option<Value> {
    let mut message = json!({});
    for (field, part) in fields(bytes)? {
        let Some((_, name)) = names.iter().find(|(number, _)| *number == field) else {
            continue;
        };
        message[*name] = match part {
            Part::Number(number) => number.cast_signed().into(),
            Part::Bytes(bytes) => std::str::from_utf8(bytes).ok()?.into(),
            Part::Other => continue,
        };
    }
    Some(message)
}

fn from_protobuf(bytes: &[u8]) -> Option<Value> {
    let mut opened = Vec::new();
    let bytes = if bytes.starts_with(&[0x1f, 0x8b]) {
        flate2::read::GzDecoder::new(bytes)
            .take(MOST_BYTES)
            .read_to_end(&mut opened)
            .ok()?;
        &opened
    } else {
        bytes
    };
    let messages = |bytes: &[u8], wanted: u64| -> Option<Vec<Vec<u8>>> {
        let fields = fields(bytes)?.into_iter();
        Some(
            fields
                .filter_map(|(field, part)| match part {
                    Part::Bytes(bytes) if field == wanted => Some(bytes.to_vec()),
                    _ => None,
                })
                .collect(),
        )
    };
    let list = messages(bytes, 101)?.pop()?;
    let extensions = messages(&list, 1)?.into_iter().map(|bytes| {
        let mut entry = named(
            &bytes,
            &[
                (1, "name"),
                (2, "packageName"),
                (5, "versionCode"),
                (6, "versionName"),
                (7, "warning"),
            ],
        )?;
        if entry["warning"] == 3 {
            entry["contentWarning"] = "CONTENT_WARNING_NSFW".into();
        }
        if let Some(files) = messages(&bytes, 3)?.pop() {
            entry["resources"] = named(&files, &[(1, "apkUrl"), (2, "iconUrl"), (501, "jarUrl")])?;
        }
        let sources = messages(&bytes, 8)?.into_iter().map(|source| {
            named(
                &source,
                &[(1, "id"), (2, "name"), (3, "language"), (4, "homeUrl")],
            )
        });
        entry["sources"] = sources.collect::<Option<Vec<_>>>()?.into();
        Some(entry)
    });
    extensions.collect::<Option<Vec<_>>>().map(Value::from)
}

#[cfg(test)]
mod tests {
    use std::io::Write;

    use super::*;

    const FOLDER: &str = "https://a.test/r";

    #[test]
    fn finds_the_folder_of_a_repo() {
        for link in [
            "https://a.test/r",
            " https://a.test/r/ ",
            "https://a.test/r/index.min.json",
            "https://a.test/r/index.pb?x=1",
        ] {
            assert_eq!(repo_folder(link).unwrap(), FOLDER, "{link}");
        }
        assert!(repo_folder("file:///etc").is_err());
        assert_eq!(
            mirror("https://raw.githubusercontent.com/o/r/b/apk/x.apk").unwrap(),
            "https://cdn.jsdelivr.net/gh/o/r@b/apk/x.apk"
        );
        assert_eq!(mirror("https://a.test/o/r/b/x"), None);
    }

    #[test]
    fn old_and_new_lists_say_the_same() {
        let old = json!([{
            "name": "Show", "pkg": "a.b.show", "apk": "show.apk", "lang": "en",
            "code": 7, "version": "14.7", "nsfw": 1,
            "sources": [{ "id": "-5", "name": "Show", "lang": "en", "baseUrl": "https://s.test" }],
        }, { "name": "no package", "apk": "x.apk" },
           { "pkg": "../../evil", "apk": "x.apk" }]);
        let new = json!([{
            "name": "Show", "packageName": "a.b.show", "versionCode": "7",
            "versionName": "14.7", "contentWarning": "CONTENT_WARNING_NSFW",
            "resources": { "apkUrl": "https://a.test/r/apk/show.apk" },
            "sources": [{ "id": -5, "name": "Show", "language": "en", "homeUrl": "https://s.test" }],
        }]);
        let (old, new) = (read(&old, FOLDER), read(&new, FOLDER));
        assert_eq!(old, new);
        let show = &old[0];
        assert_eq!(
            (show.code, show.sources[0].id, show.is_adult),
            (7, -5, true)
        );
        assert_eq!(show.apk, "https://a.test/r/apk/show.apk");
        assert_eq!(show.icon, "https://a.test/r/icon/a.b.show.png");
    }

    fn message(parts: &[(u8, &[u8])]) -> Vec<u8> {
        let mut bytes = Vec::new();
        for (field, part) in parts {
            bytes.extend([field << 3 | 2, u8::try_from(part.len()).unwrap()]);
            bytes.extend(*part);
        }
        bytes
    }

    #[test]
    fn reads_the_packed_list() {
        let source = [
            // Number 1 is the id: -1, which takes ten bytes.
            &[8, 255, 255, 255, 255, 255, 255, 255, 255, 255, 1][..],
            &message(&[(2, b"Show"), (3, b"fr"), (4, b"https://s.test")]),
        ]
        .concat();
        let files = message(&[(1, b"https://cdn.test/show.apk?x")]);
        let extension = [
            &message(&[(1, b"Show"), (2, b"a.b.show"), (3, &files), (6, b"1.2")])[..],
            // versionCode 300 and contentWarning 3, and a field we don't know.
            &[5 << 3, 0xac, 2, 7 << 3, 3, 15 << 3 | 5, 1, 2, 3, 4],
            &message(&[(8, &source)]),
        ]
        .concat();
        let list = message(&[(1, &extension)]);
        // Field 101 needs two bytes for its number.
        let mut store = vec![0xaa, 6, u8::try_from(list.len()).unwrap()];
        store.extend(list);
        let mut packed = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        packed.write_all(&store).unwrap();
        for bytes in [store.clone(), packed.finish().unwrap()] {
            let list = read(&from_protobuf(&bytes).unwrap(), FOLDER);
            assert_eq!(list.len(), 1);
            let show = &list[0];
            assert_eq!((show.code, show.version.as_str()), (300, "1.2"));
            assert_eq!((show.lang.as_str(), show.sources[0].id), ("fr", -1));
            assert_eq!(show.apk, "https://cdn.test/show.apk?x");
            assert!(show.is_adult);
        }
        store.truncate(store.len() - 3);
        assert!(from_protobuf(&store).is_none());
    }
}
