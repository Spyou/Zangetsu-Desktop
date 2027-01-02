//! Checks a profile's PIN without the internet.
//!
//! Only a slow hash is kept. It is worth little against somebody with full
//! access to the PC: a PIN has few digits. It keeps family members apart.

use std::{
    num::NonZeroU32,
    sync::{Mutex, PoisonError},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use base64::{Engine, prelude::BASE64_STANDARD};
use ring::pbkdf2;
use serde::{Deserialize, Serialize};

use crate::secrets::Secrets;

/// As in the mobile app.
const ROUNDS: NonZeroU32 = NonZeroU32::new(100_000).unwrap();
const MOST_TRIES: u32 = 5;
const PAUSE: Duration = Duration::from_secs(300);

#[derive(Debug, PartialEq, Eq)]
pub enum Check {
    Right,
    Wrong {
        tries_left: u32,
    },
    /// Too many wrong ones. Even the right PIN has to wait.
    Wait(Duration),
    /// The PIN was changed on another device, so this PC has to ask the server.
    Unknown,
}

#[derive(Serialize, Deserialize)]
struct Saved {
    salt: String,
    hash: String,
    /// Counts up on the server with every change of the PIN.
    version: i64,
    length: usize,
    attempts: u32,
    retry_at: u64,
}

pub struct Pins<'a> {
    secrets: &'a dyn Secrets,
    /// Otherwise many tries at once would count as one.
    checking: Mutex<()>,
}

pub fn is_valid(pin: &str) -> bool {
    matches!(pin.len(), 4 | 6) && pin.bytes().all(|digit| digit.is_ascii_digit())
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |time| time.as_millis() as u64)
}

impl<'a> Pins<'a> {
    pub fn new(secrets: &'a dyn Secrets) -> Self {
        Self {
            secrets,
            checking: Mutex::new(()),
        }
    }

    fn name(owner: &str, profile: &str) -> String {
        format!("pin.{owner}.{profile}")
    }

    fn read(&self, name: &str) -> std::io::Result<Option<Saved>> {
        Ok(self
            .secrets
            .get(name)?
            .and_then(|saved| serde_json::from_str(&saved).ok()))
    }

    fn write(&self, name: &str, saved: &Saved) -> std::io::Result<()> {
        self.secrets.set(name, &serde_json::to_string(saved)?)
    }

    /// Call it after the server accepted this PIN.
    pub fn save(&self, owner: &str, profile: &str, pin: &str, version: i64) -> std::io::Result<()> {
        let mut salt = [0_u8; 16];
        getrandom::fill(&mut salt).map_err(|error| std::io::Error::other(error.to_string()))?;
        let mut hash = [0_u8; 32];
        pbkdf2::derive(
            pbkdf2::PBKDF2_HMAC_SHA256,
            ROUNDS,
            &salt,
            pin.as_bytes(),
            &mut hash,
        );
        let saved = Saved {
            salt: BASE64_STANDARD.encode(salt),
            hash: BASE64_STANDARD.encode(hash),
            version,
            length: pin.len(),
            attempts: 0,
            retry_at: 0,
        };
        self.write(&Self::name(owner, profile), &saved)
    }

    /// How many digits to show, if this PC knows the PIN.
    pub fn length(&self, owner: &str, profile: &str, version: i64) -> Option<usize> {
        let saved = self.read(&Self::name(owner, profile)).ok()??;
        (saved.version == version).then_some(saved.length)
    }

    pub fn check(
        &self,
        owner: &str,
        profile: &str,
        pin: &str,
        version: i64,
    ) -> std::io::Result<Check> {
        self.check_at(owner, profile, pin, version, now())
    }

    fn check_at(
        &self,
        owner: &str,
        profile: &str,
        pin: &str,
        version: i64,
        now: u64,
    ) -> std::io::Result<Check> {
        let _one_at_a_time = self.checking.lock().unwrap_or_else(PoisonError::into_inner);
        let name = Self::name(owner, profile);
        let Some(mut saved) = self.read(&name)?.filter(|saved| saved.version == version) else {
            return Ok(Check::Unknown);
        };
        if saved.retry_at > now {
            return Ok(Check::Wait(Duration::from_millis(saved.retry_at - now)));
        }
        let (Ok(salt), Ok(hash)) = (
            BASE64_STANDARD.decode(&saved.salt),
            BASE64_STANDARD.decode(&saved.hash),
        ) else {
            return Ok(Check::Unknown);
        };
        // Count the try first: ending the app must not give another one.
        saved.attempts += 1;
        let used_up = saved.attempts >= MOST_TRIES;
        let tries_left = MOST_TRIES.saturating_sub(saved.attempts);
        if used_up {
            saved.attempts = 0;
            saved.retry_at = now + PAUSE.as_millis() as u64;
        } else {
            saved.retry_at = 0;
        }
        self.write(&name, &saved)?;
        let right = pbkdf2::verify(
            pbkdf2::PBKDF2_HMAC_SHA256,
            ROUNDS,
            &salt,
            pin.as_bytes(),
            &hash,
        );
        if right.is_ok() {
            saved.attempts = 0;
            saved.retry_at = 0;
            self.write(&name, &saved)?;
            return Ok(Check::Right);
        }
        Ok(if used_up {
            Check::Wait(PAUSE)
        } else {
            Check::Wrong { tries_left }
        })
    }

    pub fn forget(&self, owner: &str, profile: &str) -> std::io::Result<()> {
        self.secrets.delete(&Self::name(owner, profile))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::secrets::SecretFile;

    #[test]
    fn five_wrong_tries_lock_the_profile_for_a_while() {
        let folder = tempfile::tempdir().unwrap();
        let secrets = SecretFile::new(folder.path().join("secrets"));
        let pins = Pins::new(&secrets);
        let check = |pin: &str, now| pins.check_at("me", "kid", pin, 2, now).unwrap();
        assert_eq!(check("1234", 0), Check::Unknown);
        pins.save("me", "kid", "1234", 2).unwrap();
        assert_eq!(pins.length("me", "kid", 2), Some(4));
        assert_eq!(check("1234", 0), Check::Right);
        for tries_left in [4, 3, 2, 1] {
            assert_eq!(check("0000", 0), Check::Wrong { tries_left });
        }
        assert_eq!(check("0000", 0), Check::Wait(PAUSE));
        assert_eq!(
            check("1234", 1000),
            Check::Wait(PAUSE - Duration::from_secs(1))
        );
        assert_eq!(check("1234", 300_001), Check::Right);
        // The right PIN gives all tries back.
        assert_eq!(check("0000", 300_002), Check::Wrong { tries_left: 4 });
    }

    #[test]
    fn a_changed_pin_or_another_profile_is_unknown() {
        let folder = tempfile::tempdir().unwrap();
        let secrets = SecretFile::new(folder.path().join("secrets"));
        let pins = Pins::new(&secrets);
        pins.save("me", "kid", "123456", 2).unwrap();
        assert_eq!(
            pins.check("me", "kid", "123456", 3).unwrap(),
            Check::Unknown
        );
        assert_eq!(
            pins.check("you", "kid", "123456", 2).unwrap(),
            Check::Unknown
        );
        assert!(
            !secrets
                .get("pin.me.kid")
                .unwrap()
                .unwrap()
                .contains("123456")
        );
        pins.forget("me", "kid").unwrap();
        assert_eq!(
            pins.check("me", "kid", "123456", 2).unwrap(),
            Check::Unknown
        );
    }

    #[test]
    fn pins_have_four_or_six_digits() {
        assert!(is_valid("0000") && is_valid("123456"));
        assert!(
            !["", "123", "12345", "12a4", "１２３４"]
                .into_iter()
                .any(is_valid)
        );
    }
}
