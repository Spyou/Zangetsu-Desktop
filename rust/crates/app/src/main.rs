// Release builds on Windows must not open a console window.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod identity;
mod log_file;
mod open;
mod player;
mod poster_test;
mod posters;
mod throwaway;

use std::{path::PathBuf, time::Instant};

use gpui::{
    AnyView, App, Bounds, Context, IntoElement, ParentElement, Render, Styled, TitlebarOptions,
    Window, WindowBounds, WindowOptions, div, prelude::*, px, rgb, size,
};

use open::Request;

/// The window shows a test when one is asked for, and the throwaway screen otherwise.
struct MainWindow {
    content: AnyView,
}

impl Render for MainWindow {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let began = Instant::now();
        // Runs right after this frame is drawn and handed to the graphics card.
        cx.defer(move |_| {
            throwaway::frames::record(throwaway::frames::Kind::Screen, began);
        });
        div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .bg(rgb(0x0b0b0f))
            .text_color(rgb(0xffffff))
            .child(self.content.clone())
    }
}

fn open_main_window(
    request: open::Request,
    posters: Vec<PathBuf>,
    launched: Instant,
    cx: &mut App,
) {
    let bounds = Bounds::centered(None, size(px(1280.), px(800.)), cx);
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        titlebar: Some(TitlebarOptions {
            title: Some(identity::APP_NAME.into()),
            ..Default::default()
        }),
        app_id: Some(identity::APP_ID.into()),
        window_min_size: Some(size(px(640.), px(400.))),
        ..Default::default()
    };

    let opening = cx.open_window(options, move |window, cx| {
        if let Some(gpu) = window.gpu_specs() {
            eprintln!(
                "graphics: {}, {} {}{}",
                gpu.device_name,
                gpu.driver_name,
                gpu.driver_info,
                if gpu.is_software_emulated {
                    ", without a graphics card"
                } else {
                    ""
                }
            );
        }
        let content: AnyView = match request {
            Request::Nothing => cx.new(|cx| throwaway::Screen::new(window, cx)).into(),
            Request::Video(open) => cx
                .new(|cx| player::PlayerView::new(*open, window, cx))
                .into(),
            Request::PosterTest(length) => cx
                .new(|cx| poster_test::PosterTest::new(posters, length, launched, window, cx))
                .into(),
        };
        cx.new(|_| MainWindow { content })
    });
    cx.spawn(async move |cx| match opening.await {
        Ok(_) => cx.update(|cx| cx.activate(true)),
        Err(error) => {
            eprintln!("Could not open the window: {error:#}");
            std::process::exit(1);
        }
    })
    .detach();
}

fn main() {
    let launched = Instant::now();
    let request = match open::parse(std::env::args().skip(1)) {
        Ok(request) => request,
        Err(error) => {
            eprintln!("{error}\n\n{}", open::USAGE);
            std::process::exit(2);
        }
    };
    let Some(data_dir) = identity::data_dir() else {
        eprintln!("Could not find this user's data folder");
        std::process::exit(1);
    };
    if let Err(error) = std::fs::create_dir_all(&data_dir) {
        eprintln!("Could not create {}: {error}", data_dir.display());
        std::process::exit(1);
    }

    // While developing, messages stay in the terminal.
    if !cfg!(debug_assertions)
        && let Err(error) = log_file::start(&data_dir.join("logs"))
    {
        eprintln!("Could not start the log file: {error}");
    }
    if let Err(error) = throwaway::frames::start(&data_dir.join("logs")) {
        eprintln!("Could not start the frame log: {error}");
    }
    let logs = data_dir.join("logs");
    eprintln!(
        "{} {} ({}), {} {}",
        identity::APP_NAME,
        env!("CARGO_PKG_VERSION"),
        option_env!("ZANGETSU_COMMIT").unwrap_or("own build"),
        std::env::consts::OS,
        std::env::consts::ARCH
    );

    throwaway::watcher::start(&logs, data_dir.join("throwaway/extensions/engine.log"));

    let (posters, launched) = match &request {
        Request::PosterTest(_) => match poster_test::make_posters(&data_dir.join("poster-test")) {
            // Making the pictures the first time doesn't count as start time.
            Ok(posters) => (posters, Instant::now()),
            Err(error) => {
                eprintln!("Could not make the test pictures: {error}");
                std::process::exit(1);
            }
        },
        _ => (Vec::new(), launched),
    };

    gpui_platform::application().run(move |cx| {
        cx.on_app_quit(move |_| {
            throwaway::watcher::closed_normally(&logs);
            async {}
        })
        .detach();
        cx.set_app_identity(identity::APP_ID, identity::APP_NAME);
        cx.on_window_closed(|cx, _| {
            eprintln!("app: window closed");
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();
        open_main_window(request, posters, launched, cx);
    });
}
