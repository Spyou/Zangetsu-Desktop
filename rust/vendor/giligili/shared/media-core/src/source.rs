use std::{num::NonZeroU64, path::PathBuf, sync::Arc};

use serde::{Deserialize, Serialize};

pub type RelayFactory = fn(&Media) -> Option<Box<dyn PlaybackRelay>>;

pub trait PlaybackRelay {
    fn candidate(&self) -> MediaCandidate;
    fn upstream(&self) -> (&str, Option<&str>);
    fn cancel_pending(&self);
    fn retry_video_range(&self) -> bool;
    fn exhausted(&self, audio_only: bool) -> Option<crate::playback::stream::RouteTrack>;
}

pub enum Source {
    Online(Media),
    Local(LocalMedia),
    File(PathBuf),
}

impl Source {
    pub fn volume_gain(&self) -> f64 {
        match self {
            Self::Online(media) => media.volume.as_ref(),
            Self::Local(media) => media.volume.as_ref(),
            Self::File(_) => None,
        }
        .map_or(0., TrackVolume::gain)
    }

    pub fn can_switch_audio_only(&self) -> bool {
        match self {
            Self::File(_) => true,
            Self::Local(local) => matches!(local.tracks, LocalTracks::Video { audio: None, .. }),
            Self::Online(media) => media.candidates.iter().all(|c| c.audio.is_none()),
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AudioResourceKey {
    pub video: String,
    pub part: NonZeroU64,
    pub quality: u32,
    pub codec: String,
    pub codec_id: Option<u32>,
    pub language: String,
}

#[derive(Clone)]
pub struct Media {
    pub audio_key: Option<AudioResourceKey>,
    pub volume: Option<TrackVolume>,
    pub candidates: Vec<MediaCandidate>,
    pub referer: String,
    pub stream: StreamOptions,
}

/// Zangetsu: what a provider's stream needs besides its address.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StreamOptions {
    pub headers: Vec<(String, String)>,
    pub clear_keys: Vec<ClearKey>,
    /// Let mpv pick and draw the subtitles inside the file, with their own style.
    pub styled_subtitles: bool,
}

/// A ClearKey pair as lowercase hex, 32 digits each.
#[derive(Clone, PartialEq, Eq)]
pub struct ClearKey {
    kid: String,
    key: String,
}

impl std::fmt::Debug for ClearKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ClearKey").field("kid", &self.kid).finish_non_exhaustive()
    }
}

impl ClearKey {
    /// Accepts hex, hex with dashes (UUID form) or base64url, which is what providers send.
    pub fn new(kid: &str, key: &str) -> Option<Self> {
        Some(Self { kid: key_hex(kid)?, key: key_hex(key)? })
    }

    pub fn kid(&self) -> &str {
        &self.kid
    }

    pub fn key(&self) -> &str {
        &self.key
    }
}

fn key_hex(value: &str) -> Option<String> {
    let value = value.trim();
    let plain = value.replace('-', "");
    if plain.len() == 32 && plain.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Some(plain.to_ascii_lowercase());
    }
    let mut bits = 0_u32;
    let mut count = 0;
    let mut bytes = Vec::with_capacity(16);
    for b in value.trim_end_matches('=').bytes() {
        let digit = match b {
            b'A'..=b'Z' => b - b'A',
            b'a'..=b'z' => b - b'a' + 26,
            b'0'..=b'9' => b - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            _ => return None,
        };
        bits = bits << 6 | u32::from(digit);
        count += 6;
        if count >= 8 {
            count -= 8;
            bytes.push((bits >> count) as u8);
            bits &= (1 << count) - 1;
        }
    }
    (bytes.len() == 16).then(|| bytes.iter().map(|b| format!("{b:02x}")).collect())
}

#[derive(Clone)]
pub struct MediaCandidate {
    pub url: String,
    pub audio: Option<Arc<AudioCandidates>>,
}

pub struct AudioCandidates {
    pub primary: String,
    pub backups: Vec<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TrackVolume {
    pub measured_i: f64,
    pub measured_tp: f64,
    pub target_i: f64,
    pub target_tp: f64,
}

impl TrackVolume {
    pub fn gain(&self) -> f64 {
        (self.target_i - self.measured_i)
            .min(self.target_tp - self.measured_tp)
            .clamp(-96., 12.)
    }
}

pub struct LocalMedia {
    pub tracks: LocalTracks,
    pub volume: Option<TrackVolume>,
}

pub enum LocalTracks {
    Video {
        parts: Vec<(PathBuf, u64)>,
        audio: Option<PathBuf>,
    },
    Audio(PathBuf),
}

#[cfg(test)]
mod tests {
    use super::ClearKey;

    #[test]
    fn clear_keys_accept_hex_uuid_and_base64url() {
        let hex = "00112233445566778899aabbccddeeff";
        for form in [
            hex,
            "00112233-4455-6677-8899-AABBCCDDEEFF",
            "ABEiM0RVZneImaq7zN3u_w",
            "ABEiM0RVZneImaq7zN3u/w==",
        ] {
            let key = ClearKey::new(form, form).unwrap();
            assert_eq!((key.kid(), key.key()), (hex, hex));
        }
        for bad in ["", "0011", "ABEiM0RVZneImaq7zN3u", "00112233445566778899aabbccddeeff,x=1"] {
            assert!(ClearKey::new(bad, hex).is_none());
            assert!(ClearKey::new(hex, bad).is_none());
        }
        assert!(!format!("{:?}", ClearKey::new(hex, "ffeeddccbbaa99887766554433221100")).contains("ffee"));
    }
}
