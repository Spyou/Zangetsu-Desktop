//! A bare video window for the tests in tasks 5 and 6. Task 19 builds the real player.

use std::{
    sync::Arc,
    time::{Duration, Instant},
};

use gpui::{
    ActivityGuard, Context, FocusHandle, IntoElement, KeyDownEvent, ObjectFit, Render, RenderImage,
    Styled, Subscription, Task, Window, div, img, prelude::*, px, rgb,
};
use media_core::playback::{
    Buffer, DisplayTiming, HdrOutput, Mode, OutputOptions, Phase, PictureFit, Start, Status,
    SuperResolution, VideoCommand, Volume,
};
use media_mpv_desktop::MpvBackend;
use media_output::{Backend, Command, Frame, FrameRelease, Options, Player, Target};

use crate::{
    identity,
    open::Open,
    throwaway::{frames, watcher::CountPlayer},
};

pub const USER_AGENT: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/140.0.0.0 Safari/537.36";
const LOG_EVERY: Duration = Duration::from_secs(10);

/// The picture on screen. mpv reuses a shared picture once `_release` is dropped.
struct Shown {
    image: Arc<RenderImage>,
    shared: bool,
    _release: Option<FrameRelease>,
}

pub struct PlayerView {
    // Dropped first, so mpv stops before the window's pictures go away.
    player: Option<Box<dyn Player>>,
    shown: Option<Shown>,
    status: Status,
    error: Option<String>,
    revision: u64,
    super_resolution: SuperResolution,
    frames: u64,
    started: Instant,
    repeat_for: Option<Duration>,
    /// Keeps the screen on while a video is open.
    _awake: Task<Option<ActivityGuard>>,
    logged: Instant,
    focus: FocusHandle,
    _backend: MpvBackend,
    _count: CountPlayer,
    _updates: Option<Task<()>>,
    _window_events: [Subscription; 2],
}

impl PlayerView {
    pub fn new(open: Open, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let repeat_for = open.repeat_for;
        let awake = window.prevent_display_sleep("Playing a video", cx);
        let awake = cx.spawn(async move |_, _| awake.await.ok());
        let backend = MpvBackend::default();
        let options = Options {
            window_id: window.window_handle().window_id().as_u64(),
            start: Start::default(),
            mode: Mode::Video,
            video: Default::default(),
            output: OutputOptions {
                hardware: Default::default(),
                hardware_frames: None,
                render_precision: Default::default(),
                super_resolution: SuperResolution::Off,
                hdr: HdrOutput::Auto,
                interpolation: Default::default(),
                buffer: Buffer::VOD,
                volume: Volume::default(),
                audio_delay_ms: 0,
            },
            target: target(window),
            mode_switch: false,
            startup_trace: None,
        };
        eprintln!("video: GPU sharing available: {}", options.target.is_some());

        let mut error = None;
        let mut player = None;
        let mut updates_task = None;
        match backend.start(open.source, open.title, options, USER_AGENT) {
            Ok((started, mut updates)) => {
                player = Some(started);
                updates_task = Some(cx.spawn_in(window, async move |view, cx| {
                    while let Some(update) = updates.next().await {
                        let updated = view.update_in(cx, |view, window, cx| {
                            if let Some(status) = update.status {
                                view.set_status(status, cx);
                            }
                            if let Some(frame) = update.frame {
                                view.set_frame(frame, window, cx);
                            }
                        });
                        if updated.is_err() {
                            break;
                        }
                    }
                }));
            }
            Err(failure) => error = Some(format!("Could not start the player: {failure}")),
        }
        if let Some(error) = &error {
            eprintln!("video: {error}");
        }

        let weak = cx.weak_entity();
        let display = window.observe_window_display(move |window, cx| {
            let _ = weak.update(cx, |view, cx| view.send_display_timing(window, cx));
        });
        // Hidden windows must not keep drawing video.
        let gate = player.as_ref().map(|player| player.output_gate());
        let visibility = window.observe_window_visibility(move |visibility, window, _| {
            if let Some(gate) = &gate {
                gate.set_video_visible(visibility.is_visible());
            }
            if visibility.is_visible() {
                window.refresh();
            }
        });
        let focus = cx.focus_handle();
        focus.focus(window, cx);

        let view = Self {
            player,
            shown: None,
            status: Status::default(),
            error,
            revision: 0,
            super_resolution: SuperResolution::Off,
            frames: 0,
            started: Instant::now(),
            repeat_for,
            _awake: awake,
            logged: Instant::now(),
            focus,
            _backend: backend,
            _count: CountPlayer::new(),
            _updates: updates_task,
            _window_events: [display, visibility],
        };
        view.send_display_timing(window, cx);
        view
    }

    pub fn status(&self) -> &Status {
        &self.status
    }

    pub fn toggle_pause(&self) {
        self.send(Command::TogglePause);
    }

    pub fn seek_to(&mut self, position: f64) {
        self.revision += 1;
        self.send(Command::SeekTo {
            position,
            revision: self.revision,
        });
    }

    /// Frees the last picture. Call it before dropping the view.
    pub fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.player = None;
        if let Some(old) = self.shown.take()
            && !old.shared
        {
            cx.drop_image(old.image, Some(window));
        }
    }

    fn send_display_timing(&self, window: &Window, cx: &gpui::App) {
        let timing = window.refresh_interval(cx).map(|interval| DisplayTiming {
            interval,
            sample: window.frame_time(),
        });
        self.send(Command::Video(VideoCommand::SetDisplay(timing)));
    }

    fn send(&self, command: Command) {
        if let Some(player) = &self.player {
            player.send(command);
        }
    }

    fn set_status(&mut self, status: Status, cx: &mut Context<Self>) {
        if status.phase != self.status.phase {
            eprintln!("video: {}", phase_name(&status.phase));
            if status.phase == Phase::Ended {
                self.on_end(cx);
            }
        }
        self.status = status;
        self.log_progress();
        cx.notify();
    }

    fn set_frame(&mut self, frame: Frame, window: &mut Window, cx: &mut Context<Self>) {
        let began = Instant::now();
        let next = match frame {
            Frame::Pixels(pixels) => Shown {
                image: Arc::new(RenderImage::new(smallvec::smallvec![image::Frame::new(
                    pixels.into_bgra()
                )])),
                shared: false,
                _release: None,
            },
            Frame::Shared(frame, release) => Shown {
                image: Arc::new(RenderImage::from_video_frame(frame)),
                shared: true,
                _release: release,
            },
        };
        if self.frames == 0 {
            frames::step("first picture of the video", self.started);
            let size = next.image.size(0);
            eprintln!(
                "video: first picture, {}x{}, {}",
                u32::from(size.width),
                u32::from(size.height),
                if next.shared {
                    "on the GPU"
                } else {
                    "copied through memory"
                }
            );
        }
        self.frames += 1;
        // Shared pictures can replace each other without laying the window out again.
        let presented = self
            .shown
            .as_ref()
            .is_some_and(|old| cx.present_video_image(&old.image, &next.image, window));
        if let Some(old) = self.shown.replace(next)
            && !old.shared
        {
            cx.drop_image(old.image, Some(window));
        }
        if !presented {
            cx.notify();
        }
        frames::record(frames::Kind::Video, began);
    }

    /// Task 5 needs numbers for a two-hour run: memory, dropped frames and sync.
    fn log_progress(&mut self) {
        if self.logged.elapsed() < LOG_EVERY {
            return;
        }
        self.logged = Instant::now();
        let memory = memory_stats::memory_stats().map_or(0, |usage| usage.physical_mem >> 20);
        let stats = &self.status.stats;
        if let Some(video) = self
            .status
            .info
            .as_ref()
            .and_then(|info| info.video.as_ref())
        {
            eprintln!(
                "video: {}, {}, {} kbit/s",
                video.codec.as_deref().unwrap_or("unknown format"),
                video
                    .color
                    .pixel_format
                    .as_deref()
                    .unwrap_or("unknown colors"),
                stats.video_bitrate.unwrap_or(0) / 1000
            );
        }
        eprintln!(
            "video: at {:.0}s of {:.0}s, memory {memory} MB, frames {}, dropped {}+{}, sync {:+.3}s, decoder {}",
            self.status.position,
            self.status.duration,
            self.frames,
            stats.decoder_dropped_frames.unwrap_or(0),
            stats.output_dropped_frames.unwrap_or(0),
            stats.av_offset_seconds.unwrap_or(0.),
            self.status
                .info
                .as_ref()
                .and_then(|info| info.video.as_ref()?.hardware_decoder_mode.clone())
                .unwrap_or_else(|| "unknown".into()),
        );
    }

    fn on_end(&mut self, cx: &mut Context<Self>) {
        let Some(length) = self.repeat_for else {
            return;
        };
        let played = self.started.elapsed();
        eprintln!("video: {} minutes done", played.as_secs() / 60);
        if played >= length {
            eprintln!("video: long test finished");
            cx.quit();
            return;
        }
        self.revision += 1;
        self.send(Command::Replay {
            revision: self.revision,
        });
    }

    fn seek(&mut self, seconds: f64) {
        self.seek_to((self.status.position + seconds).max(0.));
    }

    fn on_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event.keystroke.key.as_str() {
            "space" => self.send(Command::TogglePause),
            "left" => self.seek(-10.),
            "right" => self.seek(10.),
            "f" => window.toggle_fullscreen(),
            "escape" if window.is_fullscreen() => window.toggle_fullscreen(),
            "a" => {
                self.super_resolution = match self.super_resolution {
                    SuperResolution::Off => SuperResolution::Anime4kS,
                    SuperResolution::Anime4kS => SuperResolution::Anime4kM,
                    _ => SuperResolution::Off,
                };
                let name = match self.super_resolution {
                    SuperResolution::Anime4kS => "fast",
                    SuperResolution::Anime4kM => "quality",
                    _ => "off",
                };
                eprintln!("video: Anime4K {name}");
                self.send(Command::Video(VideoCommand::SetSuperResolution(
                    self.super_resolution,
                )));
            }
            _ => return,
        }
        cx.stop_propagation();
    }
}

/// How to hand pictures to the window without copying them.
fn target(window: &Window) -> Option<Target> {
    let target = window.video_target();
    // Raw decoded pictures would skip mpv's drawing, and with it the styled
    // subtitles. On Mac our mpv patch draws them first.
    #[cfg(target_os = "linux")]
    let target = target.map(|Target::DmaBuf(mut target)| {
        target.direct_yuv = false;
        Target::DmaBuf(target)
    });
    target
}

fn phase_name(phase: &Phase) -> String {
    match phase {
        Phase::Loading => "loading".into(),
        Phase::Playing => "playing".into(),
        Phase::Paused => "paused".into(),
        Phase::Buffering => "buffering".into(),
        Phase::Ended => "ended".into(),
        Phase::Failed(reason) => format!("failed: {reason}"),
    }
}

impl Render for PlayerView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let view = window.viewport_size();
        let scale = window.scale_factor();
        let available = [f32::from(view.width), f32::from(view.height)];
        let (width, height) = PictureFit::Auto.layout(available, self.status.display_size, scale);
        if let Some(player) = &self.player
            && !window.is_fullscreen_transitioning()
        {
            player.resize(width, height, scale);
        }
        let message = match (&self.error, &self.status.phase) {
            (Some(error), _) => Some(error.clone()),
            (_, Phase::Failed(_)) => Some("This video could not be played.".into()),
            (_, Phase::Loading) if self.shown.is_none() => Some(identity::APP_NAME.into()),
            _ => None,
        };
        div()
            .size_full()
            .relative()
            .flex()
            .items_center()
            .justify_center()
            .bg(rgb(0x000000))
            .text_color(rgb(0xffffff))
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::on_key))
            .children(self.shown.as_ref().map(|shown| {
                img(shown.image.clone())
                    .flex_none()
                    .w(px(width))
                    .h(px(height))
                    .object_fit(ObjectFit::Fill)
            }))
            .children(message.map(|message| div().absolute().child(message)))
    }
}
