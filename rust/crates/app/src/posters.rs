//! Pictures that belong to one screen, and only while that screen needs them.
//!
//! This follows the memory rules in feature-list.md. A picture is read once, at
//! the size it is shown, and is freed as soon as its card is far enough away,
//! even when it is still loading at that moment.

use std::{collections::HashMap, ops::Range, path::PathBuf, sync::Arc};

use gpui::{AppContext, Context, RenderImage, Task, Window};

enum Poster {
    /// Dropping the task stops the load, or throws its result away.
    Loading {
        _task: Task<()>,
    },
    Ready(Arc<RenderImage>),
    Failed,
}

pub struct Posters {
    files: Vec<PathBuf>,
    /// In real pixels, so pictures stay sharp on scaled displays.
    size: [u32; 2],
    loaded: HashMap<usize, Poster>,
}

impl Posters {
    pub fn new(files: Vec<PathBuf>, size: [u32; 2]) -> Self {
        Self {
            files,
            size,
            loaded: HashMap::new(),
        }
    }

    pub fn len(&self) -> usize {
        self.files.len()
    }

    pub fn get(&self, index: usize) -> Option<Arc<RenderImage>> {
        match self.loaded.get(&index)? {
            Poster::Ready(image) => Some(image.clone()),
            Poster::Loading { .. } | Poster::Failed => None,
        }
    }

    /// Pictures in memory, and pictures still loading.
    pub fn counts(&self) -> (usize, usize) {
        let ready = self
            .loaded
            .values()
            .filter(|poster| matches!(poster, Poster::Ready(_)))
            .count();
        let loading = self
            .loaded
            .values()
            .filter(|poster| matches!(poster, Poster::Loading { .. }))
            .count();
        (ready, loading)
    }

    /// Loads the pictures in `range` and frees all others.
    pub fn keep(&mut self, range: Range<usize>, window: &mut Window, cx: &mut Context<Self>) {
        let away: Vec<_> = self
            .loaded
            .keys()
            .filter(|index| !range.contains(index))
            .copied()
            .collect();
        for index in away {
            if let Some(Poster::Ready(image)) = self.loaded.remove(&index) {
                cx.drop_image(image, Some(window));
            }
        }
        for index in range.start..range.end.min(self.files.len()) {
            if !self.loaded.contains_key(&index) {
                let task = self.load(index, cx);
                self.loaded.insert(index, Poster::Loading { _task: task });
            }
        }
    }

    fn load(&self, index: usize, cx: &mut Context<Self>) -> Task<()> {
        let file = self.files[index].clone();
        let [width, height] = self.size;
        let read = cx.background_spawn(async move {
            let picture = image::ImageReader::open(&file)?
                .with_guessed_format()?
                .decode()?
                .thumbnail_exact(width, height);
            let mut pixels = picture.into_rgba8();
            // GPUI wants blue first.
            for pixel in pixels.pixels_mut() {
                pixel.0.swap(0, 2);
            }
            image::ImageResult::Ok(RenderImage::new(smallvec::smallvec![image::Frame::new(
                pixels
            )]))
        });
        cx.spawn(async move |posters, cx| {
            let poster = match read.await {
                Ok(image) => Poster::Ready(Arc::new(image)),
                Err(error) => {
                    eprintln!("poster {index}: {error}");
                    Poster::Failed
                }
            };
            let _ = posters.update(cx, |posters, cx| {
                posters.loaded.insert(index, poster);
                cx.notify();
            });
        })
    }
}
