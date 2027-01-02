//! Where logins and PINs are kept: never in the database, the log or a backup.

use std::{
    collections::HashMap,
    io,
    path::PathBuf,
    sync::{Mutex, PoisonError},
};

pub trait Secrets: Send + Sync {
    fn get(&self, name: &str) -> io::Result<Option<String>>;
    fn set(&self, name: &str, value: &str) -> io::Result<()>;
    fn delete(&self, name: &str) -> io::Result<()>;
}

/// The store of this system. `name` keeps us apart from the Flutter app, and
/// `file` is only used on Linux, where not every system has a password store.
pub fn open(name: &str, file: PathBuf) -> Box<dyn Secrets> {
    #[cfg(any(windows, target_os = "macos"))]
    {
        let _ = file;
        Box::new(SystemStore { name: name.into() })
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        let _ = name;
        Box::new(SecretFile::new(file))
    }
}

/// Windows' Credential Manager and Mac's Keychain.
#[cfg(any(windows, target_os = "macos"))]
struct SystemStore {
    name: String,
}

#[cfg(any(windows, target_os = "macos"))]
impl SystemStore {
    fn entry(&self, name: &str) -> io::Result<keyring::Entry> {
        keyring::Entry::new(&self.name, name).map_err(io::Error::other)
    }
}

#[cfg(any(windows, target_os = "macos"))]
impl Secrets for SystemStore {
    fn get(&self, name: &str) -> io::Result<Option<String>> {
        match self.entry(name)?.get_password() {
            Ok(value) => Ok(Some(value)),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(error) => Err(io::Error::other(error)),
        }
    }

    fn set(&self, name: &str, value: &str) -> io::Result<()> {
        self.entry(name)?
            .set_password(value)
            .map_err(io::Error::other)
    }

    fn delete(&self, name: &str) -> io::Result<()> {
        match self.entry(name)?.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(error) => Err(io::Error::other(error)),
        }
    }
}

/// A file that only this user can read.
pub struct SecretFile {
    path: PathBuf,
    change: Mutex<()>,
}

impl SecretFile {
    pub fn new(path: PathBuf) -> Self {
        Self {
            path,
            change: Mutex::new(()),
        }
    }

    fn read(&self) -> io::Result<HashMap<String, String>> {
        match std::fs::read(&self.path) {
            // A broken file means signing in again, which is safe.
            Ok(bytes) => Ok(serde_json::from_slice(&bytes).unwrap_or_default()),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(HashMap::new()),
            Err(error) => Err(error),
        }
    }

    fn change(&self, change: impl FnOnce(&mut HashMap<String, String>)) -> io::Result<()> {
        let _one_at_a_time = self.change.lock().unwrap_or_else(PoisonError::into_inner);
        let mut values = self.read()?;
        change(&mut values);
        if let Some(folder) = self.path.parent() {
            std::fs::create_dir_all(folder)?;
        }
        // Written beside it first, so that a crash can't leave half a file.
        let part = self.path.with_extension("part");
        let _ = std::fs::remove_file(&part);
        let mut options = std::fs::File::options();
        options.write(true).create_new(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        let mut file = options.open(&part)?;
        serde_json::to_writer(&mut file, &values)?;
        file.sync_all()?;
        drop(file);
        std::fs::rename(part, &self.path)
    }
}

impl Secrets for SecretFile {
    fn get(&self, name: &str) -> io::Result<Option<String>> {
        Ok(self.read()?.remove(name))
    }

    fn set(&self, name: &str, value: &str) -> io::Result<()> {
        self.change(|values| drop(values.insert(name.into(), value.into())))
    }

    fn delete(&self, name: &str) -> io::Result<()> {
        self.change(|values| drop(values.remove(name)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_systems_store_keeps_and_forgets() {
        let folder = tempfile::tempdir().unwrap();
        let name = format!("zangetsu-rust-test-{}", std::process::id());
        let secrets = open(&name, folder.path().join("secrets"));
        assert_eq!(secrets.get("login").unwrap(), None);
        // As long as a saved PIN, in the worst case.
        let long = "x".repeat(400);
        secrets.set("login", &long).unwrap();
        assert_eq!(secrets.get("login").unwrap(), Some(long));
        secrets.delete("login").unwrap();
        secrets.delete("login").unwrap();
        assert_eq!(secrets.get("login").unwrap(), None);
    }

    #[test]
    fn keeps_secrets_for_this_user_only() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("private/secrets");
        let secrets = SecretFile::new(path.clone());
        assert_eq!(secrets.get("a").unwrap(), None);
        secrets.set("a", "1").unwrap();
        secrets.set("b", "2").unwrap();
        secrets.delete("a").unwrap();
        let again = SecretFile::new(path.clone());
        assert_eq!(again.get("a").unwrap(), None);
        assert_eq!(again.get("b").unwrap().as_deref(), Some("2"));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&path).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        std::fs::write(path, "broken").unwrap();
        assert_eq!(again.get("b").unwrap(), None);
    }
}
