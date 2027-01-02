//! Where logins and PINs are kept: never in the database, the log or a backup.

use std::{
    collections::HashMap,
    io,
    path::PathBuf,
    sync::{Mutex, PoisonError},
};

use base64::{Engine, prelude::BASE64_STANDARD};
use ring::aead::{AES_256_GCM, Aad, LessSafeKey, Nonce, UnboundKey};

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

/// Encrypts longer texts for the database, because the systems' stores only
/// take short ones. They keep the key.
pub struct Vault<'a> {
    secrets: &'a dyn Secrets,
    name: &'a str,
}

impl<'a> Vault<'a> {
    pub fn new(secrets: &'a dyn Secrets, name: &'a str) -> Self {
        Self { secrets, name }
    }

    fn key(&self, make: bool) -> io::Result<Option<LessSafeKey>> {
        let saved = self.secrets.get(self.name)?;
        let saved = saved.and_then(|key| BASE64_STANDARD.decode(key).ok());
        let bytes = match saved.filter(|key| key.len() == 32) {
            Some(key) => key,
            None if make => {
                let key = random::<32>()?;
                self.secrets.set(self.name, &BASE64_STANDARD.encode(key))?;
                key.to_vec()
            }
            None => return Ok(None),
        };
        let key = UnboundKey::new(&AES_256_GCM, &bytes);
        Ok(key.ok().map(LessSafeKey::new))
    }

    pub fn lock(&self, text: &str) -> io::Result<String> {
        let failed = || io::Error::other("this can't be encrypted");
        let key = self.key(true)?.ok_or_else(failed)?;
        let nonce = random::<12>()?;
        let mut bytes = text.as_bytes().to_vec();
        key.seal_in_place_append_tag(
            Nonce::assume_unique_for_key(nonce),
            Aad::empty(),
            &mut bytes,
        )
        .map_err(|_| failed())?;
        Ok(BASE64_STANDARD.encode([&nonce[..], &bytes].concat()))
    }

    /// `None` when the key is gone, such as after copying the data to a new PC.
    pub fn unlock(&self, text: &str) -> io::Result<Option<String>> {
        let Some(key) = self.key(false)? else {
            return Ok(None);
        };
        Ok(BASE64_STANDARD.decode(text).ok().and_then(|bytes| {
            let (nonce, bytes) = bytes.split_at_checked(12)?;
            let nonce = Nonce::try_assume_unique_for_key(nonce).ok()?;
            let mut bytes = bytes.to_vec();
            let text = key.open_in_place(nonce, Aad::empty(), &mut bytes).ok()?;
            String::from_utf8(text.to_vec()).ok()
        }))
    }
}

fn random<const N: usize>() -> io::Result<[u8; N]> {
    let mut bytes = [0; N];
    getrandom::fill(&mut bytes).map_err(|error| io::Error::other(error.to_string()))?;
    Ok(bytes)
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
    fn long_texts_are_encrypted_with_a_key_in_the_store() {
        let folder = tempfile::tempdir().unwrap();
        let secrets = SecretFile::new(folder.path().join("secrets"));
        let vault = Vault::new(&secrets, "key");
        let text = "https://a.b/key=ü".repeat(500);
        let locked = vault.lock(&text).unwrap();
        assert!(!locked.contains("https") && locked != vault.lock(&text).unwrap());
        assert_eq!(vault.unlock(&locked).unwrap(), Some(text));
        assert_eq!(vault.unlock("AAAA").unwrap(), None);
        secrets.delete("key").unwrap();
        assert_eq!(vault.unlock(&locked).unwrap(), None);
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
