//! Links of Stremio addons can hold a person's keys, so a file has them only
//! behind a password. The same format as the mobile app.

use std::num::NonZeroU32;

use base64::{Engine, prelude::BASE64_STANDARD};
use ring::{
    aead::{AES_256_GCM, Aad, LessSafeKey, Nonce, UnboundKey},
    pbkdf2,
};
use serde_json::{Value, json};

use crate::{Error, Result};

pub const FORMAT: &str = "stremio-password-v1";
const ROUNDS: NonZeroU32 = NonZeroU32::new(310_000).unwrap();
const MOST: usize = 1 << 20;

pub fn is_good_password(password: &str) -> bool {
    (8..=1024).contains(&password.encode_utf16().count())
}

fn key(password: &str, salt: &[u8]) -> Result<LessSafeKey> {
    if !is_good_password(password) {
        return Err(Error::Password);
    }
    let mut key = [0; 32];
    pbkdf2::derive(
        pbkdf2::PBKDF2_HMAC_SHA256,
        ROUNDS,
        salt,
        password.as_bytes(),
        &mut key,
    );
    let key = UnboundKey::new(&AES_256_GCM, &key).map_err(|_| Error::Password)?;
    Ok(LessSafeKey::new(key))
}

pub fn lock(data: &Value, password: &str) -> Result<Value> {
    let mut bytes = data.to_string().into_bytes();
    let (mut salt, mut nonce) = ([0; 16], [0; 12]);
    for random in [&mut salt[..], &mut nonce[..]] {
        getrandom::fill(random).map_err(|error| std::io::Error::other(error.to_string()))?;
    }
    if bytes.len() > MOST {
        return Err(std::io::Error::other("the addons are too large for a backup").into());
    }
    key(password, &salt)?
        .seal_in_place_append_tag(
            Nonce::assume_unique_for_key(nonce),
            Aad::from(FORMAT),
            &mut bytes,
        )
        .map_err(|_| Error::Password)?;
    Ok(json!({
        "format": FORMAT,
        "salt": BASE64_STANDARD.encode(salt),
        "nonce": BASE64_STANDARD.encode(nonce),
        "ciphertext": BASE64_STANDARD.encode(bytes),
    }))
}

pub fn unlock(envelope: &Value, password: &str) -> Result<Value> {
    let part = |name: &str| {
        let text = envelope[name]
            .as_str()
            .filter(|text| text.len() <= MOST * 2)?;
        BASE64_STANDARD.decode(text).ok()
    };
    let (Some(salt), Some(nonce), Some(mut bytes)) =
        (part("salt"), part("nonce"), part("ciphertext"))
    else {
        return Err(Error::Password);
    };
    if envelope["format"] != FORMAT || salt.len() != 16 {
        return Err(Error::Password);
    }
    let nonce = Nonce::try_assume_unique_for_key(&nonce).map_err(|_| Error::Password)?;
    let data = key(password, &salt)?
        .open_in_place(nonce, Aad::from(FORMAT), &mut bytes)
        .map_err(|_| Error::Password)?;
    serde_json::from_slice(data).map_err(|_| Error::Password)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opens_only_with_the_right_password() {
        let data = json!({ "addons": ["https://a.b/secret/manifest.json"] });
        let envelope = lock(&data, "password1").unwrap();
        assert!(!envelope.to_string().contains("secret"));
        assert_eq!(unlock(&envelope, "password1").unwrap(), data);
        assert!(unlock(&envelope, "password2").is_err());
        let mut changed = envelope;
        changed["nonce"] = BASE64_STANDARD.encode([0; 12]).into();
        assert!(unlock(&changed, "password1").is_err());
        assert!(lock(&data, "short").is_err());
    }
}
