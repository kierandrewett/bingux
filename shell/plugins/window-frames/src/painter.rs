//! Drawing the parts of a frame with bingux-ui, and keeping the pictures.
//!
//! One [`EmbedRoot`] draws every picture of the plugin: the root's content is the [`FramePart`] the painter last asked for, its
//! size is the part's, and what it renders is copied into a [`Picture`]. A picture is kept for the part it shows, its size and the
//! scale, so every window that shows the same fill, button or title shares one. A resize, a hover that was seen before, a window
//! that opens with a title another one has: none paints. What is painted is counted ([`Stats`]) so that a test can hold the
//! plugin to that.
//!
//! The painter holds no look of its own: what a part looks like is [`FramePart::element`]'s, and the colour scheme and accent are
//! the desktop's ([`Appearance`]).

use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::time::{Duration, Instant};

use bingux_ui::embed::{Appearance, EmbedRoot, Shared};
use bingux_ui::shell::{FrameButton, FrameButtonState, FrameMetrics, FramePart};

/// How many pictures are kept before the cache is emptied and starts again: titles come and go for as long as the session runs.
const KEPT: usize = 512;

/// How long a part with an icon is given to arrive before it is drawn the first time: the icon is rasterised on a worker.
const ICON_WAIT: Duration = Duration::from_millis(250);

/// What the painter draws once when the plugin loads, as a title: the letters, digits and marks of a window's title.
const TITLE_WARMUP: &str = "Terminal: ~/dev/project_1 - The quick brown fox jumps over the lazy dog (0123456789) [A-Z] \"#$%&'*+,.;<=>?@\\^`{|}!";

/// The output scales the painter is warmed at: the ones desktops use. A window on another scale draws its first pictures cold, once.
pub const WARM_SCALES: [f64; 4] = [1.0, 1.25, 1.5, 2.0];

/// A drawn part: premultiplied RGBA8 rows, packed, top left first: what the tree's `buffer` nodes take.
#[derive(Debug, PartialEq, Eq)]
pub struct Picture {
    pub width: u32,
    pub height: u32,
    pub rows: Vec<u8>,
}

/// What the painter has done: how many pictures it drew and how many it found drawn.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Stats {
    pub painted: usize,
    pub reused: usize,
}

/// What a picture shows: the part, its logical size and the scale.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Key {
    part: FramePart,
    size: (u32, u32),
    scale: u64,
}

impl Key {
    /// The key of `part` at `size` logical pixels and `scale`.
    pub fn of(part: &FramePart, size: (f32, f32), scale: f64) -> Self {
        Self {
            part: part.clone(),
            size: (size.0.to_bits(), size.1.to_bits()),
            scale: scale.to_bits(),
        }
    }
}

/// The part the root shows.
#[derive(Clone, Debug, PartialEq)]
struct Job {
    part: FramePart,
}

/// The root, and the buffer it draws into.
struct Sheet {
    root: EmbedRoot,
    pixels: Vec<u8>,
    size: (f32, f32),
    scale: f64,
}

pub struct Painter {
    job: Shared<Job>,
    sheet: Option<Sheet>,
    appearance: Appearance,
    cache: HashMap<Key, Rc<Picture>>,
    /// The icons that have been drawn once since the appearance last changed: the first drawing of each waits for the icon.
    waited: HashSet<(FrameButton, bool)>,
    stats: Stats,
}

impl Painter {
    /// A painter for `appearance`. The root is made when the first picture is asked for.
    pub fn new(appearance: Appearance) -> Self {
        Self {
            job: Shared::new(Job {
                part: FramePart::Fill,
            }),
            sheet: None,
            appearance,
            cache: HashMap::new(),
            waited: HashSet::new(),
            stats: Stats::default(),
        }
    }

    /// What the painter has drawn and reused so far.
    pub fn stats(&self) -> Stats {
        self.stats
    }

    /// The appearance pictures are drawn with.
    pub fn appearance(&self) -> &Appearance {
        &self.appearance
    }

    /// Draws with `appearance` from now on. Every kept picture was drawn with the old one, so they are dropped; false when it is
    /// the appearance the painter already has.
    pub fn set_appearance(&mut self, appearance: Appearance) -> bool {
        if appearance == self.appearance {
            return false;
        }
        if let Some(sheet) = &mut self.sheet {
            sheet.root.set_appearance(appearance.clone());
        }
        self.appearance = appearance;
        self.cache.clear();
        self.waited.clear();
        true
    }

    /// Makes the root and draws one of every kind of part once at each of [`WARM_SCALES`] (the fill, a title in both inks, each window
    /// button), so that the first window does not wait for the root, the fonts, the text engine, the icons or the glyphs of a scale: a
    /// window's first frame draws only what is new to it, from a warm root.
    pub fn warm(&mut self, metrics: &FrameMetrics) {
        for scale in WARM_SCALES {
            self.warm_at(metrics, scale);
        }
    }

    fn warm_at(&mut self, metrics: &FrameMetrics, scale: f64) {
        let side = (metrics.target, metrics.target);
        for button in FrameButton::ALL {
            for maximised in [false, true] {
                if maximised && button != FrameButton::Maximise {
                    continue;
                }
                self.picture(
                    &FramePart::Button {
                        button,
                        maximised,
                        active: true,
                        state: FrameButtonState::Rest,
                    },
                    side,
                    scale,
                );
            }
        }
        self.picture(&FramePart::Fill, (1.0, metrics.height()), scale);
        // The letters, digits and marks of an ordinary title, so that no window's first title is the first to shape letters, and the
        // measure a title is placed by is warm too.
        let text = TITLE_WARMUP;
        let width = metrics.title_width(text).ceil();
        for active in [true, false] {
            self.picture(
                &FramePart::Title {
                    text: text.to_owned(),
                    active,
                },
                (width, metrics.bar),
                scale,
            );
        }
    }

    /// The picture of `part` at `size` logical pixels and `scale`: the one kept for it, or one drawn now.
    pub fn picture(&mut self, part: &FramePart, size: (f32, f32), scale: f64) -> Rc<Picture> {
        let key = Key::of(part, size, scale);
        if let Some(kept) = self.cache.get(&key) {
            self.stats.reused += 1;
            return Rc::clone(kept);
        }
        let picture = Rc::new(self.draw(part, size, scale));
        self.stats.painted += 1;
        if self.cache.len() >= KEPT {
            self.cache.clear();
        }
        self.cache.insert(key, Rc::clone(&picture));
        picture
    }

    fn draw(&mut self, part: &FramePart, size: (f32, f32), scale: f64) -> Picture {
        let sheet = self.sheet.get_or_insert_with(|| {
            let job = self.job.clone();
            let mut root = EmbedRoot::new(
                move || job.use_value().part.element(),
                size,
                scale,
                self.appearance.clone(),
            );
            root.set_clear_color([0, 0, 0, 0]);
            root.set_waker(|| {});
            Sheet {
                pixels: vec![0; root.pixel_buffer_len()],
                root,
                size,
                scale,
            }
        });
        if sheet.size != size {
            sheet.root.resize(size);
            sheet.size = size;
        }
        if sheet.scale.to_bits() != scale.to_bits() {
            sheet.root.set_scale(scale);
            sheet.scale = scale;
        }
        let len = sheet.root.pixel_buffer_len();
        if sheet.pixels.len() != len {
            sheet.pixels = vec![0; len];
        }
        self.job.set(Job { part: part.clone() });
        sheet.root.tick(Instant::now());
        let waits = match part {
            FramePart::Button {
                button, maximised, ..
            } => self.waited.insert((*button, *maximised)),
            _ => false,
        };
        if waits {
            sheet.root.settle(ICON_WAIT);
        }
        // The first render draws the new part; the second finds nothing left to draw once the root is at rest.
        for _ in 0..2 {
            sheet.root.render(&mut sheet.pixels);
            sheet.root.tick(Instant::now());
        }
        let (width, height) = sheet.root.pixel_size();
        Picture {
            width,
            height,
            rows: sheet.pixels.clone(),
        }
    }
}
