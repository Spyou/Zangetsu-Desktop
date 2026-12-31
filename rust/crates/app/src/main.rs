// Release builds on Windows must not open a console window.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod identity;
mod open;
mod player;

use gpui::{
    App, Bounds, Context, Entity, IntoElement, ParentElement, Render, Styled, TitlebarOptions,
    Window, WindowBounds, WindowOptions, div, prelude::*, px, rgb, size,
};

/// The window shows a test video when one is given, and just the app's name otherwise.
struct MainWindow {
    player: Option<Entity<player::PlayerView>>,
}

impl Render for MainWindow {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .bg(rgb(0x0b0b0f))
            .text_color(rgb(0xffffff))
            .map(|window| match &self.player {
                Some(player) => window.child(player.clone()),
                None => window.child(identity::APP_NAME),
            })
    }
}

fn open_main_window(open: Option<open::Open>, cx: &mut App) {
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

    let opening = cx.open_window(options, |window, cx| {
        let player = open.map(|open| cx.new(|cx| player::PlayerView::new(open, window, cx)));
        cx.new(|_| MainWindow { player })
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
    let open = match open::parse(std::env::args().skip(1)) {
        Ok(open) => open,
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

    gpui_platform::application().run(|cx| {
        cx.set_app_identity(identity::APP_ID, identity::APP_NAME);
        cx.on_window_closed(|cx, _| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();
        open_main_window(open, cx);
    });
}
