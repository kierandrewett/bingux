//! The wallpaper's surfaces on the host: one tile content per piece of an output's layer, all sharing the output's [`Stage`].
//!
//! A layer is a cover surface of the host: a frame that clips, a layer node that the motion is played on, and a buffer node per
//! tile (one, unless the picture passes Gnoblin's limits on a buffer). Each tile content copies its piece out of the decoded
//! picture into the host's frame, and only when the picture of its layer changed. The fades and the zoom are not drawn: the
//! stage's ops become timed writes on the layer node, which the compositor plays.

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Instant;

use std::collections::BTreeSet;

use bingux_shell_host::ready::Ready;
use bingux_shell_host::{
    Attach, Caps, Content, Curve, Damage, Frame, Handle, Input, Motion, Rect, Waker, Zoom,
};

use crate::stage::{Nodes, Op, Settings, Stage, Ticket};

/// Where a picture is decoded: off the plugin's thread, with the answer given back to [`Stage::decoded`].
pub trait Backend {
    /// Decodes `path` covering `ticket.pixels`, and delivers the result for `ticket`.
    fn decode(&self, ticket: Ticket, path: PathBuf);
}

/// What the session manager has been told of the wallpaper of one output.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Told {
    /// Nothing.
    Nothing,
    /// That the surface exists.
    Declared,
    /// That it shows its content. Never taken back while the output is there: a change of picture is not a surface going away.
    Mapped,
}

/// The report of one output's wallpaper to the session manager, withdrawn when the output goes.
struct Reporting {
    ready: Ready,
    connector: String,
    told: Told,
}

impl Reporting {
    fn update(&mut self, settled: bool) {
        let next = match (self.told, settled) {
            (Told::Mapped, _) | (_, true) => Told::Mapped,
            _ => Told::Declared,
        };
        if next != self.told {
            self.told = next;
            self.ready
                .surface(&self.connector, ROLE, next == Told::Mapped);
        }
    }
}

impl Drop for Reporting {
    fn drop(&mut self) {
        if self.told != Told::Nothing {
            self.ready.withdraw(&self.connector, ROLE);
        }
    }
}

/// The role the session manager knows the wallpaper by.
pub const ROLE: &str = "wallpaper";

/// What an output's layers and tiles share.
pub struct Shared {
    /// The two layers.
    pub stage: Stage,
    handle: Option<Handle>,
    waker: Option<Waker>,
    backend: Rc<dyn Backend>,
    /// What the environment says about motion; the compositor's own setting is added when a tile is sized.
    base: Settings,
    /// The output's size in logical pixels.
    size: (f64, f64),
    /// The host's last time.
    now: Instant,
    /// Where the session manager is told how the output is getting on, when there is one to tell and the compositor names the
    /// output.
    ready: Option<Ready>,
    reporting: Option<Reporting>,
    /// The tiles of each layer, by their place (whole logical pixels).
    tiles: [BTreeSet<(i64, i64)>; 2],
    /// Which tiles of each layer have drawn which version of its picture.
    drawn: [(u64, BTreeSet<(i64, i64)>); 2],
}

/// The shared state of one output.
pub type Output = Rc<RefCell<Shared>>;

impl Shared {
    /// The state of an output of `size` logical pixels.
    pub fn new(
        output: bingux_shell_host::Nid,
        size: (f64, f64),
        base: Settings,
        backend: Rc<dyn Backend>,
        ready: Option<Ready>,
    ) -> Self {
        let mut stage = Stage::new(output, base);
        stage.set_gated(true);
        Self {
            stage,
            handle: None,
            waker: None,
            backend,
            base,
            size,
            now: Instant::now(),
            ready,
            reporting: None,
            tiles: [BTreeSet::new(), BTreeSet::new()],
            drawn: [(0, BTreeSet::new()), (0, BTreeSet::new())],
        }
    }

    /// Does what the stage asked for since the last call.
    pub fn apply(&mut self) {
        for op in self.stage.take_ops() {
            match op {
                Op::Decode(ticket, path) => self.backend.decode(ticket, path),
                op => {
                    let Some(handle) = &self.handle else {
                        continue;
                    };
                    match op {
                        Op::Raise(node) => handle.raise(node),
                        Op::Opacity(node, value) => handle.set_number(node, "opacity", value),
                        Op::Scale(node, value) => handle.set_scale(node, value),
                        Op::Fade(node, seconds) => handle.animate(
                            node,
                            Motion {
                                property: "opacity",
                                to: 1.0,
                                seconds,
                                delay: 0.0,
                                curve: Curve::OutCubic,
                            },
                        ),
                        Op::Zoom(node, from, seconds) => handle.zoom(
                            node,
                            Zoom {
                                from,
                                to: 1.0,
                                seconds,
                                delay: 0.0,
                                curve: Curve::OutCubic,
                            },
                        ),
                        Op::Decode(..) => {}
                    }
                }
            }
        }
        let settled = self.stage.settled();
        if let Some(reporting) = &mut self.reporting {
            reporting.update(settled);
        }
    }

    /// Asks the shell for a turn, so the contents see what changed.
    pub fn wake(&self) {
        if let Some(waker) = &self.waker {
            waker.wake();
        }
    }

    /// A tile of `layer` was made on this output.
    pub fn attach(&mut self, layer: usize, attach: &Attach) {
        self.handle = Some(attach.handle.clone());
        self.size = (attach.output.width, attach.output.height);
        if self.reporting.is_none()
            && !attach.output.connector.is_empty()
            && let Some(ready) = &self.ready
        {
            self.reporting = Some(Reporting {
                ready: ready.clone(),
                connector: attach.output.connector.clone(),
                told: Told::Nothing,
            });
        }
        self.tiles[layer].insert(tile_key(attach.tile));
        self.stage.set_nodes(
            layer,
            Nodes {
                layer: attach.node,
                frame: attach.stack,
            },
        );
        self.apply();
    }

    /// A tile of `layer` drew `version` of the picture, and the host writes it right after. When every tile has, the layer's reveal
    /// may start.
    fn tile_drawn(&mut self, layer: usize, tile: (i64, i64), version: u64) {
        let (seen, drawn) = &mut self.drawn[layer];
        if *seen != version {
            *seen = version;
            drawn.clear();
        }
        drawn.insert(tile);
        if self.tiles[layer].is_subset(drawn) {
            self.stage.painted(layer, version, self.now);
            self.apply();
        }
    }

    /// The pixels of the output at `scale`: what every picture is decoded at.
    fn pixels(&self, scale: f64) -> (u32, u32) {
        let side = |logical: f64| (logical * scale).ceil().max(1.0) as u32;
        (side(self.size.0), side(self.size.1))
    }

    /// The motion setting is the environment's, the compositor's, and the renderer's: without programs it is the software
    /// renderer, which the QML treats as reduced motion too.
    fn sized(&mut self, scale: f64, caps: &Caps) {
        let reduced = self.base.reduced || caps.reduced_motion || !caps.program;
        self.stage.set_settings(Settings {
            reduced,
            ..self.base
        });
        let pixels = self.pixels(scale);
        self.stage.set_pixels(pixels, self.now);
        self.apply();
    }
}

/// One tile of one layer of an output.
pub struct TileContent {
    shared: Output,
    layer: usize,
    /// Its piece of the output, in the output's logical pixels.
    tile: Rect,
    scale: f64,
    /// What was last drawn: the picture's version and the frame's size.
    drawn: Option<(u64, (u32, u32))>,
    /// The size of the frame the host last gave this content, to tell a frame it has just made (all zero) from one it drew in.
    frame_size: Option<(u32, u32)>,
    /// Whether the frame may hold anything but zeros.
    dirty: bool,
}

impl TileContent {
    /// The content of the tile `attach` describes, on `layer` of the output `shared`.
    pub fn new(shared: Output, layer: usize, attach: &Attach) -> Self {
        shared.borrow_mut().attach(layer, attach);
        Self {
            shared,
            layer,
            tile: attach.tile,
            scale: attach.output.scale,
            drawn: None,
            frame_size: None,
            dirty: false,
        }
    }
}

impl Content for TileContent {
    fn resize(&mut self, width: f64, height: f64, scale: f64, caps: &Caps) {
        self.tile.width = width;
        self.tile.height = height;
        self.scale = scale;
        self.drawn = None;
        self.shared.borrow_mut().sized(scale, caps);
    }

    fn input(&mut self, _input: &Input) {}

    fn tick(&mut self, now: Instant) {
        let mut shared = self.shared.borrow_mut();
        shared.now = now;
        shared.stage.advance(now);
        shared.apply();
    }

    fn next_frame_due(&self) -> Option<Instant> {
        self.shared.borrow().stage.next_due()
    }

    fn render(&mut self, frame: &mut Frame) -> Damage {
        let version = self.shared.borrow().stage.layer(self.layer).version;
        let key = (version, (frame.width(), frame.height()));
        if self.drawn == Some(key) {
            return Damage::none();
        }
        self.drawn = Some(key);
        let damage = self.draw(frame);
        self.shared
            .borrow_mut()
            .tile_drawn(self.layer, tile_key(self.tile), version);
        damage
    }

    fn set_waker(&mut self, waker: Waker) {
        self.shared.borrow_mut().waker = Some(waker);
    }
}

/// A tile's place, as a key.
fn tile_key(tile: Rect) -> (i64, i64) {
    (tile.x.round() as i64, tile.y.round() as i64)
}

impl TileContent {
    /// Copies this tile's piece of the layer's picture into `frame`. A frame the host just made is all zero and stays so when the
    /// layer has no picture: the layer that is not showing has one of the output's size for as long as the output lives, and
    /// clearing it would make every page of it resident for nothing.
    fn draw(&mut self, frame: &mut Frame) -> Damage {
        let fresh = self.frame_size != Some((frame.width(), frame.height()));
        self.frame_size = Some((frame.width(), frame.height()));
        if fresh {
            self.dirty = false;
        }
        let shared = self.shared.borrow();
        let layer = shared.stage.layer(self.layer);
        let (frame_width, frame_height) = (frame.width() as usize, frame.height() as usize);
        let rows = frame.rows_mut();
        if self.dirty || layer.picture.is_some() {
            rows.fill(0);
        }
        self.dirty = layer.picture.is_some();
        if let Some(picture) = &layer.picture {
            let left = (self.tile.x * self.scale).round().max(0.0) as usize;
            let top = (self.tile.y * self.scale).round().max(0.0) as usize;
            let (width, height) = (picture.width as usize, picture.height as usize);
            if left < width && top < height {
                let columns = frame_width.min(width - left) * 4;
                for row in 0..frame_height.min(height - top) {
                    let from = ((top + row) * width + left) * 4;
                    let to = row * frame_width * 4;
                    rows[to..to + columns].copy_from_slice(&picture.rows[from..from + columns]);
                }
            }
        }
        Damage::full(frame)
    }
}
