use freya_engine::prelude::{
    BlendMode, Canvas, ClipOp, Colors, FontCollection, FontMgr, Gradient, Interpolation, Paint,
    SaveLayerRec, Shader, SkColor, SkColor4f, SkMatrix, SkPoint, SkRRect, SkRect, TileMode, blur,
    color_filters, image_filters, shaders,
};
use rustc_hash::FxHashMap;
use torin::prelude::Area;

use crate::{
    data::EdgeFade,
    element::{ClipContext, RenderContext},
    node_id::NodeId,
    prelude::Color,
    style::shadow::ShadowPosition,
    tree::Tree,
};

/// How many steps of the smoothstep each end of an [`EdgeFade`] is drawn in.
const FADE_STEPS: usize = 8;

/// The shader whose alpha is how much of what is drawn in `area` shows: `fade` as a vertical ramp at each end. The edge's mask is
/// linear from `1 - strength` at the edge to `1` at the far end of the ramp, and what shows is a smoothstep of the mask
/// (`MultiEffect` with `maskThresholdMin: 0.5` and the widest spread), so both are laid in as stops.
fn edge_fade_shader(area: &Area, fade: EdgeFade, scale_factor: f32) -> Option<Shader> {
    let height = area.height();
    if height <= 0.0 || (fade.top_strength <= 0.0 && fade.bottom_strength <= 0.0) {
        return None;
    }
    let smooth = |mask: f32| {
        let x = mask.clamp(0.0, 1.0);
        x * x * (3.0 - 2.0 * x)
    };
    let top_end = (fade.top * scale_factor / height).clamp(0.0, 0.5);
    let bottom_start = (1.0 - fade.bottom * scale_factor / height).clamp(0.5, 1.0);
    let mut colours = Vec::with_capacity(2 * (FADE_STEPS + 1));
    let mut offsets = Vec::with_capacity(2 * (FADE_STEPS + 1));
    for step in 0..=FADE_STEPS {
        let t = step as f32 / FADE_STEPS as f32;
        let mask = (1.0 - fade.top_strength) + fade.top_strength * t;
        colours.push(SkColor4f::new(0.0, 0.0, 0.0, smooth(mask)));
        offsets.push(top_end * t);
    }
    for step in 0..=FADE_STEPS {
        let t = step as f32 / FADE_STEPS as f32;
        let mask = 1.0 - fade.bottom_strength * t;
        colours.push(SkColor4f::new(0.0, 0.0, 0.0, smooth(mask)));
        offsets.push(bottom_start + (1.0 - bottom_start) * t);
    }
    let gradient = Gradient::new(
        Colors::new(&colours, Some(&offsets), TileMode::Clamp, None),
        Interpolation::default(),
    );
    shaders::linear_gradient(
        (
            SkPoint::new(area.min_x(), area.min_y()),
            SkPoint::new(area.min_x(), area.max_y()),
        ),
        &gradient,
        None,
    )
}

pub struct RenderPipeline<'a> {
    pub font_collection: &'a mut FontCollection,
    pub font_manager: &'a FontMgr,
    pub canvas: &'a Canvas,
    pub tree: &'a Tree,
    pub scale_factor: f64,
    pub background: Color,
}

impl RenderPipeline<'_> {
    /// Transform an area with the accumulated scale effects of the given nodes.
    fn scale_transformed_area(&self, mut area: Area, scale_node_ids: &[NodeId]) -> Area {
        for node_id in scale_node_ids {
            let layout_node = self.tree.layout.get(node_id).unwrap();
            let effect = self.tree.effect_state.get(node_id).unwrap();
            let node_area = layout_node.visible_area();
            let origin = effect.transform_origin.origin(&node_area);
            let scale = effect.scale.unwrap();

            area = area.translate(-origin.to_vector());
            area = area.scale(scale.x, scale.y);
            area = area.translate(origin.to_vector());
        }
        area
    }

    #[cfg_attr(feature = "hotpath", hotpath::measure)]
    pub fn render(self) {
        self.canvas.clear(self.background);

        // Clip areas are deterministic no matter what node inherits them
        let mut clip_areas: FxHashMap<NodeId, Area> = FxHashMap::default();

        // TODO: Use incremental rendering
        for i16 in itertools::sorted(self.tree.layers.keys()) {
            let nodes = self.tree.layers.get(i16).unwrap();
            'rendering: for node_id in nodes {
                let layout_node = self.tree.layout.get(node_id).unwrap();

                if layout_node.hidden {
                    continue 'rendering;
                }

                let effect_state = self.tree.effect_state.get(node_id);

                let mut visible_area = layout_node.visible_area();

                if let Some(effect_state) = effect_state {
                    visible_area = self.scale_transformed_area(visible_area, &effect_state.scales);

                    // No need to render this element if it is completely clipped
                    for clip_node_id in effect_state.clips.iter() {
                        let clip_area = *clip_areas.entry(*clip_node_id).or_insert_with(|| {
                            let clip_layout_node = self.tree.layout.get(clip_node_id).unwrap();
                            let clip_effect = self.tree.effect_state.get(clip_node_id).unwrap();
                            self.scale_transformed_area(
                                clip_layout_node.visible_area(),
                                &clip_effect.scales,
                            )
                        });

                        if !visible_area.intersects(&clip_area) {
                            continue 'rendering;
                        }
                    }
                }

                let layer = self.canvas.save();

                let element = self.tree.elements.get(node_id).unwrap();
                let text_style_state = self.tree.text_style_state.get(node_id).unwrap();

                if let Some(effect_state) = effect_state {
                    hotpath::measure_block!("Element Clipping", {
                        for clip_node_id in effect_state.clips.iter() {
                            let clip_element = self.tree.elements.get(clip_node_id).unwrap();
                            let clip_area = clip_areas.get(clip_node_id).unwrap();

                            let clip_context = ClipContext {
                                canvas: self.canvas,
                                visible_area: clip_area,
                                scale_factor: self.scale_factor,
                                direction: self
                                    .tree
                                    .text_style_state
                                    .get(clip_node_id)
                                    .map(|state| state.direction)
                                    .unwrap_or_default(),
                            };

                            clip_element.clip(clip_context);
                        }
                    });

                    // What is inside an element that fades its edges is masked by it
                    for fade_node_id in effect_state.fades.iter() {
                        let (Some(fade_element), Some(fade_layout), Some(fade_effect)) = (
                            self.tree.elements.get(fade_node_id),
                            self.tree.layout.get(fade_node_id),
                            self.tree.effect_state.get(fade_node_id),
                        ) else {
                            continue;
                        };
                        let Some(fade) = fade_element.effect().and_then(|effect| effect.edge_fade)
                        else {
                            continue;
                        };
                        let area = self.scale_transformed_area(
                            fade_layout.visible_area(),
                            &fade_effect.scales,
                        );
                        if let Some(shader) =
                            edge_fade_shader(&area, fade, self.scale_factor as f32)
                        {
                            self.canvas.clip_shader(shader, ClipOp::Intersect);
                        }
                    }

                    // Pass rotate effect to children
                    for id in effect_state.rotations.iter() {
                        let layout_node = self.tree.layout.get(id).unwrap();
                        let effect = self.tree.effect_state.get(id).unwrap();
                        let area = layout_node.visible_area();
                        let origin = effect.transform_origin.origin(&area);
                        let mut matrix = SkMatrix::new_identity();
                        matrix.set_rotate(
                            effect.rotation.unwrap(),
                            Some(SkPoint {
                                x: origin.x,
                                y: origin.y,
                            }),
                        );
                        self.canvas.concat(&matrix);
                    }

                    let render_rect = element.render_rect(
                        &visible_area,
                        self.scale_factor as f32,
                        text_style_state.direction,
                    );

                    // Apply inherited opacity effects with bounds expanded
                    // to accommodate outset shadows
                    let mut layer_bounds = *render_rect.rect();
                    let scale_factor = self.scale_factor as f32;

                    for shadow in element.style().shadows.iter() {
                        if shadow.position == ShadowPosition::Normal {
                            let outset_x = shadow.x.abs() + shadow.spread + shadow.blur;
                            let outset_y = shadow.y.abs() + shadow.spread + shadow.blur;
                            layer_bounds = layer_bounds
                                .with_outset((outset_x * scale_factor, outset_y * scale_factor));
                        }
                    }

                    // Composite the blur before the opacity layers so it samples the real content underneath.
                    if let Some(blur_radius) = effect_state.blur {
                        let style = element.style();

                        let image_filter = blur(
                            (blur_radius * scale_factor, blur_radius * scale_factor),
                            None,
                            None,
                            render_rect.rect(),
                        );
                        if let Some(image_filter) = image_filter {
                            let rec = SaveLayerRec::default()
                                .bounds(render_rect.rect())
                                .backdrop(&image_filter);

                            let blur_layer = self.canvas.save();
                            if style.corner_radius.is_round() {
                                self.canvas.clip_rrect(render_rect, ClipOp::Intersect, true);
                            }
                            self.canvas.save_layer(&rec);
                            self.canvas.restore_to_count(blur_layer);
                        }
                    }

                    let opacity = effect_state
                        .opacities
                        .iter()
                        .fold(1., |acc, opacity| acc * opacity);
                    if opacity < 1. {
                        self.canvas.save_layer_alpha_f(layer_bounds, opacity);
                    }

                    // What is inside an element that cuts out, desaturates or casts a shadow of its shape is drawn in a layer of its own,
                    // which the effects are applied to as it is composed: the shadow is cast by the picture after its cut-outs.
                    let desaturation = 1.0
                        - effect_state
                            .desaturations
                            .iter()
                            .fold(1.0_f32, |kept, amount| {
                                kept * (1.0 - amount.clamp(0.0, 1.0))
                            });
                    let shadow = effect_state.silhouette_shadows.last().copied();
                    if !effect_state.cut_outs.is_empty() || desaturation > 0.0 || shadow.is_some() {
                        let mut paint = Paint::default();
                        let mut bounds = layer_bounds;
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
                            // The shadow is `sharp` of the unblurred shape and the rest of the blurred one, each drawn as a shadow of
                            // its own (coloured by its share) and the shape itself over both. They are composed over each other, which
                            // is the sum less the product of the two alphas: under 0.03 of full strength at an edge for the dock's
                            // shadow, and far cheaper than adding them with an arithmetic filter.
                            let share = |share: f32| {
                                SkColor4f::new(colour.r, colour.g, colour.b, colour.a * share)
                            };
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
                            bounds = bounds.with_outset((
                                sigma * 3.0 + (shadow.x * scale_factor).abs(),
                                sigma * 3.0 + (shadow.y * scale_factor).abs(),
                            ));
                        }
                        self.canvas
                            .save_layer(&SaveLayerRec::default().bounds(&bounds).paint(&paint));
                    }

                    // Transform the canvas area given the scale effects
                    for id in effect_state.scales.iter() {
                        let layout_node = self.tree.layout.get(id).unwrap();
                        let effect = self.tree.effect_state.get(id).unwrap();
                        let area = layout_node.visible_area();
                        let origin = effect.transform_origin.origin(&area);
                        let scale = effect.scale.unwrap();

                        self.canvas.translate((origin.x, origin.y));
                        self.canvas.scale((scale.x, scale.y));
                        self.canvas.translate((-origin.x, -origin.y));
                    }
                }

                let render_context = RenderContext {
                    font_collection: self.font_collection,
                    canvas: self.canvas,
                    layout_node,
                    tree: self.tree,
                    text_style_state,
                    scale_factor: self.scale_factor,
                };

                hotpath::measure_block!("Element Render", {
                    element.render(render_context);
                });

                // The cut-outs of the elements this one is inside: each takes its rounded rectangle out of what was just drawn
                if let Some(effect_state) = effect_state {
                    for cut_node_id in effect_state.cut_outs.iter() {
                        let (Some(cut_element), Some(cut_layout), Some(cut_effect)) = (
                            self.tree.elements.get(cut_node_id),
                            self.tree.layout.get(cut_node_id),
                            self.tree.effect_state.get(cut_node_id),
                        ) else {
                            continue;
                        };
                        let Some(cut_data) = cut_element.effect() else {
                            continue;
                        };
                        let area = self
                            .scale_transformed_area(cut_layout.visible_area(), &cut_effect.scales);
                        let scale_factor = self.scale_factor as f32;
                        for cut in cut_data.cut_outs.iter().filter(|cut| cut.strength > 0.0) {
                            let rect = SkRect::from_xywh(
                                area.min_x() + cut.x * scale_factor,
                                area.min_y() + cut.y * scale_factor,
                                cut.width * scale_factor,
                                cut.height * scale_factor,
                            );
                            let radius = cut.radius * scale_factor;
                            let mut paint = Paint::default();
                            paint.set_anti_alias(true);
                            paint.set_blend_mode(BlendMode::DstOut);
                            paint.set_color4f(
                                SkColor4f::new(0.0, 0.0, 0.0, cut.strength.min(1.0)),
                                None,
                            );
                            self.canvas
                                .draw_rrect(SkRRect::new_rect_xy(rect, radius, radius), &paint);
                        }
                    }
                }

                self.canvas.restore_to_count(layer);
            }
        }
    }
}
