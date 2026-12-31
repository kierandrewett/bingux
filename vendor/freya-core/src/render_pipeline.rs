use freya_engine::prelude::{
    Canvas, ClipOp, Colors, FontCollection, FontMgr, Gradient, Interpolation, SaveLayerRec, Shader,
    SkColor4f, SkMatrix, SkPoint, SkRect, TileMode, blur, shaders,
};
use rustc_hash::FxHashMap;
use torin::prelude::Area;

use crate::{
    data::EdgeFade,
    element::{ClipContext, RenderContext},
    layer_effects::{EffectLayer, combined_desaturation, draw_cut_out},
    node_id::NodeId,
    prelude::Color,
    style::shadow::ShadowPosition,
    tree::Tree,
};

/// Whether what is inside an element with an opacity is drawn as one group (`BINGUX_UI_GROUP_OPACITY=0` draws each node into a layer of
/// its own, as before).
fn group_opacity() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("BINGUX_UI_GROUP_OPACITY").map_or(true, |value| value != "0"))
}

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
    // The bottom ramp, in offsets of the element's height: it ends `bottom_shift` above the element's edge (below it for a negative
    // shift, so its end can lie past `1.0`) and is `bottom` long. Only the part of it inside the element is laid in, with the mask
    // the whole ramp has there. An element's own edge (no shift) keeps the ramp inside the lower half.
    let ramp_end = 1.0 - fade.bottom_shift * scale_factor / height;
    let ramp_len = fade.bottom * scale_factor / height;
    let (ramp_start, shown_from, shown_to) = if fade.bottom_shift == 0.0 {
        let start = (ramp_end - ramp_len).clamp(0.5, 1.0);
        (start, start, 1.0)
    } else {
        let start = ramp_end - ramp_len;
        (start, start.max(top_end), ramp_end.min(1.0))
    };
    let ramp_end = if fade.bottom_shift == 0.0 {
        1.0
    } else {
        ramp_end
    };
    let bottom_shown = fade.bottom_strength > 0.0 && shown_from < shown_to && ramp_end > ramp_start;
    if fade.top_strength <= 0.0 && !bottom_shown {
        return None;
    }
    let mut colours = Vec::with_capacity(2 * (FADE_STEPS + 1));
    let mut offsets = Vec::with_capacity(2 * (FADE_STEPS + 1));
    for step in 0..=FADE_STEPS {
        let t = step as f32 / FADE_STEPS as f32;
        let mask = (1.0 - fade.top_strength) + fade.top_strength * t;
        colours.push(SkColor4f::new(0.0, 0.0, 0.0, smooth(mask)));
        offsets.push(top_end * t);
    }
    if bottom_shown {
        for step in 0..=FADE_STEPS {
            let at = shown_from + (shown_to - shown_from) * step as f32 / FADE_STEPS as f32;
            let t = (at - ramp_start) / (ramp_end - ramp_start);
            let mask = 1.0 - fade.bottom_strength * t;
            colours.push(SkColor4f::new(0.0, 0.0, 0.0, smooth(mask)));
            offsets.push(at);
        }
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

    /// The rectangle an opacity group is drawn in, in device pixels: what the nodes from `from` on that are inside the element `owner` (in
    /// the order they are drawn, as far as the group stays open) cover, with the outsets of their shadows, as each node's own layer was
    /// bounded. `None` when a node turns the canvas (the rectangle would not be the device's): the group then takes the whole canvas.
    fn group_bounds(&self, nodes: &[NodeId], from: usize, owner: NodeId) -> Option<SkRect> {
        let scale_factor = self.scale_factor as f32;
        let mut bounds: Option<(f32, f32, f32, f32)> = None;
        for node_id in &nodes[from..] {
            let Some(effect_state) = self.tree.effect_state.get(node_id) else {
                break;
            };
            if !effect_state.opacity_owners.contains(&owner) || effect_state.blur.is_some() {
                break;
            }
            let layout_node = self.tree.layout.get(node_id)?;
            if layout_node.hidden {
                continue;
            }
            if !effect_state.rotations.is_empty() {
                return None;
            }
            let area = self.scale_transformed_area(layout_node.visible_area(), &effect_state.scales);
            let (mut left, mut top, mut right, mut bottom) =
                (area.min_x(), area.min_y(), area.max_x(), area.max_y());
            if let Some(element) = self.tree.elements.get(node_id) {
                for shadow in element.style().shadows.iter() {
                    if shadow.position == ShadowPosition::Normal {
                        let outset = (shadow.x.abs().max(shadow.y.abs()) + shadow.spread + shadow.blur)
                            * scale_factor;
                        left -= outset;
                        top -= outset;
                        right += outset;
                        bottom += outset;
                    }
                }
            }
            bounds = Some(match bounds {
                None => (left, top, right, bottom),
                Some((l, t, r, b)) => (l.min(left), t.min(top), r.max(right), b.max(bottom)),
            });
        }
        bounds.map(|(left, top, right, bottom)| SkRect::new(left, top, right, bottom))
    }

    #[cfg_attr(feature = "hotpath", hotpath::measure)]
    pub fn render(self) {
        self.canvas.clear(self.background);

        // Clip areas are deterministic no matter what node inherits them
        let mut clip_areas: FxHashMap<NodeId, Area> = FxHashMap::default();

        let grouped = group_opacity();

        // TODO: Use incremental rendering
        for i16 in itertools::sorted(self.tree.layers.keys()) {
            let nodes = self.tree.layers.get(i16).unwrap();
            // The elements whose opacity group is open, and the canvas's save count before each one's layer.
            let mut open: Vec<(NodeId, usize)> = Vec::new();
            'rendering: for (index, node_id) in nodes.iter().enumerate() {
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

                // Bingux patch: group opacity. What is inside an element with an opacity is drawn into one layer of that element's, which
                // is composed once, and not each node into a layer of its own with the product of the opacities above it: a card
                // sliding with 600 nodes inside it took 600 layers a frame, each a bitmap to clear and compose. The groups that
                // the node is inside are kept open from one node to the next, in the order the nodes are drawn: the layers that the
                // next node shares with the last stay, the others are composed and the new ones opened.
                // A node with a backdrop blur takes its opacity by itself: the blur samples what is under it, which a group's layer
                // does not hold yet.
                let per_node = !grouped || effect_state.is_some_and(|state| state.blur.is_some());
                {
                    let owners: &[NodeId] = match effect_state {
                        Some(state) if !per_node => &state.opacity_owners,
                        _ => &[],
                    };
                    let keep = open
                        .iter()
                        .zip(owners)
                        .take_while(|((open, _), owner)| open == *owner)
                        .count();
                    while open.len() > keep {
                        if let Some((_, count)) = open.pop() {
                            self.canvas.restore_to_count(count);
                        }
                    }
                    if let Some(state) = effect_state {
                        for (owner, opacity) in owners.iter().zip(state.opacities.iter()).skip(keep)
                        {
                            let count = self.canvas.save();
                            open.push((*owner, count));
                            if *opacity < 1. {
                                // Bounded to what is inside, as each node's own layer was: a layer of the whole canvas is a bitmap of
                                // the picture to clear and compose for each faded element, and a calendar has dozens of them.
                                let bounds = self.group_bounds(nodes, index, *owner);
                                self.canvas.save_layer_alpha_f(bounds, *opacity);
                            }
                        }
                    }
                }

                let layer = self.canvas.save();
                // The canvas as it is after this element's rotations and before its scales are concatenated (set below, with the
                // rotations): the cut-outs are drawn in the coordinates of the elements that own them, not of this one.
                let mut base_matrix = None;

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
                    if !effect_state.cut_outs.is_empty() {
                        base_matrix = Some(self.canvas.local_to_device_as_3x3());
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

                    // Inside a group the opacity was applied once for the whole of what is inside its element, above; a node that
                    // is not in one takes the product of the opacities above it.
                    let opacity = if per_node {
                        effect_state
                            .opacities
                            .iter()
                            .fold(1., |acc, opacity| acc * opacity)
                    } else {
                        1.
                    };
                    if opacity < 1. {
                        self.canvas.save_layer_alpha_f(layer_bounds, opacity);
                    }

                    // What is inside an element that cuts out, desaturates or casts a shadow of its shape is drawn in a layer of its own,
                    // which the effects are applied to as it is composed: the shadow is cast by the picture after its cut-outs.
                    let desaturation =
                        combined_desaturation(effect_state.desaturations.iter().copied());
                    let shadow = effect_state.silhouette_shadows.last().copied();
                    if !effect_state.cut_outs.is_empty() || desaturation > 0.0 || shadow.is_some() {
                        let layer = EffectLayer::new(desaturation, shadow, scale_factor);
                        let bounds = layer_bounds.with_outset(layer.outset);
                        self.canvas.save_layer(
                            &SaveLayerRec::default().bounds(&bounds).paint(&layer.paint),
                        );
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
                        // The cut-out's element is laid out where it is before any scale, and the canvas carries every scale this
                        // element has: the cut-out element's own and any inside it. The rounded rectangles are drawn from the
                        // canvas as it was, scaled by the cut-out element's scales only, so they scale with the element they are
                        // cut from and are not scaled twice.
                        let Some(base_matrix) = &base_matrix else {
                            continue;
                        };
                        let area = cut_layout.visible_area();
                        let scale_factor = self.scale_factor as f32;
                        let origin = (area.min_x(), area.min_y());
                        let cut_layer = self.canvas.save();
                        self.canvas.reset_matrix();
                        self.canvas.concat(base_matrix);
                        for id in cut_effect.scales.iter() {
                            let (Some(scaled_layout), Some(scaled_effect)) =
                                (self.tree.layout.get(id), self.tree.effect_state.get(id))
                            else {
                                continue;
                            };
                            let Some(scale) = scaled_effect.scale else {
                                continue;
                            };
                            let scaled_origin = scaled_effect
                                .transform_origin
                                .origin(&scaled_layout.visible_area());
                            self.canvas.translate((scaled_origin.x, scaled_origin.y));
                            self.canvas.scale((scale.x, scale.y));
                            self.canvas.translate((-scaled_origin.x, -scaled_origin.y));
                        }
                        for cut in cut_data.cut_outs.iter().filter(|cut| cut.strength > 0.0) {
                            draw_cut_out(self.canvas, cut, origin, scale_factor);
                        }
                        self.canvas.restore_to_count(cut_layer);
                    }
                }

                self.canvas.restore_to_count(layer);
            }
            while let Some((_, count)) = open.pop() {
                self.canvas.restore_to_count(count);
            }
        }
    }
}
