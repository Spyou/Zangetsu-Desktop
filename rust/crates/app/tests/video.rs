//! Plays small clips through our own mpv build, without a window.
//!
//! This checks what task 5 added to mpv: normal DASH, and ClearKey with one key
//! and with separate video and audio keys. It doesn't check drawing on the GPU.

use std::{
    collections::HashSet,
    hash::{DefaultHasher, Hash, Hasher},
    path::Path,
    sync::Once,
    time::Duration,
};

use futures_lite::future;
use media_core::{
    playback::{
        Buffer, EnhancementState, HdrOutput, Mode, OutputOptions, Phase, Status, SuperResolution,
        Volume,
    },
    source::{ClearKey, Media, MediaCandidate, Source, StreamOptions},
};
use media_mpv_desktop::MpvBackend;
use media_output::{Backend, Frame, Options, Target};

const VIDEO: (&str, &str) = (
    "00112233445566778899aabbccddeeff",
    "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
);
const AUDIO: (&str, &str) = (
    "ffeeddccbbaa99887766554433221100",
    "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
);

struct Played {
    /// A fingerprint of every picture shown.
    pictures: HashSet<u64>,
    /// Whether pictures came straight from the graphics system.
    shared: bool,
    /// The widest picture, and whether Anime4K worked on any.
    width: u32,
    upscaled: bool,
    /// The most almost-white pixels in one picture.
    most_bright: usize,
    last: Status,
    position: f64,
    sound: bool,
}

impl Played {
    /// How many of these pictures the other run showed as well, in percent. Two
    /// good runs skip a frame here and there, so this isn't always 100.
    fn same_as(&self, other: &Self) -> usize {
        self.pictures.intersection(&other.pictures).count() * 100
            / self.pictures.len().min(other.pictures.len()).max(1)
    }

    fn to_the_end(&self) -> bool {
        self.last.phase == Phase::Ended && self.position > 3.5
    }
}

fn play(window_id: u64, clip: &str, keys: &[(&str, &str)]) -> Played {
    let stream = StreamOptions {
        clear_keys: keys
            .iter()
            .map(|(kid, key)| ClearKey::new(kid, key).unwrap())
            .collect(),
        ..Default::default()
    };
    let setup = Setup {
        stream,
        ..Default::default()
    };
    play_with(window_id, clip, setup)
}

#[derive(Default)]
struct Setup {
    stream: StreamOptions,
    target: Option<Target>,
    upscale: SuperResolution,
    /// Starts at half the video's size, and grows to three times it after a second.
    grow: bool,
}

/// How the app gets its pictures. `None` copies them through memory.
fn targets() -> Vec<Option<Target>> {
    #[cfg(target_os = "macos")]
    return vec![None, Some(Target::CoreVideo)];
    #[cfg(not(target_os = "macos"))]
    vec![None]
}

fn play_with(window_id: u64, clip: &str, setup: Setup) -> Played {
    let Setup {
        stream,
        target,
        upscale,
        mut grow,
    } = setup;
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
        stream,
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
            super_resolution: upscale,
            hdr: HdrOutput::Auto,
            interpolation: Default::default(),
            buffer: Buffer::VOD,
            volume: Volume::default(),
            audio_delay_ms: 0,
        },
        target,
        mode_switch: false,
        startup_trace: None,
    };
    let backend = MpvBackend::default();
    let (player, mut updates) = backend.start(source, clip.into(), options, "test").unwrap();
    let start = if grow { [160., 90.] } else { [320., 180.] };
    player.resize(start[0], start[1], 1.);
    let mut played = Played {
        pictures: HashSet::new(),
        shared: false,
        width: 0,
        upscaled: false,
        most_bright: 0,
        last: Status::default(),
        position: 0.,
        sound: false,
    };
    let watch = async {
        while let Some(update) = updates.next().await {
            if let Some(frame) = update.frame {
                played.shared |= matches!(frame, Frame::Shared(..));
                if let Some(picture) = pixels(frame) {
                    played.width = played.width.max(picture.width());
                    let bright = |pixel: &&image::Rgba<u8>| pixel.0[..3].iter().all(|c| *c > 200);
                    let bright = picture.pixels().filter(bright).count();
                    played.most_bright = played.most_bright.max(bright);
                    let mut fingerprint = DefaultHasher::new();
                    picture.as_raw().hash(&mut fingerprint);
                    played.pictures.insert(fingerprint.finish());
                }
            }
            if let Some(status) = update.status {
                played.position = played.position.max(status.position);
                played.upscaled |= status.super_resolution.state == EnhancementState::Submitted;
                if grow && played.position > 1. {
                    grow = false;
                    player.resize(960., 540., 1.);
                }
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

fn pixels(frame: Frame) -> Option<image::RgbaImage> {
    match frame {
        Frame::Pixels(picture) => Some(picture.into_bgra()),
        #[cfg(target_os = "macos")]
        Frame::Shared(media_output::SharedFrame::CoreVideo(frame), _) => {
            Some(frame.capture().unwrap().into_bgra())
        }
        #[cfg(not(target_os = "macos"))]
        Frame::Shared(..) => None,
    }
}

#[test]
fn styled_subtitles_are_drawn() {
    for target in targets() {
        for styled_subtitles in [false, true] {
            let stream = StreamOptions {
                styled_subtitles,
                ..Default::default()
            };
            let shared = target.is_some();
            let setup = Setup {
                stream,
                target: target.clone(),
                ..Default::default()
            };
            let played = play_with(1, "styled.mkv", setup);
            eprintln!(
                "subtitles {styled_subtitles}, shared {}: {} bright pixels",
                played.shared, played.most_bright
            );
            assert_eq!(played.shared, shared);
            // The box is 100 by 50 in a 320 by 180 picture.
            if styled_subtitles {
                assert!((4000..6000).contains(&played.most_bright));
            } else {
                assert_eq!(played.most_bright, 0);
            }
        }
    }
}

#[test]
fn resizing_and_anime4k_work_while_playing() {
    for target in targets() {
        let run = |upscale| {
            let setup = Setup {
                target: target.clone(),
                upscale,
                grow: true,
                ..Default::default()
            };
            let played = play_with(1, "plain.mp4", setup);
            eprintln!(
                "{upscale:?}, shared {}: {} pictures, up to {} wide, upscaled {}",
                played.shared,
                played.pictures.len(),
                played.width,
                played.upscaled
            );
            assert!(played.to_the_end() && !played.pictures.is_empty());
            played
        };
        let plain = run(SuperResolution::Off);
        assert!(!plain.upscaled);
        let upscaled = run(SuperResolution::Anime4kS);
        assert!(plain.width >= 320);
        // Software drawing, which is all Linux has on a machine like GitHub's,
        // leaves enlarging to the window and has no Anime4K.
        if cfg!(windows) || target.is_some() {
            assert!(upscaled.upscaled);
            // Anime4K doubles the picture. On Mac the window does the rest.
            assert!(upscaled.width >= 640);
        }
    }
}

#[test]
fn dash_and_clearkey_streams_play() {
    let plain = play(1, "plain/a.mpd", &[]);
    assert!(plain.to_the_end() && plain.sound);
    assert!(plain.pictures.len() > 40, "{}", plain.pictures.len());

    for (clip, keys) in [
        ("one-key/a.mpd", &[VIDEO][..]),
        ("two-keys/a.mpd", &[VIDEO, AUDIO]),
    ] {
        let played = play(1, clip, keys);
        let same = played.same_as(&plain);
        eprintln!(
            "{clip}: {} pictures, {same}% the same",
            played.pictures.len()
        );
        assert!(played.to_the_end() && played.sound, "{clip}");
        assert!(same >= 80, "{clip}: the picture is damaged");
    }
}

#[test]
fn a_missing_or_wrong_video_key_never_shows_the_picture() {
    let plain = play(1, "plain/a.mpd", &[]);
    for keys in [&[][..], &[(VIDEO.0, AUDIO.1)]] {
        assert_eq!(play(1, "one-key/a.mpd", keys).same_as(&plain), 0);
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
