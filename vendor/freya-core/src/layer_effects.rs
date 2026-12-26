//! What the cut-outs, the desaturation and the silhouette shadow of an element are drawn with.
//!
//! The render pipeline draws what is inside such an element in a layer of its own and composes the layer with these. Whatever draws
//! the same effects somewhere else (`freya-components`' baked pictures, made once on a worker and drawn as one image) takes them
//! from here too, so the two cannot differ.

use freya_engine::prelude::{
    BlendMode, Canvas, Paint, SkColor4f, SkRRect, SkRect, color_filters, image_filters,
};

use crate::data::{CutOut, SilhouetteShadow};

/// How far what is inside an element is desaturated, given the `amounts` of the element and of every ancestor that desaturates what
/// is inside it: `0.0` leaves the colours as they are and `1.0` makes them grey.
pub fn combined_desaturation(amounts: impl IntoIterator<Item = f32>) -> f32 {
    1.0 - amounts.into_iter().fold(1.0_f32, |kept, amount| {
        kept * (1.0 - amount.clamp(0.0, 1.0))
    })
}

impl SilhouetteShadow {
    /// How far the shadow reaches past the shape that casts it, along each axis, in device pixels at `scale_factor`: three sigma of
    /// the blur and the offset.
    pub fn outset(&self, scale_factor: f32) -> (f32, f32) {
        let sigma = self.sigma * scale_factor;
        (
            sigma * 3.0 + (self.x * scale_factor).abs(),
            sigma * 3.0 + (self.y * scale_factor).abs(),
        )
    }
}

/// The layer an element's effects are drawn in: the paint it is composed with, and how far it reaches past the element's box along
/// each axis (the room a shadow needs), in device pixels.
pub struct EffectLayer {
    pub paint: Paint,
    pub outset: (f32, f32),
}

impl EffectLayer {
    /// The layer for `desaturation` (see [`combined_desaturation`]) and `shadow`, at `scale_factor`.
    pub fn new(desaturation: f32, shadow: Option<SilhouetteShadow>, scale_factor: f32) -> Self {
        let mut paint = Paint::default();
        let mut outset = (0.0, 0.0);
        if desaturation > 0.0 {
            // The same Rec. 601 mix as `ImageData::saturation`, from `1 - amount` of the colour to none of it.
            let s = 1.0 - desaturation;
            let (r, g, b) = (0.299_f32, 0.587_f32, 0.114_f32);
            #[rustfmt::skip]
            let matrix = [
                r + (1.0 - r) * s, g - g * s,         b - b * s,         0.0, 0.0,
                r - r * s,         g + (1.0 - g) * s, b - b * s,         0.0, 0.0,
                r - r * s,         g - g * s,         b + (1.0 - b) * s, 0.0, 0.0,
                0.0,               0.0,               0.0,               1.0, 0.0,
            ];
            paint.set_color_filter(color_filters::matrix_row_major(&matrix, None));
        }
        if let Some(shadow) = shadow {
            let sigma = shadow.sigma * scale_factor;
            let offset = (shadow.x * scale_factor, shadow.y * scale_factor);
            let colour = SkColor4f::from(shadow.colour);
            let sharp = shadow.sharp.clamp(0.0, 1.0);
            // The shadow is `sharp` of the unblurred shape and the rest of the blurred one, each drawn as a shadow of its own
            // (coloured by its share) and the shape itself over both. They are composed over each other, which is the sum less the
            // product of the two alphas: under 0.03 of full strength at an edge for the dock's shadow, and far cheaper than adding
            // them with an arithmetic filter.
            let share = |share: f32| SkColor4f::new(colour.r, colour.g, colour.b, colour.a * share);
            let mut layers = vec![image_filters::drop_shadow_only(
                offset,
                (sigma, sigma),
                share(1.0 - sharp),
                None,
                None,
                None,
            )];
            if sharp > 0.0 {
                layers.push(image_filters::drop_shadow_only(
                    offset,
                    (0.0, 0.0),
                    share(sharp),
                    None,
                    None,
                    None,
                ));
            }
            layers.push(None);
            paint.set_image_filter(image_filters::merge(layers, None));
            outset = shadow.outset(scale_factor);
        }
        Self { paint, outset }
    }
}

/// Takes `cut` out of what `canvas` holds, so what is behind shows through. `origin` is the top left corner of the element the
/// cut-out belongs to, in device pixels.
pub fn draw_cut_out(canvas: &Canvas, cut: &CutOut, origin: (f32, f32), scale_factor: f32) {
    let rect = SkRect::from_xywh(
        origin.0 + cut.x * scale_factor,
        origin.1 + cut.y * scale_factor,
        cut.width * scale_factor,
        cut.height * scale_factor,
    );
    let radius = cut.radius * scale_factor;
    let mut paint = Paint::default();
    paint.set_anti_alias(true);
    paint.set_blend_mode(BlendMode::DstOut);
    paint.set_color4f(SkColor4f::new(0.0, 0.0, 0.0, cut.strength.min(1.0)), None);
    canvas.draw_rrect(SkRRect::new_rect_xy(rect, radius, radius), &paint);
}
