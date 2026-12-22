//! The shell's spinner (`PreviewSpinner.qml`): a faint ring with a half arc in the full ink that turns once in 850 ms.
//!
//! [`desk_spinner`] is what the QML draws wherever something loads in a popup or a preview: a 2 px round-capped stroke on a circle
//! that sits 3 px inside its box, the ring at 20 % of the ink, and over it the half of the circle from 12 o'clock through 3 to 6
//! o'clock, the whole turning clockwise. Under reduced motion it stands still, with the arc on the right. It is not
//! [`spinner`](crate::controls::spinner), which is the apps' comet and ring.

use freya::prelude::*;

use crate::component::ComponentName;
use crate::motion::use_ambient_cycle;
use crate::style::*;
use crate::surface::use_tokens;

/// One turn (`RotationAnimation`'s `duration`), in milliseconds.
const TURN_MS: u64 = 850;
/// The stroke's width (`lineWidth`).
const STROKE: f32 = 2.0;
/// How far inside the box the ring's middle line runs: the radius is half the width less this.
const INSET: f32 = 3.0;
/// The ring's share of the ink (`globalAlpha`).
const RING_ALPHA: f32 = 0.2;
/// The box the QML gives it when nothing says otherwise (`implicitWidth`).
const SIZE: f32 = 28.0;

/// A spinner in a box of 28 px, in the muted ink.
pub fn desk_spinner() -> DeskSpinner {
    DeskSpinner {
        size: SIZE,
        ink: DeskPaint::Muted,
    }
}

/// See [`desk_spinner`].
#[derive(Clone, PartialEq)]
pub struct DeskSpinner {
    size: f32,
    ink: DeskPaint,
}

impl DeskSpinner {
    /// The side of its box in pixels: 16 in a compact message, 28 in one that stands for a panel.
    pub fn size(mut self, size: f32) -> Self {
        self.size = size;
        self
    }

    /// The colour of the ring and the arc (`colour`).
    pub fn ink(mut self, ink: DeskPaint) -> Self {
        self.ink = ink;
        self
    }
}

impl Component for DeskSpinner {
    fn render(&self) -> impl IntoElement {
        let tokens = use_tokens();
        let ink = self.ink.color(&tokens);
        let size = self.size;
        // The turn does not run under reduced motion (`running: ... && !Theme.reducedMotion`): the arc stays on the right.
        let angle = use_ambient_cycle(TURN_MS) * 360.0;
        painted(
            rect().width(Size::px(size)).height(Size::px(size)),
            move |context| draw_ring(context.canvas, size, ink, angle),
        )
        .component("DeskSpinner")
        .a11y_role(AccessibilityRole::ProgressIndicator)
    }
}

/// Draws the ring and the arc into a `size` box at the canvas origin, the arc turned `angle` degrees clockwise.
pub(super) fn draw_ring(
    canvas: &freya::engine::prelude::Canvas,
    size: f32,
    ink: Color,
    angle: f32,
) {
    use freya::engine::prelude::{
        Paint as Pen, PaintCap, PaintStyle, Point as SkPoint, Rect as SkRect,
    };
    let centre = SkPoint::new(size / 2.0, size / 2.0);
    let radius = size / 2.0 - INSET;
    let mut pen = Pen::default();
    pen.set_anti_alias(true);
    pen.set_style(PaintStyle::Stroke);
    pen.set_stroke_width(STROKE);
    pen.set_stroke_cap(PaintCap::Round);
    pen.set_color(colour_from_argb(
        (f32::from(ink.a()) * RING_ALPHA).round() as u8,
        ink.r(),
        ink.g(),
        ink.b(),
    ));
    canvas.draw_circle(centre, radius, &pen);
    pen.set_color(ink);
    canvas.save();
    canvas.rotate(angle, Some(centre));
    // Skia counts degrees clockwise from 3 o'clock, the QML's arc runs from -90 to +90.
    let oval = SkRect::from_xywh(
        centre.x - radius,
        centre.y - radius,
        radius * 2.0,
        radius * 2.0,
    );
    canvas.draw_arc(oval, -90.0, 180.0, false, &pen);
    canvas.restore();
}

#[cfg(test)]
mod tests {
    use freya::engine::prelude::raster_n32_premul;

    use super::*;

    /// The alpha near the middle of the ring `degrees` clockwise from the top, with the arc turned `turn` degrees, in a box of `size`.
    fn alpha(size: i32, turn: f32, degrees: f32) -> f32 {
        let mut surface = raster_n32_premul((size, size)).expect("a surface");
        // ui-lint: allow(test fixture: the probe surface is cleared to exact transparent pixels)
        surface.canvas().clear(Color::TRANSPARENT);
        // ui-lint: allow(test fixture: the probe ring is drawn in plain white so the alpha is read back)
        let white = Color::from_rgb(255, 255, 255);
        draw_ring(surface.canvas(), size as f32, white, turn);
        let info = surface.canvas().image_info();
        let row = info.min_row_bytes();
        let mut bytes = vec![0u8; info.compute_byte_size(row)];
        assert!(surface.canvas().read_pixels(&info, &mut bytes, row, (0, 0)));
        let radius = size as f32 / 2.0 - INSET;
        let (sin, cos) = degrees.to_radians().sin_cos();
        let (x, y) = (
            size as f32 / 2.0 + radius * sin,
            size as f32 / 2.0 - radius * cos,
        );
        // The strongest of the pixel there and its eight neighbours: on a slant the stroke covers part of a pixel, and the ring's own
        // alpha is what the pixel it fills whole shows. N32 is blue, green, red, alpha.
        let (x, y) = (x.round() as usize, y.round() as usize);
        (y - 1..=y + 1)
            .flat_map(|y| (x - 1..=x + 1).map(move |x| (x, y)))
            .map(|(x, y)| f32::from(bytes[y * row + x * 4 + 3]) / 255.0)
            .fold(0.0, f32::max)
    }

    #[test]
    fn the_ring_is_at_a_fifth_of_the_ink_and_the_right_half_is_full() {
        // The QML's 28 px spinner and the 16 px one a compact message holds, turned 0: the left half is the ring, the right half is the arc.
        for size in [28, 16] {
            for degrees in [225.0, 270.0, 315.0] {
                let ring = alpha(size, 0.0, degrees);
                assert!(
                    (ring - RING_ALPHA).abs() < 0.04,
                    "{size} px, {degrees} degrees: the ring is at 20 % ({ring})"
                );
            }
            for degrees in [45.0, 90.0, 135.0] {
                let arc = alpha(size, 0.0, degrees);
                assert!(
                    arc > 0.95,
                    "{size} px, {degrees} degrees: the arc is full ({arc})"
                );
            }
        }
    }

    #[test]
    fn the_arc_turns_clockwise_with_the_angle() {
        // A quarter turn clockwise takes the arc from the right half to the bottom half: 180 degrees (6 o'clock) is full, 0 is the ring.
        assert!(alpha(28, 90.0, 180.0) > 0.95, "the arc reaches 6 o'clock");
        assert!(
            alpha(28, 90.0, 110.0) > 0.95,
            "the arc's start has gone past 3 o'clock"
        );
        assert!(
            (alpha(28, 90.0, 0.0) - RING_ALPHA).abs() < 0.04,
            "12 o'clock is the ring"
        );
        assert!(
            (alpha(28, 90.0, 300.0) - RING_ALPHA).abs() < 0.04,
            "the left side is the ring"
        );
    }
}
