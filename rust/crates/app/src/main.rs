// Release builds on Windows must not open a console window.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod identity;

use gpui::{
    App, Bounds, Context, IntoElement, ParentElement, Render, Styled, TitlebarOptions, Window,
    WindowBounds, WindowOptions, div, prelude::*, px, rgb, size,
};

struct EmptyWindow;

impl Render for EmptyWindow {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .bg(rgb(0x0b0b0f))
            .text_color(rgb(0xffffff))
            .child(identity::APP_NAME)
    }
}

fn open_main_window(cx: &mut App) {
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

    let opening = cx.open_window(options, |_, cx| cx.new(|_| EmptyWindow));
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
        open_main_window(cx);
    });
}
