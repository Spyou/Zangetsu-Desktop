//! Settings keep the names of the mobile app, as `box.key`, so a backup needs
//! no translation.

use account::profiles::{GUEST, Profile, Profiles};
use base::{settings::Settings, store::Store};
use serde_json::{Map, Value, json};

use crate::{Result, len};

/// Which source plays a title, when the person chose it.
pub const MATCHES: &str = "zmode_matches";
const PROFILES: &str = "viewer_profiles";

/// Everything else, such as logins, never goes into a backup.
const BOXES: [&str; 29] = [
    "playback_prefs",
    "app_prefs",
    "search_prefs",
    "title_prefs",
    "reader_prefs",
    "theme_prefs",
    "nav_prefs",
    "search_view_prefs",
    "ui_prefs",
    "tracker_switch_prefs",
    "privacy_prefs",
    "novel_lang_prefs",
    "manga_lang_prefs",
    "aniyomi_lang_prefs",
    "mangayomi_lang_prefs",
    "cloudstream_lang_prefs",
    "torrent_prefs",
    "locale_prefs",
    "zmode_prefs",
    "source_domain_overrides",
    "zmode_source",
    "metadata_provider",
    "app_font_prefs",
    "home_rows_prefs",
    "streaming_prefs",
    "zmode_source_order",
    "remote_prefs",
    "torbox_prefs",
    MATCHES,
];

const LOOK_BOXES: [&str; 5] = [
    "theme_prefs",
    "app_font_prefs",
    "nav_prefs",
    "home_rows_prefs",
    "search_view_prefs",
];

/// A `*` at the end stands for anything.
const LOOK_KEYS: [&str; 9] = [
    "app_prefs.homeBannerStyle",
    "app_prefs.splashStyleId",
    "playback_prefs.poster*",
    "playback_prefs.heroStyle",
    "playback_prefs.qualityBadges",
    "playback_prefs.autoplayTrailer",
    "playback_prefs.trailerHd",
    "ui_prefs.listAnimations",
    "ui_prefs.listAnimStyle",
];

const PHONE_ONLY: [&str; 15] = [
    "app_prefs.appIconId",
    "playback_prefs.externalPlayerPackage",
    "playback_prefs.externalPlayerLabel",
    "playback_prefs.experimentalExoPlayer",
    "playback_prefs.nativeTvPlayer",
    "playback_prefs.tvDecoderMode",
    "playback_prefs.tvSoftwareDecoding",
    "playback_prefs.playerOrientation",
    "playback_prefs.portraitVideoEdgeToEdge",
    "playback_prefs.inAppMiniPlayer",
    "playback_prefs.autoPip",
    "playback_prefs.gestureControls",
    "playback_prefs.swipeSeek",
    "playback_prefs.videoOutput",
    "playback_prefs.phone*",
];

/// Names of settings that belong to this PC or to the person, not to a backup.
const NEVER: [&str; 1] = ["torbox_prefs.enabled"];

fn is_one_of(name: &str, patterns: &[&str]) -> bool {
    patterns.iter().any(|pattern| {
        pattern
            .strip_suffix('*')
            .map_or(name == *pattern, |start| name.starts_with(start))
    })
}

fn is_look(group: &str, name: &str) -> bool {
    LOOK_BOXES.contains(&group) || is_one_of(name, &LOOK_KEYS)
}

/// The settings, and apart from them the look of the app.
pub(crate) fn make(store: &Store, profiles: &Profiles<'_>) -> Result<(Value, Value)> {
    let (mut shared, mut look) = (Map::new(), Map::new());
    for group in BOXES {
        let start = format!("{group}.");
        for (name, value) in Settings::new(store).all(&start)? {
            let Ok(value) = serde_json::from_str(&value) else {
                continue;
            };
            if is_one_of(&name, &NEVER) {
                continue;
            }
            let part = if is_look(group, &name) {
                &mut look
            } else {
                &mut shared
            };
            part.entry(group).or_insert_with(|| json!({}))[&name[start.len()..]] = value;
        }
    }
    let owner = profiles.owner();
    shared.insert(
        PROFILES.into(),
        json!({
            (format!("profiles:{owner}")): profiles.list(),
            (format!("active:{owner}")): profiles.active().id,
            "ask_on_launch": profiles.ask_on_launch(),
        }),
    );
    Ok((Value::Object(shared), Value::Object(look)))
}

pub(crate) fn restore(
    store: &Store,
    profiles: &Profiles<'_>,
    settings: &Value,
    own_look: &Value,
    look: bool,
) -> Result<()> {
    for part in [settings, own_look] {
        for group in BOXES.iter().filter(|_| len(part) > 0) {
            for (key, value) in part[*group].as_object().into_iter().flatten() {
                let name = format!("{group}.{key}");
                let skip = is_one_of(&name, &PHONE_ONLY)
                    || is_one_of(&name, &NEVER)
                    || (!look && is_look(group, &name));
                if skip {
                    continue;
                }
                if *group == MATCHES {
                    restore_match(store, key, value)?;
                } else {
                    Settings::new(store).set(&name, value)?;
                }
            }
        }
    }
    restore_profiles(profiles, &settings[PROFILES]);
    Ok(())
}

/// The title's other choices become guesses, because it can have only one.
fn restore_match(store: &Store, key: &str, value: &Value) -> Result<()> {
    let settings = Settings::new(store);
    let name = format!("{MATCHES}.{key}");
    if key.starts_with("label:") {
        if settings.get::<Value>(&name).is_none() {
            settings.set(&name, value)?;
        }
        return Ok(());
    }
    let Some((title, _)) = key.split_once('@').filter(|_| value["pinned"] == true) else {
        return Ok(());
    };
    for (other, text) in settings.all(&format!("{MATCHES}.{title}@"))? {
        if let Ok(mut old) = serde_json::from_str::<Value>(&text)
            && old["pinned"] == true
        {
            old["pinned"] = false.into();
            settings.set(&other, &old)?;
        }
    }
    settings.set(&name, value)?;
    Ok(())
}

/// Only profiles of this account, or those made without one.
fn restore_profiles(profiles: &Profiles<'_>, saved: &Value) {
    let owner = profiles.owner();
    let found: Vec<Profile> = [owner.as_str(), GUEST]
        .iter()
        .filter_map(|owner| saved[format!("profiles:{owner}")].as_array())
        .flatten()
        .filter_map(|profile| serde_json::from_value(profile.clone()).ok())
        .collect();
    // A profile that can't come back must not stop the rest.
    if let Err(error) = profiles.take_backup(found) {
        eprintln!("backup: the profiles were left out: {error:?}");
    }
}
