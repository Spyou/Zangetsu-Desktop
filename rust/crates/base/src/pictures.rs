//! Downloaded pictures on disk, and how much memory pictures may use.

use std::{
    fs,
    path::{Path, PathBuf},
    time::{Duration, SystemTime},
};

use sha2::{Digest, Sha256};

/// As in the Flutter app.
const MOST_FILES: usize = 1500;
const KEEP: Duration = Duration::from_secs(30 * 24 * 60 * 60);

pub struct PictureCache {
    folder: PathBuf,
    most_files: usize,
}

impl PictureCache {
    pub fn new(folder: PathBuf) -> Self {
        Self {
            folder,
            most_files: MOST_FILES,
        }
    }

    fn file(&self, url: &str) -> PathBuf {
        let name: String = Sha256::digest(url)
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect();
        self.folder.join(name)
    }

    pub fn get(&self, url: &str) -> Option<Vec<u8>> {
        let path = self.file(url);
        let bytes = fs::read(&path).ok()?;
        // Marks it as used, so that `tidy` keeps it.
        let _ = fs::File::options()
            .write(true)
            .open(path)
            .and_then(|file| file.set_modified(SystemTime::now()));
        Some(bytes)
    }

    /// A reader never sees half a picture: it is written under another name first.
    pub fn put(&self, url: &str, bytes: &[u8]) -> std::io::Result<()> {
        fs::create_dir_all(&self.folder)?;
        let path = self.file(url);
        let id = format!("{:?}", std::thread::current().id());
        let id: String = id.chars().filter(char::is_ascii_digit).collect();
        let part = path.with_extension(format!("{}-{id}.part", std::process::id()));
        fs::write(&part, bytes)?;
        fs::rename(part, path)
    }

    /// Deletes what wasn't used for long, and the oldest when there are too many.
    /// Call it once after the start.
    pub fn tidy(&self) {
        let mut files: Vec<_> = files(&self.folder)
            .map(|(path, data)| (data.modified().unwrap_or(SystemTime::UNIX_EPOCH), path))
            .collect();
        files.sort();
        let too_many = files.len().saturating_sub(self.most_files);
        let now = SystemTime::now();
        for (index, (used, path)) in files.iter().enumerate() {
            let old = now.duration_since(*used).is_ok_and(|age| age > KEEP);
            if index < too_many || old {
                let _ = fs::remove_file(path);
            }
        }
    }

    pub fn clear(&self) {
        for (path, _) in files(&self.folder) {
            let _ = fs::remove_file(path);
        }
    }

    pub fn size(&self) -> u64 {
        folder_size(&self.folder)
    }
}

fn files(folder: &Path) -> impl Iterator<Item = (PathBuf, fs::Metadata)> + use<> {
    fs::read_dir(folder)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| Some((entry.path(), entry.metadata().ok()?)))
        .filter(|(_, data)| data.is_file())
}

/// For the storage page. Links are not followed.
pub fn folder_size(folder: &Path) -> u64 {
    fs::read_dir(folder)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| Some((entry.path(), entry.metadata().ok()?)))
        .map(|(path, data)| {
            if data.is_dir() {
                folder_size(&path)
            } else {
                data.len()
            }
        })
        .sum()
}

/// How many bytes of decoded pictures may stay in memory: little on a small PC.
pub fn memory_limit(installed: u64) -> u64 {
    const MB: u64 = 1 << 20;
    // 0 means that it couldn't be read.
    if installed == 0 {
        return 80 * MB;
    }
    (installed / 64).clamp(48 * MB, 192 * MB)
}

pub fn readable_size(bytes: u64) -> String {
    let size = bytes as f64;
    match bytes {
        0..1024 => format!("{bytes} B"),
        1024..1_048_576 => format!("{:.0} KB", size / 1024.),
        1_048_576..1_073_741_824 => format!("{:.1} MB", size / 1_048_576.),
        _ => format!("{:.2} GB", size / 1_073_741_824.),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_used_pictures_and_drops_old_ones() {
        let folder = tempfile::tempdir().unwrap();
        let cache = PictureCache {
            most_files: 3,
            ..PictureCache::new(folder.path().join("pictures"))
        };
        cache.tidy();
        assert_eq!(cache.get("a"), None);
        let age = |name: &str, days: u64| {
            let file = fs::File::options().write(true).open(cache.file(name));
            let time = SystemTime::now() - Duration::from_secs(days * 86400);
            file.unwrap().set_modified(time).unwrap();
        };
        for (name, days) in [("a", 5), ("b", 4), ("c", 3), ("d", 2), ("old", 40)] {
            cache.put(name, name.as_bytes()).unwrap();
            age(name, days);
        }
        assert_eq!(cache.size(), 7);
        // Looking at it makes it the newest.
        assert_eq!(cache.get("a").unwrap(), b"a");
        cache.tidy();
        let left = ["a", "b", "c", "d", "old"].map(|name| cache.file(name).exists());
        assert_eq!(left, [true, false, true, true, false]);
        cache.clear();
        assert_eq!(cache.size(), 0);
    }

    #[test]
    fn sizes_and_limits_make_sense() {
        assert_eq!(readable_size(512), "512 B");
        assert_eq!(readable_size(5_033_165), "4.8 MB");
        assert_eq!(readable_size(3 << 30), "3.00 GB");
        assert_eq!(memory_limit(0) >> 20, 80);
        assert_eq!(memory_limit(2 << 30) >> 20, 48);
        assert_eq!(memory_limit(8 << 30) >> 20, 128);
        assert_eq!(memory_limit(64 << 30) >> 20, 192);
    }
}
