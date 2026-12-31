//! Plays small clips through our own mpv build, without a window.
//!
//! This checks what task 5 added to mpv: normal DASH, and ClearKey with one key
//! and with separate video and audio keys. It doesn't check drawing on the GPU.

use std::{path::Path, sync::Once, time::Duration};

use futures_lite::future;
use media_core::{
    playback::{Buffer, HdrOutput, Mode, OutputOptions, Phase, Status, SuperResolution, Volume},
    source::{ClearKey, Media, MediaCandidate, Source, StreamOptions},
};
use media_mpv_desktop::MpvBackend;
use media_output::{Backend, Frame, Options};

const VIDEO: (&str, &str) = (
    "00112233445566778899aabbccddeeff",
    "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
);
const AUDIO: (&str, &str) = (
    "ffeeddccbbaa99887766554433221100",
    "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
);

struct Played {
    /// The last picture, as BGRA.
    picture: Option<Vec<u8>>,
    last: Status,
    position: f64,
    sound: bool,
}

impl Played {
    fn to_the_end(&self) -> bool {
        self.last.phase == Phase::Ended && self.position > 3.5
    }
}

fn play(window_id: u64, clip: &str, keys: &[(&str, &str)]) -> Played {
    static ENVIRONMENT: Once = Once::new();
    // SAFETY: every test comes through here before it starts any thread that reads it.
    ENVIRONMENT.call_once(|| unsafe { std::env::set_var("ZANGETSU_TEST_AUDIO", "1") });
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/clips")
        .join(clip);
    let source = Source::Online(Media {
        audio_key: None,
        volume: None,
        candidates: vec![MediaCandidate {
            url: path.to_str().unwrap().to_owned(),
            audio: None,
        }],
        referer: String::new(),
        stream: StreamOptions {
            clear_keys: keys
                .iter()
                .map(|(kid, key)| ClearKey::new(kid, key).unwrap())
                .collect(),
            ..Default::default()
        },
    });
    let options = Options {
        window_id,
        start: Default::default(),
        mode: Mode::Video,
        video: Default::default(),
        output: OutputOptions {
            hardware: media_core::playback::HardwareDecode::Off,
            hardware_frames: None,
            render_precision: Default::default(),
            super_resolution: SuperResolution::Off,
            hdr: HdrOutput::Auto,
            interpolation: Default::default(),
            buffer: Buffer::VOD,
            volume: Volume::default(),
            audio_delay_ms: 0,
        },
        target: None,
        mode_switch: false,
        startup_trace: None,
    };
    let backend = MpvBackend::default();
    let (player, mut updates) = backend.start(source, clip.into(), options, "test").unwrap();
    player.resize(320., 180., 1.);
    let mut played = Played {
        picture: None,
        last: Status::default(),
        position: 0.,
        sound: false,
    };
    let watch = async {
        while let Some(update) = updates.next().await {
            if let Some(Frame::Pixels(picture)) = update.frame {
                played.picture = Some(picture.into_bgra().into_raw());
            }
            if let Some(status) = update.status {
                played.position = played.position.max(status.position);
                played.sound |= status.info.as_ref().is_some_and(|info| {
                    info.audio.as_ref().is_some_and(|a| a.sample_rate.is_some())
                });
                let done = matches!(status.phase, Phase::Ended | Phase::Failed(_));
                played.last = status;
                if done {
                    break;
                }
            }
        }
    };
    let timeout = async {
        async_io::Timer::after(Duration::from_secs(20)).await;
    };
    async_io::block_on(future::or(watch, timeout));
    drop((player, updates));
    backend.wait_for_stopped_players();
    played
}

#[test]
fn dash_and_clearkey_streams_play() {
    let plain = play(1, "plain/a.mpd", &[]);
    assert!(plain.to_the_end() && plain.sound);
    let picture = plain.picture.expect("no picture");

    for (clip, keys) in [
        ("one-key/a.mpd", &[VIDEO][..]),
        ("two-keys/a.mpd", &[VIDEO, AUDIO]),
    ] {
        let played = play(1, clip, keys);
        assert!(played.to_the_end() && played.sound, "{clip}");
        assert!(
            played.picture.as_ref() == Some(&picture),
            "{clip}: the picture is damaged"
        );
    }
}

#[test]
fn a_missing_or_wrong_video_key_never_shows_the_picture() {
    let picture = play(1, "plain/a.mpd", &[]).picture.expect("no picture");
    for keys in [&[][..], &[(VIDEO.0, AUDIO.1)]] {
        let played = play(1, "one-key/a.mpd", keys);
        assert!(played.picture.as_ref() != Some(&picture));
    }
}

/// Trailers and the mini player can run beside another video.
fn play_two_at_once(clip: &'static str) {
    for _ in 0..3 {
        let threads = [1, 2].map(|window| std::thread::spawn(move || play(window, clip, &[])));
        for thread in threads {
            assert!(thread.join().unwrap().to_the_end());
        }
    }
}

#[test]
fn two_dash_videos_play_at_once() {
    play_two_at_once("plain/a.mpd");
}

#[test]
fn two_files_play_at_once() {
    play_two_at_once("plain.mp4");
}
