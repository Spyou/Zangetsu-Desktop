//! A throwaway screen, so that testers can use the engines and the player before
//! the real app exists. Delete this folder once task 17 builds the real screens.
//! Nothing else may depend on it.

#[cfg(windows)]
mod check_window;
pub mod frames;
mod sources;
pub mod watcher;

use std::{
    collections::HashMap,
    ops::Range,
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

use gpui::{
    AnyElement, ClickEvent, Context, Div, Entity, ExternalPaths, FocusHandle, IntoElement,
    KeyDownEvent, MouseButton, MouseDownEvent, ObjectFit, PathPromptOptions, Render, RenderImage,
    SharedString, Stateful, Subscription, Window, div, img, prelude::*, px, rgb, rgba,
    uniform_list,
};
use media_core::{
    playback::Phase,
    source::{Media, MediaCandidate, Source, StreamOptions},
};

use crate::{identity, open::Open, player::PlayerView};
use sources::{Detail, Item, Link, Offer, Opened, Picture, Provider, Sources};

const CARD: [f32; 2] = [150., 225.];
const PAGE_SIZE: [u32; 2] = [1600, 2400];
const HIDE_CONTROLS_AFTER: Duration = Duration::from_secs(3);
const BAR_MARGIN: f32 = 24.;

/// What to do again after the person passed a site's check.
#[derive(Clone, Copy)]
enum Again {
    Browse(u32),
    Title(usize),
    Episode(usize),
}

enum Place {
    Browse,
    AddSources,
    Title,
    Video,
    Pages,
}

struct Watching {
    began: Instant,
    title: String,
    links: Vec<Link>,
    link: usize,
    player: Entity<PlayerView>,
    _changes: Subscription,
}

impl Watching {
    /// What became of this link, when it is closed or replaced.
    fn log_result(&self, cx: &gpui::App) {
        let status = self.player.read(cx).status();
        let result = match &status.phase {
            Phase::Failed(reason) => format!("failed: {}", sources::only_hosts(reason)),
            Phase::Loading => "never started".into(),
            _ if status.position > 0. => "worked".into(),
            _ => "opened, but didn't move".into(),
        };
        eprintln!(
            "link {}: {result}, closed after {:.1}s, at {:.0}s of {:.0}s, {} frames dropped",
            self.link + 1,
            self.began.elapsed().as_secs_f64(),
            status.position,
            status.duration,
            status.stats.decoder_dropped_frames.unwrap_or(0)
                + status.stats.output_dropped_frames.unwrap_or(0)
        );
    }
}

/// A link or file that needs no special headers.
fn online(address: String) -> Source {
    Source::Online(Media {
        audio_key: None,
        volume: None,
        candidates: vec![MediaCandidate {
            url: address,
            audio: None,
        }],
        referer: String::new(),
        stream: StreamOptions {
            styled_subtitles: true,
            ..Default::default()
        },
    })
}

struct Field {
    text: String,
    hint: &'static str,
    focus: FocusHandle,
}

pub struct Screen {
    sources: Arc<Sources>,
    place: Place,
    message: Option<SharedString>,
    /// The page whose Cloudflare check stopped the last request.
    check: Option<String>,
    again: Option<Again>,
    busy: Option<SharedString>,
    /// Goes up with every request, so that late answers are thrown away.
    request: Arc<AtomicU64>,

    providers: Vec<Provider>,
    chosen: Option<Provider>,
    items: Vec<Item>,
    page: u32,
    search: Field,

    repository: Field,
    offers: Vec<Offer>,
    find_offer: Field,
    find_provider: Field,

    title: Option<(Item, Detail)>,
    watching: Option<Watching>,
    /// The one that plays.
    torrent: Option<torrents::stream::Playing>,
    stop_torrent: Arc<AtomicBool>,
    mouse_moved: Instant,
    /// Where Back goes after a video that didn't come from a source.
    from_source: bool,

    pages: Vec<Picture>,
    page_shown: usize,

    /// `None` while loading or when it failed.
    pictures: HashMap<String, Option<Arc<RenderImage>>>,
    focus: FocusHandle,
    walk: Option<Instant>,
}

impl Screen {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let engines = std::env::var_os("ZANGETSU_ENGINES").map_or_else(
            || {
                std::env::current_exe()
                    .ok()
                    .and_then(|app| {
                        // A Mac app keeps everything that isn't the program there.
                        let folder = if cfg!(target_os = "macos") {
                            "../Resources/engines"
                        } else {
                            "engines"
                        };
                        Some(app.parent()?.join(folder))
                    })
                    .unwrap_or_default()
            },
            PathBuf::from,
        );
        let data = identity::data_dir().unwrap_or_default().join("throwaway");
        let field = |hint, cx: &mut Context<Self>| Field {
            text: String::new(),
            hint,
            focus: cx.focus_handle(),
        };
        let mut screen = Self {
            sources: Arc::new(Sources::new(engines, data)),
            place: Place::Browse,
            message: None,
            check: None,
            again: None,
            busy: None,
            request: Arc::default(),
            providers: Vec::new(),
            chosen: None,
            items: Vec::new(),
            page: 1,
            search: field("Search, or paste a video or magnet link", cx),
            repository: field("Repository link", cx),
            offers: Vec::new(),
            find_offer: field("Find a source by name, type or language", cx),
            find_provider: field("Find a source", cx),
            title: None,
            watching: None,
            torrent: None,
            stop_torrent: Arc::default(),
            mouse_moved: Instant::now(),
            from_source: false,
            pages: Vec::new(),
            page_shown: 0,
            pictures: HashMap::new(),
            focus: cx.focus_handle(),
            // Used by the test build on GitHub: go through the screen alone.
            walk: std::env::var_os("ZANGETSU_WALK").map(|_| Instant::now()),
        };
        screen.focus.focus(window, cx);
        screen.list_sources(window, cx);
        eprintln!("screen: ready");
        screen
    }

    /// Runs `work` on its own thread, because the engines can take very long.
    fn ask<T: Send + 'static>(
        &mut self,
        name: &'static str,
        busy: impl Into<SharedString>,
        work: impl FnOnce(&Sources) -> T + Send + 'static,
        done: impl FnOnce(&mut Self, T, &mut Window, &mut Context<Self>) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let request = self.request.fetch_add(1, Ordering::Relaxed) + 1;
        self.busy = Some(busy.into());
        self.check = None;
        // Forget a check that an earlier request met.
        let _ = self.sources.blocked("");
        let began = Instant::now();
        self.message = None;
        cx.notify();
        let sources = self.sources.clone();
        let (send, receive) = async_channel::bounded(1);
        std::thread::spawn(move || send.send_blocking(work(&sources)));
        cx.spawn_in(window, async move |screen, cx| {
            let Ok(answer) = receive.recv().await else {
                return;
            };
            frames::step(name, began);
            let _ = screen.update_in(cx, |screen, window, cx| {
                if screen.request.load(Ordering::Relaxed) == request {
                    screen.busy = None;
                    done(screen, answer, window, cx);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn fail(&mut self, error: impl Into<SharedString>) {
        let error = error.into();
        eprintln!("screen: error: {}", sources::only_hosts(&error));
        self.check = self.sources.blocked(&error);
        self.message = Some(if self.check.is_some() {
            if cfg!(windows) {
                "This site wants to check that you are a person.".into()
            } else {
                "This site has a Cloudflare check. Its window is only on Windows for now.".into()
            }
        } else {
            error
        });
        if self.walk.is_some() {
            eprintln!("walk: failed: {}", self.message.as_deref().unwrap_or(""));
            std::process::exit(1);
        }
    }

    fn list_sources(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.ask(
            "starting the sources",
            "Starting the sources…",
            Sources::list,
            |screen, (providers, problems), window, cx| {
                eprintln!("screen: {} sources", providers.len());
                screen.providers = providers;
                if matches!(screen.place, Place::AddSources) && problems.is_empty() {
                    screen.busy = Some("Added. Press Back to see it in the list.".into());
                }
                if !problems.is_empty() {
                    screen.fail(problems.join("\n"));
                }
                let gone = screen
                    .chosen
                    .as_ref()
                    .is_none_or(|chosen| !screen.providers.contains(chosen));
                if gone && let Some(first) = screen.providers.first().cloned() {
                    let message = screen.message.take();
                    screen.choose(first, window, cx);
                    screen.message = message;
                }
            },
            window,
            cx,
        );
    }

    fn choose(&mut self, provider: Provider, window: &mut Window, cx: &mut Context<Self>) {
        eprintln!("source: {} ({})", provider.name, provider.label());
        self.chosen = Some(provider);
        // `ZANGETSU_WALK` holds what to search for.
        self.search.text = std::env::var("ZANGETSU_WALK").unwrap_or_default();
        self.browse(1, window, cx);
    }

    fn browse(&mut self, page: u32, window: &mut Window, cx: &mut Context<Self>) {
        let Some(provider) = self.chosen.clone() else {
            return;
        };
        self.again = Some(Again::Browse(page));
        self.place = Place::Browse;
        self.page = page;
        self.items.clear();
        self.free_pictures(window, cx);
        let query = self.search.text.trim().to_owned();
        let what = if query.is_empty() {
            "popular titles"
        } else {
            "a search"
        };
        eprintln!("screen: {what}, page {page}");
        self.ask(
            "listing titles",
            format!("Loading {}…", provider.name),
            move |sources| sources.browse(&provider, &query, page),
            |screen, answer, window, cx| match answer {
                Ok(items) => {
                    eprintln!("screen: {} titles", items.len());
                    if items.is_empty() {
                        screen.fail("Nothing found.");
                        return;
                    }
                    let covers = items.iter().filter_map(|item| item.picture.clone());
                    let scale = window.scale_factor();
                    let size = CARD.map(|side| (side * scale).round() as u32);
                    screen.load_pictures(covers.collect(), size, window, cx);
                    screen.items = items;
                    if screen.walk.is_some() {
                        screen.open_title(0, window, cx);
                    }
                }
                Err(error) => screen.fail(error),
            },
            window,
            cx,
        );
    }

    fn pass_check(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(url) = self.check.clone() else {
            return;
        };
        eprintln!("check: opening {}", sources::only_hosts(&url));
        self.ask(
            "passing the check",
            "Pass the check in the new window…",
            move |sources| sources.pass_check(&url),
            |screen, answer, window, cx| match (answer, screen.again) {
                (Ok(()), Some(Again::Browse(page))) => screen.browse(page, window, cx),
                (Ok(()), Some(Again::Title(index))) => screen.open_title(index, window, cx),
                (Ok(()), Some(Again::Episode(index))) => screen.open_episode(index, window, cx),
                (Ok(()), None) => {}
                (Err(error), _) => screen.fail(error),
            },
            window,
            cx,
        );
    }

    fn load_pictures(
        &mut self,
        pictures: Vec<Picture>,
        size: [u32; 2],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(provider) = self.chosen.clone() else {
            return;
        };
        for picture in pictures {
            if self.pictures.contains_key(&picture.url) {
                continue;
            }
            self.pictures.insert(picture.url.clone(), None);
            let sources = self.sources.clone();
            let provider = provider.clone();
            let (send, receive) = async_channel::bounded(1);
            let url = picture.url.clone();
            // The receiver goes away together with the screen that wanted it.
            std::thread::spawn(move || {
                let wanted = || !send.is_closed();
                let _ = send.send_blocking(sources.picture(&provider, &picture, size, wanted));
            });
            cx.spawn_in(window, async move |screen, cx| {
                let image = match receive.recv().await {
                    Ok(Ok(image)) => Some(image),
                    Ok(Err(error)) => {
                        eprintln!("picture: failed: {}", sources::only_hosts(&error));
                        None
                    }
                    Err(_) => None,
                };
                let _ = screen.update_in(cx, |screen, _, cx| {
                    if let Some(place) = screen.pictures.get_mut(&url) {
                        *place = image.map(|image| {
                            count_picture(&image, true);
                            Arc::new(image)
                        });
                        cx.notify();
                    }
                });
            })
            .detach();
        }
    }

    fn free_pictures(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        for (_, image) in self.pictures.drain() {
            if let Some(image) = image {
                count_picture(&image, false);
                cx.drop_image(image, Some(window));
            }
        }
    }

    fn open_title(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some((provider, item)) = self.chosen.clone().zip(self.items.get(index).cloned()) else {
            return;
        };
        self.again = Some(Again::Title(index));
        let asked = item.clone();
        self.ask(
            "opening a title",
            "Opening…",
            move |sources| sources.detail(&provider, &asked),
            move |screen, answer, window, cx| match answer {
                Ok(detail) => {
                    eprintln!("screen: a title with {} episodes", detail.episodes.len());
                    let none = detail.episodes.is_empty();
                    screen.title = Some((item, detail));
                    screen.place = Place::Title;
                    if none {
                        screen.fail("This source lists nothing to open here.");
                    } else if screen.walk.is_some() {
                        screen.open_episode(0, window, cx);
                    }
                }
                Err(error) => screen.fail(error),
            },
            window,
            cx,
        );
    }

    fn open_episode(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(provider) = self.chosen.clone() else {
            return;
        };
        let Some((_, detail)) = &self.title else {
            return;
        };
        let Some((name, data)) = detail.episodes.get(index).cloned() else {
            return;
        };
        self.again = Some(Again::Episode(index));
        let title = format!("{}: {name}", detail.title);
        self.ask(
            "getting links or pages",
            "Getting the links…",
            move |sources| sources.open(&provider, &data),
            move |screen, answer, window, cx| match answer {
                Ok(Opened::Video(links)) => {
                    eprintln!("screen: {} links", links.len());
                    screen.from_source = true;
                    screen.watch(title, links, 0, window, cx);
                }
                Ok(Opened::Pages(pages)) => {
                    eprintln!("screen: {} pages", pages.len());
                    screen.pages = pages;
                    screen.place = Place::Pages;
                    screen.focus.focus(window, cx);
                    screen.show_page(0, window, cx);
                }
                Err(error) => screen.fail(error),
            },
            window,
            cx,
        );
    }

    fn show_page(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        if index >= self.pages.len() {
            return;
        }
        self.page_shown = index;
        eprintln!("screen: page {} of {}", index + 1, self.pages.len());
        // Keep the page before, and have the next two ready.
        let near = index.saturating_sub(1)..(index + 3).min(self.pages.len());
        for (other, page) in self.pages.iter().enumerate() {
            if !near.contains(&other)
                && let Some(Some(image)) = self.pictures.remove(&page.url)
            {
                count_picture(&image, false);
                cx.drop_image(image, Some(window));
            }
        }
        let wanted = self.pages[near].to_vec();
        self.load_pictures(wanted, PAGE_SIZE, window, cx);
        cx.notify();
    }

    fn watch(
        &mut self,
        title: String,
        links: Vec<Link>,
        link: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        eprintln!(
            "link {} of {}: {}",
            link + 1,
            links.len(),
            links[link].describe()
        );
        if links[link].url.starts_with("magnet:") {
            let address = links[link].url.clone();
            self.play_torrent(title, links, link, address, window, cx);
            return;
        }
        let source = links[link].source();
        self.play(title, links, link, source, window, cx);
    }

    fn play(
        &mut self,
        title: String,
        links: Vec<Link>,
        link: usize,
        source: Source,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.stop(window, cx);
        let open = Open {
            title: title.clone(),
            source,
            repeat_for: None,
        };
        let player = cx.new(|cx| PlayerView::new(open, window, cx));
        let changes = cx.observe(&player, |_, _, cx| cx.notify());
        self.watching = Some(Watching {
            began: Instant::now(),
            title,
            links,
            link,
            player,
            _changes: changes,
        });
        self.mouse_moved = Instant::now();
        self.message = None;
        self.place = Place::Video;
        cx.notify();
    }

    /// Finds people who share it first, which can take a minute.
    fn play_torrent(
        &mut self,
        title: String,
        links: Vec<Link>,
        link: usize,
        address: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let stop = Arc::new(AtomicBool::new(false));
        self.stop_torrent = stop.clone();
        self.ask(
            "starting a torrent",
            "Looking for people who share this torrent…",
            move |sources| sources.torrent(&address, &stop),
            move |screen, answer, window, cx| match answer {
                Ok(torrent) => {
                    let source = online(torrent.url.clone());
                    screen.play(title, links, link, source, window, cx);
                    screen.torrent = Some(torrent);
                }
                Err(error) => screen.fail(error),
            },
            window,
            cx,
        );
    }

    /// Plays a file or a pasted link, without any source.
    fn play_address(&mut self, address: String, window: &mut Window, cx: &mut Context<Self>) {
        // Leave no answer behind that would open something else on top.
        self.request.fetch_add(1, Ordering::Relaxed);
        self.busy = None;
        self.from_source = false;
        eprintln!(
            "screen: a file or pasted link, {}",
            kind_of_address(&address)
        );
        let source = online(address);
        self.play("Your video".into(), Vec::new(), 0, source, window, cx);
    }

    fn stop(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(watching) = self.watching.take() {
            watching.log_result(cx);
            watching
                .player
                .update(cx, |player, cx| player.close(window, cx));
        }
        if let Some(torrent) = self.torrent.take() {
            eprintln!("torrent: closed, {:?}", torrent.status());
        }
    }

    fn back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        eprintln!("screen: back");
        self.stop_torrent.store(true, Ordering::Relaxed);
        self.request.fetch_add(1, Ordering::Relaxed);
        self.busy = None;
        self.message = None;
        self.place = match self.place {
            Place::Video if self.from_source => Place::Title,
            Place::Pages => {
                for page in self.pages.drain(..) {
                    if let Some(Some(image)) = self.pictures.remove(&page.url) {
                        count_picture(&image, false);
                        cx.drop_image(image, Some(window));
                    }
                }
                Place::Title
            }
            _ => Place::Browse,
        };
        self.stop(window, cx);
        if window.is_fullscreen() {
            window.toggle_fullscreen();
        }
        self.focus.focus(window, cx);
        cx.notify();
    }

    fn pick(&mut self, sources: bool, window: &mut Window, cx: &mut Context<Self>) {
        let picked = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: sources,
            prompt: None,
        });
        cx.spawn_in(window, async move |screen, cx| {
            if let Ok(Ok(Some(paths))) = picked.await {
                let _ = screen.update_in(cx, |screen, window, cx| screen.take(paths, window, cx));
            }
        })
        .detach();
    }

    /// Extension files are added, and anything else is played.
    fn take(&mut self, paths: Vec<PathBuf>, window: &mut Window, cx: &mut Context<Self>) {
        let (extensions, others): (Vec<_>, Vec<_>) = paths.into_iter().partition(|path| {
            path.extension().is_some_and(|kind| {
                kind.eq_ignore_ascii_case("cs3") || kind.eq_ignore_ascii_case("apk")
            })
        });
        if !extensions.is_empty() {
            self.add(
                move |sources| extensions.iter().try_for_each(|file| sources.add(file)),
                window,
                cx,
            );
        } else if let Some(video) = others.first() {
            self.play_address(video.to_string_lossy().into_owned(), window, cx);
        }
    }

    fn add(
        &mut self,
        work: impl FnOnce(&Sources) -> Result<(), String> + Send + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.ask(
            "adding a source",
            "Adding the source…",
            work,
            |screen, answer, window, cx| match answer {
                Ok(()) => {
                    eprintln!("screen: a source was added");
                    screen.list_sources(window, cx);
                }
                Err(error) => screen.fail(error),
            },
            window,
            cx,
        );
    }

    fn read_repository(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let link = self.repository.text.clone();
        self.offers.clear();
        self.find_offer.text.clear();
        self.ask(
            "reading a repository",
            "Reading the repository…",
            move |sources| sources.repository(&link),
            |screen, answer, _, _| match answer {
                Ok(offers) => screen.offers = offers,
                Err(error) => screen.fail(error),
            },
            window,
            cx,
        );
    }

    fn submit_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.search.text.trim();
        let address = text.to_owned();
        if text.starts_with("magnet:") || text.ends_with(".torrent") {
            self.from_source = false;
            self.play_torrent("Your torrent".into(), Vec::new(), 0, address, window, cx);
        } else if text.contains("://") {
            self.play_address(address, window, cx);
        } else {
            self.browse(1, window, cx);
        }
    }

    fn on_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let page = self.page_shown;
        match (&self.place, event.keystroke.key.as_str()) {
            (Place::Browse, _) => return,
            (_, "escape") => self.back(window, cx),
            (Place::Pages, "right" | "down" | "space" | "pagedown") => {
                self.show_page(page + 1, window, cx);
            }
            (Place::Pages, "left" | "up" | "pageup") if page > 0 => {
                self.show_page(page - 1, window, cx);
            }
            _ => return,
        }
        cx.stop_propagation();
    }

    fn field(
        &self,
        id: &'static str,
        field: &Field,
        get: fn(&mut Self) -> &mut Field,
        submit: fn(&mut Self, &mut Window, &mut Context<Self>),
        window: &Window,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        let focused = field.focus.is_focused(window);
        let focus = field.focus.clone();
        let shown = match (field.text.is_empty(), focused) {
            (true, false) => field.hint.to_owned(),
            (_, true) => format!("{}|", field.text),
            (false, false) => field.text.clone(),
        };
        div()
            .id(id)
            .track_focus(&field.focus)
            .flex_1()
            .min_w_0()
            .px_3()
            .py_2()
            .rounded_md()
            .bg(rgb(0x1a1a22))
            .border_1()
            .border_color(rgb(if focused { 0xe50914 } else { 0x33333d }))
            .text_color(rgb(if field.text.is_empty() && !focused {
                0x888890
            } else {
                0xffffff
            }))
            .overflow_hidden()
            .whitespace_nowrap()
            .cursor_text()
            .on_click(move |_, window, cx| focus.focus(window, cx))
            .on_key_down(
                cx.listener(move |screen, event: &KeyDownEvent, window, cx| {
                    let key = &event.keystroke;
                    let field = get(screen);
                    match key.key.as_str() {
                        "enter" => submit(screen, window, cx),
                        "backspace" if key.modifiers.secondary(cx) => field.text.clear(),
                        "backspace" => drop(field.text.pop()),
                        "v" if key.modifiers.secondary(cx) => {
                            if let Some(text) =
                                cx.read_from_clipboard().and_then(|item| item.text())
                            {
                                field.text.push_str(text.trim());
                            }
                        }
                        _ if key.modifiers.platform
                            || (key.modifiers.control && !key.modifiers.alt) =>
                        {
                            return;
                        }
                        _ => match &key.key_char {
                            Some(typed) if !typed.chars().any(char::is_control) => {
                                field.text.push_str(typed);
                            }
                            _ => return,
                        },
                    }
                    cx.stop_propagation();
                    cx.notify();
                }),
            )
            .child(shown)
    }

    fn browse_screen(&self, window: &Window, cx: &Context<Self>) -> AnyElement {
        let wanted = |provider: &Provider| {
            let words = format!("{} {}", provider.name, provider.label());
            matches(&self.find_provider.text, &words)
        };
        let shown = self.providers.iter().enumerate();
        let sources = shown
            .filter(|(_, provider)| wanted(provider))
            .map(|(index, provider)| {
                let chosen = self.chosen.as_ref() == Some(provider);
                let provider = provider.clone();
                div()
                    .id(("source", index))
                    .flex_none()
                    .px_3()
                    .py_2()
                    .rounded_md()
                    .cursor_pointer()
                    .when(chosen, |row| row.bg(rgb(0x2a2a35)))
                    .hover(|row| row.bg(rgb(0x22222b)))
                    .child(div().text_ellipsis().child(provider.name.clone()))
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(0x888890))
                            .child(provider.label()),
                    )
                    .on_click(cx.listener(move |screen, _, window, cx| {
                        screen.choose(provider.clone(), window, cx);
                    }))
            });
        let cards = self.items.iter().enumerate().map(|(index, item)| {
            let picture = item.picture.as_ref();
            let image = picture.and_then(|picture| self.pictures.get(&picture.url)?.clone());
            div()
                .id(("title", index))
                .w(px(CARD[0]))
                .flex_none()
                .cursor_pointer()
                .child(
                    div()
                        .w(px(CARD[0]))
                        .h(px(CARD[1]))
                        .rounded_md()
                        .overflow_hidden()
                        .bg(rgb(0x1a1a22))
                        .children(
                            image.map(|image| img(image).size_full().object_fit(ObjectFit::Cover)),
                        ),
                )
                .child(
                    div()
                        .pt_1()
                        .text_sm()
                        .line_clamp(2)
                        .child(item.title.clone()),
                )
                .on_click(cx.listener(move |screen, _, window, cx| {
                    screen.open_title(index, window, cx);
                }))
        });
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(
                div()
                    .flex()
                    .gap_2()
                    .p_3()
                    .child(self.field(
                        "search",
                        &self.search,
                        |screen| &mut screen.search,
                        Self::submit_search,
                        window,
                        cx,
                    ))
                    .child(button("go", "Search").on_click(
                        cx.listener(|screen, _, window, cx| screen.submit_search(window, cx)),
                    ))
                    .child(button("add", "Add sources").on_click(cx.listener(
                        |screen, _, _, cx| {
                            screen.place = Place::AddSources;
                            screen.message = None;
                            cx.notify();
                        },
                    )))
                    .child(button("file", "Play a file").on_click(
                        cx.listener(|screen, _, window, cx| screen.pick(false, window, cx)),
                    )),
            )
            .child(self.notice(cx))
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .child(
                        div()
                            .id("sources")
                            .w(px(220.))
                            .flex_none()
                            .h_full()
                            .p_2()
                            .flex()
                            .flex_col()
                            .overflow_y_scroll()
                            .when(self.providers.len() > 8, |list| {
                                list.child(div().flex().flex_none().pb_2().child(self.field(
                                    "find-provider",
                                    &self.find_provider,
                                    |screen| &mut screen.find_provider,
                                    |_, _, _| {},
                                    window,
                                    cx,
                                )))
                            })
                            .children(sources),
                    )
                    .child(
                        div()
                            .id("titles")
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .p_2()
                            .overflow_y_scroll()
                            .child(div().flex().flex_wrap().gap_4().children(cards))
                            .when(!self.items.is_empty(), |list| {
                                let page = self.page;
                                list.child(
                                    div()
                                        .flex()
                                        .gap_2()
                                        .py_4()
                                        .when(page > 1, |row| {
                                            row.child(button("before", "Previous").on_click(
                                                cx.listener(move |screen, _, window, cx| {
                                                    screen.browse(page - 1, window, cx);
                                                }),
                                            ))
                                        })
                                        .child(button("next", "Next page").on_click(cx.listener(
                                            move |screen, _, window, cx| {
                                                screen.browse(page + 1, window, cx);
                                            },
                                        ))),
                                )
                            }),
                    ),
            )
            .into_any_element()
    }

    fn add_screen(&self, window: &Window, cx: &Context<Self>) -> AnyElement {
        let found: Vec<usize> = self
            .offers
            .iter()
            .enumerate()
            .filter(|(_, offer)| {
                matches(
                    &self.find_offer.text,
                    &format!("{} {}", offer.name, offer.about),
                )
            })
            .map(|(index, _)| index)
            .collect();
        let count = format!("{} of {}", found.len(), self.offers.len());
        // Only the rows on screen are made, because a repository can have
        // more than a thousand.
        let rows = uniform_list(
            "offers",
            found.len(),
            cx.processor(move |screen, rows: Range<usize>, _, cx| {
                rows.filter_map(|row| {
                    let index = *found.get(row)?;
                    Some(Self::offer_row(index, screen.offers.get(index)?, cx))
                })
                .collect::<Vec<_>>()
            }),
        )
        .flex_1()
        .min_h_0();
        div()
            .size_full()
            .p_3()
            .flex()
            .flex_col()
            .gap_3()
            .child(
                div()
                    .flex()
                    .gap_2()
                    .child(self.back_button(cx))
                    .child(self.field(
                        "repository",
                        &self.repository,
                        |screen| &mut screen.repository,
                        Self::read_repository,
                        window,
                        cx,
                    ))
                    .child(button("read", "Open").on_click(cx.listener(
                        |screen, _, window, cx| screen.read_repository(window, cx),
                    )))
                    .child(button("pick", "Choose files").on_click(
                        cx.listener(|screen, _, window, cx| screen.pick(true, window, cx)),
                    )),
            )
            .child(div().text_color(rgb(0x888890)).child(
                "Paste a CloudStream, Aniyomi or Mihon repository link, or choose .cs3 and .apk files.",
            ))
            .child(self.notice(cx))
            .when(!self.offers.is_empty(), |screen| {
                screen
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_3()
                            .child(self.field(
                                "find-offer",
                                &self.find_offer,
                                |screen| &mut screen.find_offer,
                                |_, _, _| {},
                                window,
                                cx,
                            ))
                            .child(count),
                    )
                    .child(rows)
            })
            .into_any_element()
    }

    fn offer_row(index: usize, offer: &Offer, cx: &Context<Self>) -> Div {
        let wanted = offer.clone();
        div()
            .flex()
            .items_center()
            .gap_3()
            .pb_2()
            .child(button(("install", index), "Install").on_click(cx.listener(
                move |screen, _, window, cx| {
                    let offer = wanted.clone();
                    screen.add(move |sources| sources.install(&offer), window, cx);
                },
            )))
            .child(offer.name.clone())
            .child(div().text_color(rgb(0x888890)).child(offer.about.clone()))
    }

    fn title_screen(&self, cx: &Context<Self>) -> AnyElement {
        let Some((item, detail)) = &self.title else {
            return div().into_any_element();
        };
        let picture = item.picture.as_ref();
        let image = picture.and_then(|picture| self.pictures.get(&picture.url)?.clone());
        let episodes = detail
            .episodes
            .iter()
            .enumerate()
            .map(|(index, (name, _))| {
                button(("episode", index), name.clone())
                    .flex_none()
                    .on_click(cx.listener(move |screen, _, window, cx| {
                        screen.open_episode(index, window, cx);
                    }))
            });
        div()
            .size_full()
            .p_3()
            .flex()
            .flex_col()
            .gap_3()
            .child(div().flex().child(self.back_button(cx)))
            .child(self.notice(cx))
            .child(
                div()
                    .id("title")
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .overflow_y_scroll()
                    .child(
                        div()
                            .flex()
                            .flex_none()
                            .gap_4()
                            .children(image.map(|image| {
                                img(image)
                                    .flex_none()
                                    .w(px(CARD[0]))
                                    .h(px(CARD[1]))
                                    .object_fit(ObjectFit::Cover)
                            }))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .child(div().text_2xl().child(detail.title.clone()))
                                    .child(
                                        div().text_color(rgb(0xbbbbc4)).child(detail.text.clone()),
                                    ),
                            ),
                    )
                    .children(episodes),
            )
            .into_any_element()
    }

    fn video_screen(&self, window: &Window, cx: &Context<Self>) -> AnyElement {
        let Some(watching) = &self.watching else {
            return div().into_any_element();
        };
        let status = watching.player.read(cx).status();
        let (position, duration) = (status.position, status.duration);
        let stopped = !matches!(status.phase, Phase::Playing);
        let failed = matches!(status.phase, Phase::Failed(_));
        let controls = stopped || self.mouse_moved.elapsed() < HIDE_CONTROLS_AFTER;
        let toggle = if matches!(status.phase, Phase::Paused) {
            "Play"
        } else {
            "Pause"
        };
        let part = if duration > 0. {
            (position / duration).clamp(0., 1.) as f32
        } else {
            0.
        };
        let width = f32::from(window.viewport_size().width) - 2. * BAR_MARGIN;
        let player = watching.player.clone();
        let link = watching.link;
        let count = watching.links.len();

        div()
            .size_full()
            .relative()
            .on_mouse_move(cx.listener(|screen, _, _, cx| {
                screen.mouse_moved = Instant::now();
                cx.notify();
            }))
            .child(watching.player.clone())
            .when(controls, |view| {
                view.child(
                    div()
                        .absolute()
                        .top_0()
                        .left_0()
                        .right_0()
                        .p_3()
                        .flex()
                        .items_center()
                        .gap_3()
                        .bg(rgba(0x000000a0))
                        .child(self.back_button(cx))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_ellipsis()
                                .child(watching.title.clone()),
                        )
                        .when(count > 1, |bar| {
                            let name = &watching.links[link].name;
                            bar.child(
                                button(
                                    "link",
                                    format!("Link {} of {count}: {name}. Try next", link + 1),
                                )
                                .on_click(cx.listener(
                                    move |screen, _, window, cx| {
                                        if let Some(old) = screen.watching.take() {
                                            old.log_result(cx);
                                            old.player.update(cx, |player, cx| {
                                                player.close(window, cx);
                                            });
                                            let next = (link + 1) % count;
                                            screen.watch(old.title, old.links, next, window, cx);
                                        }
                                    },
                                )),
                            )
                        }),
                )
                .child(
                    div()
                        .absolute()
                        .bottom_0()
                        .left_0()
                        .right_0()
                        .px(px(BAR_MARGIN))
                        .pb_3()
                        .bg(rgba(0x000000a0))
                        .child(
                            div()
                                .id("seek")
                                .w_full()
                                .py_3()
                                .cursor_pointer()
                                .on_mouse_down(MouseButton::Left, {
                                    let player = player.clone();
                                    move |event: &MouseDownEvent, _, cx| {
                                        let x = f32::from(event.position.x) - BAR_MARGIN;
                                        let part = f64::from((x / width).clamp(0., 1.));
                                        player.update(cx, |player, _| {
                                            player.seek_to(part * duration);
                                        });
                                    }
                                })
                                .child(
                                    div()
                                        .w_full()
                                        .h(px(6.))
                                        .rounded_full()
                                        .bg(rgb(0x55555f))
                                        .child(
                                            div()
                                                .h_full()
                                                .w(px(width * part))
                                                .rounded_full()
                                                .bg(rgb(0xe50914)),
                                        ),
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_3()
                                .child(button("pause", toggle).on_click(move |_, _, cx| {
                                    player.read(cx).toggle_pause();
                                }))
                                .child(
                                    button("full", "Fullscreen")
                                        .on_click(|_, window, _| window.toggle_fullscreen()),
                                )
                                .child(format!("{} / {}", time(position), time(duration)))
                                .child(div().text_color(rgb(0xbbbbc4)).child(if failed {
                                    "This link doesn't work. Try the next one."
                                } else {
                                    "Space pauses, arrows skip 10 seconds, F fullscreen, A Anime4K"
                                })),
                        ),
                )
            })
            .into_any_element()
    }

    fn pages_screen(&self, cx: &Context<Self>) -> AnyElement {
        let index = self.page_shown;
        let picture = self.pages.get(index);
        let image = picture.and_then(|picture| self.pictures.get(&picture.url)?.clone());
        div()
            .size_full()
            .p_3()
            .flex()
            .flex_col()
            .gap_3()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .child(self.back_button(cx))
                    .child(button("earlier", "Previous").on_click(cx.listener(
                        move |screen, _, window, cx| {
                            screen.show_page(index.saturating_sub(1), window, cx);
                        },
                    )))
                    .child(button("later", "Next").on_click(cx.listener(
                        move |screen, _, window, cx| screen.show_page(index + 1, window, cx),
                    )))
                    .child(format!("Page {} of {}", index + 1, self.pages.len())),
            )
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .map(|area| match image {
                        Some(image) => {
                            area.child(img(image).size_full().object_fit(ObjectFit::Contain))
                        }
                        None => area.child("Loading this page…"),
                    }),
            )
            .into_any_element()
    }

    fn back_button(&self, cx: &Context<Self>) -> Stateful<Div> {
        button("back", "Back")
            .on_click(cx.listener(|screen, _: &ClickEvent, window, cx| screen.back(window, cx)))
    }

    /// What is going on, or what went wrong.
    fn notice(&self, cx: &Context<Self>) -> Div {
        div()
            .flex_none()
            .children(self.busy.clone().map(|busy| div().px_3().child(busy)))
            .children(self.message.clone().map(|message| {
                div()
                    .px_3()
                    .line_clamp(6)
                    .text_color(rgb(0xff8080))
                    .child(message)
            }))
            .when(cfg!(windows) && self.check.is_some(), |notice| {
                notice.child(div().flex().px_3().py_2().child(
                    button("check", "Open the site").on_click(
                        cx.listener(|screen, _, window, cx| screen.pass_check(window, cx)),
                    ),
                ))
            })
    }

    /// For the test build on GitHub: quit once the video really plays.
    fn check_walk(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(started) = self.walk else { return };
        let Some(watching) = &self.watching else {
            return;
        };
        let status = watching.player.read(cx).status();
        if let Phase::Failed(reason) = &status.phase {
            eprintln!("walk: the video failed: {reason}");
            // The website can be too busy for one file.
            let next = watching.link + 1;
            if next >= watching.links.len().min(4) {
                std::process::exit(1);
            }
            cx.defer_in(window, move |screen, window, cx| {
                let Some(watching) = &screen.watching else {
                    return;
                };
                // Another frame may have done it already.
                if watching.link + 1 == next {
                    let (title, links) = (watching.title.clone(), watching.links.clone());
                    screen.watch(title, links, next, window, cx);
                }
            });
            return;
        }
        if status.position > 3. {
            eprintln!(
                "walk: playing after {:.0}s",
                started.elapsed().as_secs_f64()
            );
            self.walk = None;
            cx.quit();
        }
    }
}

impl Render for Screen {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.check_walk(window, cx);
        let content = match self.place {
            Place::Browse => self.browse_screen(window, cx),
            Place::AddSources => self.add_screen(window, cx),
            Place::Title => self.title_screen(cx),
            Place::Video => self.video_screen(window, cx),
            Place::Pages => self.pages_screen(cx),
        };
        div()
            .size_full()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::on_key))
            .on_drop(cx.listener(|screen, files: &ExternalPaths, window, cx| {
                screen.take(files.0.to_vec(), window, cx);
            }))
            .child(content)
    }
}

/// Whether every searched word is somewhere in the text.
fn matches(search: &str, text: &str) -> bool {
    let text = text.to_lowercase();
    search
        .to_lowercase()
        .split_whitespace()
        .all(|word| text.contains(word))
}

fn kind_of_address(address: &str) -> String {
    if address.contains("://") {
        sources::only_hosts(address)
    } else {
        let kind = address
            .rsplit_once('.')
            .map_or("no ending", |(_, kind)| kind);
        format!("a {kind} file on this PC")
    }
}

/// Keeps the numbers for the memory log.
fn count_picture(image: &RenderImage, added: bool) {
    let size = image.size(0);
    let bytes = u64::from(u32::from(size.width)) * u64::from(u32::from(size.height)) * 4;
    if added {
        watcher::PICTURES.fetch_add(1, Ordering::Relaxed);
        watcher::PICTURE_BYTES.fetch_add(bytes, Ordering::Relaxed);
    } else {
        watcher::PICTURES.fetch_sub(1, Ordering::Relaxed);
        watcher::PICTURE_BYTES.fetch_sub(bytes, Ordering::Relaxed);
    }
}

fn button(id: impl Into<gpui::ElementId>, label: impl Into<SharedString>) -> Stateful<Div> {
    div()
        .id(id)
        .flex_none()
        .px_3()
        .py_2()
        .rounded_md()
        .bg(rgb(0x2a2a35))
        .hover(|button| button.bg(rgb(0x3a3a47)))
        .cursor_pointer()
        .child(label.into())
}

fn time(seconds: f64) -> String {
    let seconds = seconds.max(0.) as u64;
    let (hours, minutes, seconds) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    if hours > 0 {
        format!("{hours}:{minutes:02}:{seconds:02}")
    } else {
        format!("{minutes}:{seconds:02}")
    }
}

#[cfg(test)]
mod tests {
    use super::matches;

    #[test]
    fn finds_sources_by_any_words() {
        assert!(matches("", "MangaDex Mihon all"));
        assert!(matches(" mihon  DEX", "MangaDex Mihon all"));
        assert!(!matches("dex aniyomi", "MangaDex Mihon all"));
    }
}
