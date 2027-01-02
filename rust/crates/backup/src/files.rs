//! Backup files: where to save them, and automatic backups.

use std::{
    io::Write,
    path::{Path, PathBuf},
    time::SystemTime,
};

use base::{settings::Settings, store::Store};
use jiff::{Timestamp, ToSpan, ZonedDateTime};
use serde::{Deserialize, Serialize};

use crate::{Backup, Error, Result};

const AUTO: &str = "zangetsu-auto";
/// Made right before a restore.
const SAFETY: &str = "zangetsu-before-restore";
const SETTINGS: &str = "backup.auto";
/// More than any real backup, and little enough to read into memory.
const MOST_BYTES: u64 = 256 << 20;

/// The name that the save window suggests, as on the phones.
pub fn suggested_name() -> String {
    format!(
        "zangetsu-backup-{}.json",
        ZonedDateTime::now().strftime("%Y%m%d-%H%M")
    )
}

pub fn open(path: &Path) -> Result<Backup> {
    if std::fs::metadata(path)?.len() > MOST_BYTES {
        return Err(Error::NotABackup);
    }
    Backup::read(&std::fs::read(path)?)
}

/// Writes it beside first, so that a full disk never leaves half a backup.
pub fn save(backup: &Backup, path: &Path) -> Result<()> {
    if let Some(folder) = path.parent() {
        std::fs::create_dir_all(folder)?;
    }
    let mut part = path.as_os_str().to_owned();
    part.push(".part");
    let part = PathBuf::from(part);
    let write = || {
        let mut file = std::fs::File::create(&part)?;
        file.write_all(backup.text().as_bytes())?;
        file.sync_all()?;
        drop(file);
        std::fs::rename(&part, path)
    };
    write().inspect_err(|_| drop(std::fs::remove_file(&part)))?;
    Ok(())
}

fn save_dated(backup: &Backup, folder: &Path, start: &str) -> Result<PathBuf> {
    let time = ZonedDateTime::now().strftime("%Y%m%d-%H%M%S").to_string();
    let path = (0..)
        .map(|count| match count {
            0 => folder.join(format!("{start}-{time}.json")),
            count => folder.join(format!("{start}-{time}-{count}.json")),
        })
        .find(|path| !path.exists())
        .unwrap_or_else(|| folder.join(format!("{start}.json")));
    save(backup, &path)?;
    Ok(path)
}

pub fn save_safety_copy(backup: &Backup, folder: &Path) -> Result<PathBuf> {
    save_dated(backup, folder, SAFETY)
}

/// The backups in a folder, the newest first.
pub fn find(folder: &Path) -> Vec<PathBuf> {
    let mut found: Vec<(SystemTime, PathBuf)> = std::fs::read_dir(folder)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|file| {
            let name = file.file_name().to_string_lossy().to_lowercase();
            name.starts_with("zangetsu-") && name.ends_with(".json")
        })
        .filter_map(|file| Some((file.metadata().ok()?.modified().ok()?, file.path())))
        .collect();
    found.sort_by(|left, right| right.cmp(left));
    found.into_iter().map(|(_, path)| path).collect()
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Automatic {
    pub on: bool,
    pub folder: Option<PathBuf>,
    /// Otherwise daily.
    pub weekly: bool,
    pub keep: usize,
    pub last: Option<Timestamp>,
}

impl Default for Automatic {
    fn default() -> Self {
        Self {
            on: false,
            folder: None,
            weekly: false,
            keep: 5,
            last: None,
        }
    }
}

impl Automatic {
    pub fn load(store: &Store) -> Self {
        Settings::new(store).get(SETTINGS).unwrap_or_default()
    }

    pub fn save(&self, store: &Store) -> Result<()> {
        Ok(Settings::new(store).set(SETTINGS, self)?)
    }

    fn is_due(&self, now: Timestamp) -> bool {
        let Some(last) = self.last else {
            return true;
        };
        let days = if self.weekly { 7 } else { 1 };
        // The clock of the PC may have been wrong before.
        last > now || last + (days * 24).hours() <= now
    }

    /// Call it at the start and now and then. Gives the new file, if any.
    pub fn run_if_due(
        &mut self,
        store: &Store,
        make: impl FnOnce() -> Result<Backup>,
    ) -> Result<Option<PathBuf>> {
        let now = Timestamp::now();
        let Some(folder) = self.folder.clone().filter(|_| self.on && self.is_due(now)) else {
            return Ok(None);
        };
        let path = save_dated(&make()?, &folder, AUTO)?;
        let old = find(&folder).into_iter().filter(|path| {
            path.file_name()
                .is_some_and(|name| name.to_string_lossy().starts_with(AUTO))
        });
        for path in old.skip(self.keep.max(1)) {
            let _ = std::fs::remove_file(path);
        }
        self.last = Some(now);
        self.save(store)?;
        Ok(Some(path))
    }
}
