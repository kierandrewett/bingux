//! The two small pictures the sidebar draws itself: the pill (`GripArtwork`, `TerminalSidebar.qml:1166-1186`) and the corner join
//! (`ShellCorner.qml`).
//!
//! Both are a few dozen pixels of rounded shapes with anti-aliased edges, so they are painted here with coverage sampling into the
//! surface's picture, with no UI root behind them: a root for each would cost more than the picture does.

use bingux_shell_host::{Caps, Content, Cursor, Damage, Frame, Input};
use std::cell::Cell;
use std::rc::Rc;
use std::time::Instant;

/// A colour as straight (not premultiplied) bytes.
pub type Rgba = [u8; 4];

/// The palette the pictures use (`Theme.qml`): the glass look with a blur behind it, and the flat look without.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Palette {
    /// `barBackground`.
    pub surface: Rgba,
    /// `panelOuterOutline`.
    pub outer: Rgba,
    /// `barDivider`.
    pub divider: Rgba,
    /// `muted`.
    pub muted: Rgba,
    /// `accent`.
    pub accent: Rgba,
}

impl Palette {
    /// The palette for a renderer: `flat` when there is no blur (`Theme.softwareRendering`).
    pub fn new(flat: bool, accent: [u8; 3]) -> Self {
        let accent = [accent[0], accent[1], accent[2], 255];
        let muted = [0xb0, 0xb0, 0xb0, 255];
        if flat {
            // `flatten(rgba(.106, .106, .106, .5), rgb(.086))` and the divider over it.
            let surface = [24, 24, 24, 255];
            Self {
                surface,
                outer: [0x0b, 0x0b, 0x0b, 255],
                divider: over([255, 255, 255, 32], surface),
                muted,
                accent,
            }
        } else {
            Self {
                surface: [27, 27, 27, 128],
                outer: [0, 0, 0, 128],
                divider: [255, 255, 255, 32],
                muted,
                accent,
            }
        }
    }
}

/// `top` over an opaque `bottom`.
fn over(top: Rgba, bottom: Rgba) -> Rgba {
    let alpha = f64::from(top[3]) / 255.0;
    let mix = |t: u8, b: u8| (f64::from(t) * alpha + f64::from(b) * (1.0 - alpha)).round() as u8;
    [
        mix(top[0], bottom[0]),
        mix(top[1], bottom[1]),
        mix(top[2], bottom[2]),
        255,
    ]
}

/// What the pill looks like (the numbers of `GripArtwork`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PillArt {
    /// Whether it lies along the top edge.
    pub horizontal: bool,
    /// Which side of the window the bar is on: the left edge puts it at 3 px from the left, the others from the right.
    pub left: bool,
    pub thickness: f64,
    pub length: f64,
    pub scale: f64,
    pub ink: Rgba,
    pub opacity: f64,
}

/// A corner join: the outside of a rounded desktop corner, filled and edged.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CornerArt {
    pub mirrored: bool,
    pub palette: Palette,
}

/// A picture the surface shows.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Art {
    Nothing,
    Pill(PillArt),
    Corner(CornerArt),
    /// A straight 1 px outline: the whole surface in one colour (`panelOuterOutline`).
    Line(Rgba),
}

/// A shared cell the plugin sets the picture in.
pub type Slot = Rc<Cell<Art>>;

/// A new slot with nothing in it.
pub fn slot() -> Slot {
    Rc::new(Cell::new(Art::Nothing))
}

const SAMPLES: u32 = 4;

/// Draws into `frame` at `scale`; `size` is the surface in logical pixels.
fn paint(frame: &mut Frame, art: Art, size: (f64, f64), scale: f64) {
    frame.rows_mut().fill(0);
    let (width, height) = (frame.width() as usize, frame.height() as usize);
    let rows = frame.rows_mut();
    match art {
        Art::Nothing => {}
        Art::Line(colour) => {
            let alpha = f64::from(colour[3]) / 255.0;
            for pixel in rows.as_chunks_mut::<4>().0 {
                for (channel, value) in colour.iter().take(3).enumerate() {
                    pixel[channel] = (f64::from(*value) * alpha).round() as u8;
                }
                pixel[3] = colour[3];
            }
        }
        Art::Pill(pill) => {
            let thickness = pill.thickness * pill.scale;
            let length = pill.length * pill.scale;
            // `x`, `y` of the rectangle before the scale, which turns about the middle of it.
            let (w, h) = if pill.horizontal {
                (pill.length, pill.thickness)
            } else {
                (pill.thickness, pill.length)
            };
            let x = if pill.horizontal {
                (size.0 - w) / 2.0
            } else if pill.left {
                3.0
            } else {
                size.0 - w - 3.0
            };
            let y = if pill.horizontal {
                3.0
            } else {
                (size.1 - h) / 2.0
            };
            let (cx, cy) = (x + w / 2.0, y + h / 2.0);
            let (w, h) = if pill.horizontal {
                (length, thickness)
            } else {
                (thickness, length)
            };
            let mut ink = pill.ink;
            ink[3] = (f64::from(ink[3]) * pill.opacity).round() as u8;
            let rect = (cx - w / 2.0, cy - h / 2.0, w, h);
            shape(
                rows,
                width,
                height,
                scale,
                |px, py| inside_round_rect(px, py, rect, thickness / 2.0),
                ink,
            );
        }
        Art::Corner(corner) => {
            let side = size.0;
            let mirrored = corner.mirrored;
            let palette = corner.palette;
            // The path is drawn for the left corner and turned about the middle for the right one.
            let flip = |x: f64| if mirrored { side - x } else { x };
            let outside = |px: f64, py: f64, inset: f64| {
                // Outside the quarter circle of radius `side - inset` centred at (side, side), inside the square.
                let x = flip(px);
                let radius = (side - inset).max(0.5);
                let (dx, dy) = (x - side, py - side);
                x >= 0.0
                    && py >= 0.0
                    && x <= side
                    && py <= side
                    && dx * dx + dy * dy >= radius * radius
            };
            shape(
                rows,
                width,
                height,
                scale,
                |px, py| outside(px, py, 1.0) && py >= 0.0,
                palette.surface,
            );
            let ring = |inset: f64| {
                move |px: f64, py: f64| {
                    let x = flip(px);
                    let radius = (side - inset).max(0.5);
                    let (dx, dy) = (x - side, py - side);
                    let d = (dx * dx + dy * dy).sqrt();
                    x >= 0.0
                        && py >= 0.0
                        && x <= side
                        && py <= side
                        && d >= radius - 0.5
                        && d <= radius + 0.5
                }
            };
            shape(rows, width, height, scale, ring(1.5), palette.outer);
            shape(rows, width, height, scale, ring(0.5), palette.divider);
        }
    }
}

fn inside_round_rect(px: f64, py: f64, rect: (f64, f64, f64, f64), radius: f64) -> bool {
    let (x, y, w, h) = rect;
    if px < x || py < y || px > x + w || py > y + h {
        return false;
    }
    let radius = radius.min(w / 2.0).min(h / 2.0);
    let dx = (radius - (px - x)).max(px - (x + w - radius)).max(0.0);
    let dy = (radius - (py - y)).max(py - (y + h - radius)).max(0.0);
    dx * dx + dy * dy <= radius * radius
}

/// Paints the shape `inside` says over what is in `rows`, `colour` straight, with `SAMPLES`² samples to a pixel.
fn shape(
    rows: &mut [u8],
    width: usize,
    height: usize,
    scale: f64,
    inside: impl Fn(f64, f64) -> bool,
    colour: Rgba,
) {
    let alpha = f64::from(colour[3]) / 255.0;
    for row in 0..height {
        for column in 0..width {
            let mut hits = 0;
            for sy in 0..SAMPLES {
                for sx in 0..SAMPLES {
                    let px = (column as f64 + (f64::from(sx) + 0.5) / f64::from(SAMPLES)) / scale;
                    let py = (row as f64 + (f64::from(sy) + 0.5) / f64::from(SAMPLES)) / scale;
                    if inside(px, py) {
                        hits += 1;
                    }
                }
            }
            if hits == 0 {
                continue;
            }
            let cover = f64::from(hits) / f64::from(SAMPLES * SAMPLES) * alpha;
            let at = (row * width + column) * 4;
            // Source over, premultiplied.
            let keep = 1.0 - cover;
            for (channel, value) in colour.iter().take(3).enumerate() {
                let new = f64::from(*value) / 255.0 * cover * 255.0;
                rows[at + channel] = (new + f64::from(rows[at + channel]) * keep)
                    .round()
                    .min(255.0) as u8;
            }
            rows[at + 3] = (cover * 255.0 + f64::from(rows[at + 3]) * keep)
                .round()
                .min(255.0) as u8;
        }
    }
}

/// A surface that shows what its slot holds, and takes no input.
pub struct ArtContent {
    slot: Slot,
    painted: Option<Art>,
    size: (f64, f64),
    scale: f64,
}

impl ArtContent {
    /// A content for `slot`.
    pub fn new(slot: Slot) -> Self {
        Self {
            slot,
            painted: None,
            size: (1.0, 1.0),
            scale: 1.0,
        }
    }
}

impl Content for ArtContent {
    fn resize(&mut self, width: f64, height: f64, scale: f64, _caps: &Caps) {
        self.size = (width, height);
        self.scale = scale;
        self.painted = None;
    }

    fn input(&mut self, _input: &Input) {}

    fn next_frame_due(&self) -> Option<Instant> {
        // The plugin asks for a repaint when it changes the slot.
        None
    }

    fn render(&mut self, frame: &mut Frame) -> Damage {
        let art = self.slot.get();
        if self.painted == Some(art) {
            return Damage::none();
        }
        paint(frame, art, self.size, self.scale);
        self.painted = Some(art);
        Damage::full(frame)
    }

    fn cursor(&self) -> Cursor {
        Cursor::Default
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pixel(frame: &Frame, x: u32, y: u32) -> [u8; 4] {
        let at = ((y * frame.width() + x) * 4) as usize;
        frame.rows()[at..at + 4].try_into().expect("four bytes")
    }

    fn pill(thickness: f64, length: f64) -> PillArt {
        PillArt {
            horizontal: false,
            left: false,
            thickness,
            length,
            scale: 1.0,
            ink: [0xb0, 0xb0, 0xb0, 255],
            opacity: 1.0,
        }
    }

    #[test]
    fn the_pill_is_a_rounded_bar_three_pixels_from_the_edge_and_centred() {
        let mut frame = Frame::new(24, 72);
        paint(&mut frame, Art::Pill(pill(3.0, 44.0)), (24.0, 72.0), 1.0);
        // Right edge: x from 24 - 3 - 3 = 18 to 21, y from 14 to 58.
        assert_eq!(pixel(&frame, 19, 36)[3], 255);
        assert_eq!(pixel(&frame, 17, 36)[3], 0);
        assert_eq!(pixel(&frame, 21, 36)[3], 0);
        assert_eq!(pixel(&frame, 19, 12)[3], 0);
        assert!(pixel(&frame, 18, 14)[3] < 255, "the end is rounded");
        assert!(pixel(&frame, 19, 36)[0] >= 0xaf);
    }

    #[test]
    fn the_pill_on_the_left_edge_is_against_the_left() {
        let mut frame = Frame::new(24, 72);
        let mut art = pill(3.0, 44.0);
        art.left = true;
        paint(&mut frame, Art::Pill(art), (24.0, 72.0), 1.0);
        assert_eq!(pixel(&frame, 4, 36)[3], 255);
        assert_eq!(pixel(&frame, 18, 36)[3], 0);
    }

    #[test]
    fn a_pill_pulses_by_its_scale_about_its_middle() {
        let mut big = Frame::new(24, 72);
        let mut art = pill(3.0, 44.0);
        art.scale = 1.18;
        paint(&mut big, Art::Pill(art), (24.0, 72.0), 1.0);
        assert!(pixel(&big, 19, 11)[3] > 0, "longer");
        assert!(pixel(&big, 18, 36)[3] > 0, "and thicker");
    }

    #[test]
    fn an_opacity_scales_the_alpha() {
        let mut frame = Frame::new(24, 72);
        let mut art = pill(3.0, 44.0);
        art.opacity = 0.5;
        paint(&mut frame, Art::Pill(art), (24.0, 72.0), 1.0);
        assert_eq!(pixel(&frame, 19, 36)[3], 128);
    }

    #[test]
    fn the_corner_fills_the_outside_of_the_arc_and_edges_it() {
        let palette = Palette::new(true, [0x62, 0x9f, 0xea]);
        let mut frame = Frame::new(37, 37);
        let art = CornerArt {
            mirrored: false,
            palette,
        };
        paint(&mut frame, Art::Corner(art), (37.0, 37.0), 1.0);
        // The top left is outside the circle: the surface colour. The bottom right, the desktop, is clear.
        assert_eq!(pixel(&frame, 2, 2), [24, 24, 24, 255]);
        assert_eq!(pixel(&frame, 34, 34)[3], 0);
        // Along the diagonal the arc has its two edges.
        let edge: Vec<[u8; 4]> = (0..37).map(|i| pixel(&frame, i, i)).collect();
        assert!(
            edge.iter().any(|p| p[3] > 0 && *p != [24, 24, 24, 255]),
            "the edges differ from the fill"
        );
    }

    #[test]
    fn a_mirrored_corner_is_the_left_one_turned_about_its_middle() {
        let palette = Palette::new(true, [0, 0, 0]);
        let (mut left, mut right) = (Frame::new(37, 37), Frame::new(37, 37));
        paint(
            &mut left,
            Art::Corner(CornerArt {
                mirrored: false,
                palette,
            }),
            (37.0, 37.0),
            1.0,
        );
        paint(
            &mut right,
            Art::Corner(CornerArt {
                mirrored: true,
                palette,
            }),
            (37.0, 37.0),
            1.0,
        );
        assert_eq!(pixel(&left, 2, 2), pixel(&right, 34, 2));
        assert_eq!(pixel(&left, 34, 34)[3], pixel(&right, 2, 34)[3]);
    }

    #[test]
    fn the_glass_palette_is_translucent_and_the_flat_one_is_opaque() {
        assert_eq!(Palette::new(false, [0; 3]).surface[3], 128);
        assert_eq!(Palette::new(true, [0; 3]).surface[3], 255);
    }

    #[test]
    fn a_picture_is_drawn_again_only_when_its_slot_changed() {
        let slot = slot();
        let mut content = ArtContent::new(Rc::clone(&slot));
        content.resize(24.0, 72.0, 1.0, &Caps::default());
        let mut frame = Frame::new(24, 72);
        slot.set(Art::Pill(pill(3.0, 44.0)));
        assert!(!content.render(&mut frame).is_empty());
        assert!(content.render(&mut frame).is_empty());
        slot.set(Art::Pill(pill(4.0, 48.0)));
        assert!(!content.render(&mut frame).is_empty());
    }
}
