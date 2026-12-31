//! The speed test for task 7: a grid of 1,000 posters that scrolls by itself.

use std::{
    ops::Range,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use gpui::{
    Context, Entity, IntoElement, Render, UniformListScrollHandle, Window, div, img, point,
    prelude::*, px, rgb, uniform_list,
};

use crate::posters::Posters;

const COUNT: usize = 1000;
const CARD: [f32; 2] = [180., 270.];
const GAP: f32 = 16.;
const ROW: f32 = CARD[1] + GAP;
/// About one screen a second, like a quick flick of the wheel.
const PIXELS_PER_SECOND: f32 = 900.;
/// Rows are built at most this many screens ahead.
const SCREENS_AHEAD: usize = 2;
const WARM_UP: Duration = Duration::from_secs(3);

pub struct PosterTest {
    posters: Entity<Posters>,
    scroll: UniformListScrollHandle,
    length: Duration,
    launched: Instant,
    first_picture: Option<Duration>,
    all_pictures: Option<Duration>,
    started: Option<Instant>,
    last_frame: Option<Instant>,
    frames: Frames,
    peak_memory: usize,
    most_pictures: usize,
}

/// Counts screen refreshes that passed without a new picture.
#[derive(Default, Debug, PartialEq)]
struct Frames {
    shown: u32,
    missed: u32,
    longest: Duration,
}

impl Frames {
    fn record(&mut self, gap: Duration, refresh: Duration) {
        self.shown += 1;
        self.longest = self.longest.max(gap);
        let refreshes = (gap.as_secs_f64() / refresh.as_secs_f64()).round() as u32;
        self.missed += refreshes.saturating_sub(1);
    }

    fn missed_percent(&self) -> f64 {
        f64::from(self.missed) * 100. / f64::from((self.shown + self.missed).max(1))
    }
}

impl PosterTest {
    pub fn new(
        files: Vec<PathBuf>,
        length: Duration,
        launched: Instant,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let scale = window.scale_factor();
        let size = CARD.map(|side| (side * scale).round() as u32);
        let posters = cx.new(|_| Posters::new(files, size));
        cx.observe(&posters, |_, _, cx| cx.notify()).detach();
        eprintln!(
            "posters: window opened after {:.2}s",
            launched.elapsed().as_secs_f64()
        );
        Self {
            posters,
            scroll: UniformListScrollHandle::new(),
            length,
            launched,
            first_picture: None,
            all_pictures: None,
            started: None,
            last_frame: None,
            frames: Frames::default(),
            peak_memory: 0,
            most_pictures: 0,
        }
    }

    fn columns(window: &Window) -> usize {
        let width = f32::from(window.viewport_size().width) - GAP;
        ((width / (CARD[0] + GAP)) as usize).max(1)
    }

    fn on_frame(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let now = Instant::now();
        let (ready, loading) = self.posters.read(cx).counts();
        self.most_pictures = self.most_pictures.max(ready);
        if ready > 0 && self.first_picture.is_none() {
            self.first_picture = Some(self.launched.elapsed());
        }
        if ready > 0 && loading == 0 && self.all_pictures.is_none() {
            self.all_pictures = Some(self.launched.elapsed());
        }
        if self.launched.elapsed() < WARM_UP || self.all_pictures.is_none() {
            return;
        }
        let refresh = window
            .refresh_interval(cx)
            .unwrap_or(Duration::from_nanos(1_000_000_000 / 60));
        if let Some(last) = self.last_frame.replace(now) {
            self.frames.record(now - last, refresh);
        }
        if self.frames.shown.is_multiple_of(30) {
            let memory = memory_stats::memory_stats().map_or(0, |usage| usage.physical_mem);
            self.peak_memory = self.peak_memory.max(memory);
        }
        let started = *self.started.get_or_insert(now);
        if now - started >= self.length {
            self.report(refresh);
            cx.quit();
            return;
        }
        let state = self.scroll.0.borrow();
        let end = f32::from(state.base_handle.max_offset().y).max(1.);
        // Down to the end, back up, and down again.
        let travelled = (now - started).as_secs_f32() * PIXELS_PER_SECOND % (2. * end);
        let y = if travelled > end {
            2. * end - travelled
        } else {
            travelled
        };
        state.base_handle.set_offset(point(px(0.), px(-y)));
    }

    fn report(&self, refresh: Duration) {
        let seconds = |time: Option<Duration>| time.map_or(0., |time| time.as_secs_f64());
        eprintln!(
            "posters: first picture after {:.2}s, first screen full after {:.2}s",
            seconds(self.first_picture),
            seconds(self.all_pictures)
        );
        eprintln!(
            "posters: {} frames at {:.0} Hz, {} missed ({:.2}%), longest gap {:.0} ms",
            self.frames.shown,
            1. / refresh.as_secs_f64(),
            self.frames.missed,
            self.frames.missed_percent(),
            self.frames.longest.as_secs_f64() * 1000.
        );
        eprintln!(
            "posters: memory at most {} MB, at most {} of {COUNT} pictures loaded",
            self.peak_memory >> 20,
            self.most_pictures
        );
    }
}

fn visible_rows(scrolled: f32, height: f32) -> Range<usize> {
    let scrolled = scrolled.max(0.);
    (scrolled / ROW) as usize..((scrolled + height) / ROW).ceil() as usize
}

/// The posters to keep for these visible rows: `SCREENS_AHEAD` screens each way.
fn kept(rows: Range<usize>, columns: usize, count: usize) -> Range<usize> {
    let ahead = rows.len() * SCREENS_AHEAD;
    let first = rows.start.saturating_sub(ahead) * columns;
    let last = (rows.end + ahead) * columns;
    first.min(count)..last.min(count)
}

impl Render for PosterTest {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let view = cx.weak_entity();
        window.on_next_frame(move |window, cx| {
            let _ = view.update(cx, |view, cx| {
                view.on_frame(window, cx);
                cx.notify();
            });
        });

        let columns = Self::columns(window);
        let count = self.posters.read(cx).len();
        // Not inside the list: it also builds its first row alone, just to measure it.
        let rows = visible_rows(
            -f32::from(self.scroll.0.borrow().base_handle.offset().y),
            f32::from(window.viewport_size().height),
        );
        self.posters.update(cx, |posters, cx| {
            posters.keep(kept(rows, columns, count), window, cx);
        });
        let posters = self.posters.clone();
        let grid = uniform_list("posters", count.div_ceil(columns), move |rows, _, cx| {
            let posters = posters.read(cx);
            rows.map(|row| {
                let cards = row * columns..((row + 1) * columns).min(count);
                div()
                    .h(px(ROW))
                    .flex()
                    .gap(px(GAP))
                    .children(cards.map(|index| {
                        div()
                            .w(px(CARD[0]))
                            .h(px(CARD[1]))
                            .rounded(px(8.))
                            .overflow_hidden()
                            .bg(rgb(0x1a1a22))
                            .children(
                                posters
                                    .get(index)
                                    .map(|image| img(image).size_full().rounded(px(8.))),
                            )
                    }))
            })
            .collect::<Vec<_>>()
        })
        .track_scroll(&self.scroll)
        .size_full();
        div().size_full().p(px(GAP)).bg(rgb(0x0b0b0f)).child(grid)
    }
}

/// Makes 1,000 different posters of a usual download size, once.
pub fn make_posters(folder: &Path) -> std::io::Result<Vec<PathBuf>> {
    std::fs::create_dir_all(folder)?;
    let files: Vec<_> = (0..COUNT)
        .map(|index| folder.join(format!("{index}.jpg")))
        .collect();
    let missing: Vec<_> = files
        .iter()
        .enumerate()
        .filter(|(_, f)| !f.exists())
        .collect();
    if missing.is_empty() {
        return Ok(files);
    }
    eprintln!("posters: making {} test pictures, once", missing.len());
    let workers = std::thread::available_parallelism().map_or(4, usize::from);
    std::thread::scope(|scope| {
        let threads: Vec<_> = missing
            .chunks(missing.len().div_ceil(workers))
            .map(|chunk| {
                scope.spawn(move || {
                    chunk.iter().try_for_each(|(index, file)| {
                        poster(*index as u32)
                            .save(file)
                            .map_err(std::io::Error::other)
                    })
                })
            })
            .collect();
        threads.into_iter().try_for_each(|thread| {
            thread
                .join()
                .unwrap_or_else(|_| Err(std::io::Error::other("a thread stopped")))
        })
    })?;
    Ok(files)
}

/// Stripes and grain, so that it takes as long to read as a real poster.
fn poster(index: u32) -> image::RgbImage {
    let [red, green, blue] = [index * 37 % 200, index * 91 % 200, index * 53 % 200];
    let mut grain = index.wrapping_mul(2_654_435_761) | 1;
    image::RgbImage::from_fn(500, 750, |x, y| {
        grain ^= grain << 13;
        grain ^= grain >> 17;
        grain ^= grain << 5;
        let light = (x * (index % 7 + 1) / 8 + y / 6) % 64 + grain % 12;
        image::Rgb([red, green, blue].map(|channel| (channel + light).min(255) as u8))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_refreshes_without_a_new_frame() {
        let refresh = Duration::from_micros(16_667);
        let mut frames = Frames::default();
        for _ in 0..98 {
            frames.record(refresh, refresh);
        }
        // A little late is still the next refresh. Three times as long misses two.
        frames.record(Duration::from_millis(20), refresh);
        frames.record(Duration::from_millis(50), refresh);
        assert_eq!((frames.shown, frames.missed), (100, 2));
        assert!((frames.missed_percent() - 2. * 100. / 102.).abs() < 1e-9);
    }

    #[test]
    fn keeps_two_screens_each_way_and_stays_inside_the_list() {
        assert_eq!(visible_rows(0., 800.), 0..3);
        assert_eq!(visible_rows(ROW * 10. + 1., ROW * 2.), 10..13);
        assert_eq!(kept(10..13, 5, 1000), 20..95);
        assert_eq!(kept(0..3, 5, 1000), 0..45);
        assert_eq!(kept(197..200, 5, 998), 955..998);
    }
}
