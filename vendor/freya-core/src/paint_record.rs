//! Bingux patch: what a frame painted, and from it what the next frame must repaint.
//!
//! Upstream paints every node of the tree every frame. A host that keeps the picture of the last frame only needs the nodes
//! whose pixels differ, and the tree already tells which those are, as a comparison of two frames: a node is painted from its
//! element, its layout (where it is, how large, what its content is laid out as), the effects it inherits (clips, opacity,
//! scale) and its text style, and nothing else. A [`PaintRecord`] keeps those for every node a frame painted, in paint order,
//! with the area each can draw in. Comparing the record of a frame with the record of the one before gives the nodes that
//! changed, were added, removed or moved in the paint order, and the area they covered before and cover now is what must
//! be painted again. Whatever else meets that area is painted again with them, in order and whole (the caller paints the area in
//! a buffer of its own and copies it out: a clip that cuts a curve changes what Skia draws), so the area ends up with the
//! pixels a paint of the whole tree gives. A node that draws from what is under it, [`EffectState::blur`], is the one thing
//! that reads a neighbour, and the damage is grown to cover its whole area.
//!
//! The damage is exact only while the record says everything a node's picture depends on. An element that draws from
//! something its properties do not hold says so in [`ElementExt::render_state`]; one that draws beyond its box says how far in
//! [`ElementExt::paint_area`].

use std::{
    any::Any,
    hash::{Hash, Hasher},
    rc::Rc,
};

use rustc_hash::{FxHashMap, FxHashSet, FxHasher};
use torin::prelude::{Area, LayoutNode, Size2D};

use crate::{
    data::{EdgeFade, EffectState, StyleState, TextStyleState},
    element::ElementExt,
    node_id::NodeId,
    prelude::Color,
    style::{
        border::BorderAlignment, corner_radius::CornerRadius, scale::Scale, shadow::ShadowPosition,
        transform_origin::TransformOrigin,
    },
    tree::Tree,
};

/// A rectangle of device pixels: left, top, right, bottom.
pub type PaintBox = [i32; 4];

/// Slack around what an element says it covers, for the antialiased edge of a shape.
const EDGE: f32 = 2.0;
/// Where a node that cannot be bounded (it is rotated) is taken to draw: anywhere.
const EVERYWHERE: PaintBox = [i32::MIN / 4, i32::MIN / 4, i32::MAX / 4, i32::MAX / 4];
/// The most rectangles a frame is repainted in; more are merged into the box that holds them.
const MOST_BOXES: usize = 8;

/// How far a style draws beyond its box, in device pixels: an outset shadow (its offset, its spread and the reach of its blur)
/// and a border that is not inside the box.
pub fn style_reach(style: &StyleState, scale_factor: f32) -> f32 {
    let mut reach = 0.0_f32;
    for shadow in &style.shadows {
        if shadow.position == ShadowPosition::Normal && shadow.color != Color::TRANSPARENT {
            let offset = shadow.x.abs().max(shadow.y.abs());
            reach = reach.max(offset + shadow.spread.max(0.0) + 3.0 * shadow.blur);
        }
    }
    for border in &style.borders {
        if border.is_visible() && border.alignment != BorderAlignment::Inner {
            let width = border.width;
            reach = reach.max(width.top.max(width.right).max(width.bottom).max(width.left));
        }
    }
    reach * scale_factor
}

/// `area` grown by what text draws beyond its box: a line is as tall as the font and the glyphs of a line taller than its box
/// show above and below it, and a text shadow is cast beyond them.
pub fn text_reach(area: Area, style: &TextStyleState, scale_factor: f32) -> Area {
    let font = f32::from(style.font_size) * scale_factor;
    let mut reach = font;
    for shadow in &style.text_shadows {
        let offset = shadow.offset.0.abs().max(shadow.offset.1.abs());
        reach = reach.max(font + (offset + 3.0 * shadow.blur_sigma as f32) * scale_factor.max(1.0));
    }
    area.inflate(reach, reach)
}

/// What decides a node's picture.
struct Stamp {
    index: usize,
    element: Rc<dyn ElementExt>,
    layout: LayoutNode,
    effect: Option<EffectState>,
    text_style: u64,
    state: Option<Rc<dyn Any>>,
    /// Where the node can draw: [`ElementExt::paint_area`] with the scale effects applied and cut to the clips.
    bounds: PaintBox,
    /// What the nodes drawn through this one are drawn through.
    shape: Shape,
}

/// What a node does to the nodes inside it: where its clip is and how round, the fade of its edges, how it scales and turns what
/// is inside it.
#[derive(PartialEq)]
struct Shape {
    area: Area,
    corner: CornerRadius,
    fade: Option<EdgeFade>,
    rtl: bool,
    transform: Option<(Option<Scale>, Option<f32>, TransformOrigin)>,
}

impl Shape {
    fn of(
        element: &Rc<dyn ElementExt>,
        layout: &LayoutNode,
        text_style: &TextStyleState,
        effect: Option<&EffectState>,
    ) -> Self {
        Self {
            area: layout.visible_area(),
            corner: element.style().corner_radius,
            fade: element.effect().and_then(|effect| effect.edge_fade),
            rtl: text_style.direction.is_rtl(),
            transform: effect
                .map(|effect| (effect.scale, effect.rotation, effect.transform_origin)),
        }
    }
}

fn same<T: ?Sized>(a: &Rc<T>, b: &Rc<T>) -> bool {
    std::ptr::addr_eq(Rc::as_ptr(a), Rc::as_ptr(b))
}

fn same_option(a: &Option<Rc<dyn Any>>, b: &Option<Rc<dyn Any>>) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(a), Some(b)) => same(a, b),
        _ => false,
    }
}

/// Whether two measurements of a node are the same: the same allocation, or a value that says the same (an image's size, or
/// nothing).
fn same_data(a: &Option<Rc<dyn Any>>, b: &Option<Rc<dyn Any>>) -> bool {
    if same_option(a, b) {
        return true;
    }
    let (Some(a), Some(b)) = (a, b) else {
        return false;
    };
    match (a.downcast_ref::<Size2D>(), b.downcast_ref::<Size2D>()) {
        (Some(a), Some(b)) => a == b,
        _ => a.downcast_ref::<()>().is_some() && b.downcast_ref::<()>().is_some(),
    }
}

impl Stamp {
    /// Whether the node's own picture differs, whatever it inherits from other nodes.
    fn differs(&self, other: &Stamp) -> bool {
        (!same(&self.element, &other.element) && !self.element.paints_like(&other.element))
            || self.layout != other.layout
            || !same_data(&self.layout.data, &other.layout.data)
            || self.effect != other.effect
            || self.text_style != other.text_style
            || !same_option(&self.state, &other.state)
    }

    /// The nodes whose effects this node's picture is drawn through.
    fn depends_on(&self) -> impl Iterator<Item = NodeId> + '_ {
        self.effect.iter().flat_map(|effect| {
            effect
                .clips
                .iter()
                .chain(effect.scales.iter())
                .chain(effect.rotations.iter())
                .chain(effect.fades.iter())
                .copied()
        })
    }
}

/// What a frame painted: every node it drew, in paint order.
#[derive(Default)]
pub struct PaintRecord {
    scale_factor: f64,
    order: Vec<NodeId>,
    stamps: FxHashMap<NodeId, Stamp>,
}

/// What the next frame has to paint.
#[derive(Debug, PartialEq)]
pub enum PaintDamage {
    /// The whole frame: nothing of the last one can be kept.
    Whole,
    /// These rectangles, none of them touching another. There may be none.
    Boxes(Vec<PaintBox>),
}

fn intersects(a: &PaintBox, b: &PaintBox) -> bool {
    a[0] < b[2] && b[0] < a[2] && a[1] < b[3] && b[1] < a[3]
}

fn touches(a: &PaintBox, b: &PaintBox) -> bool {
    a[0] <= b[2] && b[0] <= a[2] && a[1] <= b[3] && b[1] <= a[3]
}

fn union(a: &PaintBox, b: &PaintBox) -> PaintBox {
    [
        a[0].min(b[0]),
        a[1].min(b[1]),
        a[2].max(b[2]),
        a[3].max(b[3]),
    ]
}

fn clamp(a: &PaintBox, frame: &PaintBox) -> PaintBox {
    [
        a[0].max(frame[0]),
        a[1].max(frame[1]),
        a[2].min(frame[2]),
        a[3].min(frame[3]),
    ]
}

fn is_empty(a: &PaintBox) -> bool {
    a[0] >= a[2] || a[1] >= a[3]
}

fn pixels(a: &PaintBox) -> i64 {
    i64::from(a[2] - a[0]) * i64::from(a[3] - a[1])
}

fn boxed(area: &Area) -> PaintBox {
    [
        (area.min_x() - EDGE).floor() as i32,
        (area.min_y() - EDGE).floor() as i32,
        (area.max_x() + EDGE).ceil() as i32,
        (area.max_y() + EDGE).ceil() as i32,
    ]
}

/// `area` as the render pipeline draws it under the scale effects of `scales`.
fn scaled(tree: &Tree, mut area: Area, scales: &[NodeId]) -> Area {
    for node_id in scales {
        let (Some(layout_node), Some(effect)) =
            (tree.layout.get(node_id), tree.effect_state.get(node_id))
        else {
            continue;
        };
        let Some(scale) = effect.scale else {
            continue;
        };
        let origin = effect.transform_origin.origin(&layout_node.visible_area());
        area = area.translate(-origin.to_vector());
        area = area.scale(scale.x, scale.y);
        area = area.translate(origin.to_vector());
    }
    area
}

impl PaintRecord {
    /// The record of the tree as it is: what a paint of it now draws. `spare` is a record that is no longer needed: its tables are
    /// emptied and filled again, so a frame allocates nothing for them once the tree has reached its size.
    pub fn capture(tree: &Tree, scale_factor: f64, spare: Option<PaintRecord>) -> Self {
        let scale = scale_factor as f32;
        let Self {
            mut order,
            mut stamps,
            ..
        } = spare.unwrap_or_default();
        order.clear();
        stamps.clear();
        order.reserve(tree.elements.len());
        stamps.reserve(tree.elements.len());
        for layer in itertools::sorted(tree.layers.keys()) {
            let Some(nodes) = tree.layers.get(layer) else {
                continue;
            };
            for node_id in nodes {
                let (Some(layout), Some(element), Some(text_style)) = (
                    tree.layout.get(node_id),
                    tree.elements.get(node_id),
                    tree.text_style_state.get(node_id),
                ) else {
                    continue;
                };
                if layout.hidden {
                    continue;
                }
                let effect = tree.effect_state.get(node_id);
                let bounds = Self::bounds(tree, element, layout, text_style, effect, scale);
                let mut hasher = FxHasher::default();
                text_style.hash(&mut hasher);
                stamps.insert(
                    *node_id,
                    Stamp {
                        index: order.len(),
                        element: Rc::clone(element),
                        layout: layout.clone(),
                        effect: effect.cloned(),
                        text_style: hasher.finish(),
                        state: element.render_state(),
                        shape: Shape::of(element, layout, text_style, effect),
                        bounds,
                    },
                );
                order.push(*node_id);
            }
        }
        Self {
            scale_factor,
            order,
            stamps,
        }
    }

    /// The nodes that can draw at pixel (`x`, `y`), in paint order, each with where it draws and what it is drawn through: what
    /// a report of a pixel that came out different needs.
    pub fn describe_at(&self, x: i32, y: i32) -> String {
        let mut lines = String::new();
        for node_id in &self.order {
            let stamp = &self.stamps[node_id];
            let [left, top, right, bottom] = stamp.bounds;
            if x < left || x >= right || y < top || y >= bottom {
                continue;
            }
            let effect = stamp.effect.as_ref().map_or_else(String::new, |effect| {
                format!(
                    " clips={} scales={} opacities={:?} blur={:?} fades={}",
                    effect.clips.len(),
                    effect.scales.len(),
                    effect.opacities,
                    effect.blur,
                    effect.fades.len()
                )
            });
            lines.push_str(&format!(
                "\n  #{} {:?} bounds={:?} area={:?}{effect}",
                stamp.index, node_id, stamp.bounds, stamp.layout.area
            ));
        }
        for node_id in &self.order {
            let stamp = &self.stamps[node_id];
            let [left, top, right, bottom] = stamp.bounds;
            let reaches = !(x < left || x >= right || y < top || y >= bottom);
            let near = stamp
                .layout
                .area
                .inflate(48.0, 48.0)
                .contains(torin::prelude::Point2D::new(x as f32, y as f32));
            if near && !reaches {
                lines.push_str(&format!(
                    "\n  near, does not reach: #{} {:?} bounds={:?} area={:?} style reach {}",
                    stamp.index,
                    node_id,
                    stamp.bounds,
                    stamp.layout.area,
                    style_reach(&stamp.element.style(), self.scale_factor as f32)
                ));
            }
        }
        lines
    }

    fn bounds(
        tree: &Tree,
        element: &Rc<dyn ElementExt>,
        layout: &LayoutNode,
        text_style: &TextStyleState,
        effect: Option<&EffectState>,
        scale: f32,
    ) -> PaintBox {
        let mut area = element.paint_area(layout, text_style, scale);
        let Some(effect) = effect else {
            return boxed(&area);
        };
        if !effect.rotations.is_empty() {
            return EVERYWHERE;
        }
        area = scaled(tree, area, &effect.scales);
        for clip_id in effect.clips.iter() {
            let (Some(clip_layout), Some(clip_effect)) =
                (tree.layout.get(clip_id), tree.effect_state.get(clip_id))
            else {
                continue;
            };
            let clip = scaled(tree, clip_layout.visible_area(), &clip_effect.scales);
            match area.intersection(&clip) {
                Some(inside) => area = inside,
                None => return [0; 4],
            }
        }
        boxed(&area)
    }

    /// Whether node `node_id` can draw inside `within`: a node the record does not hold draws nothing.
    pub fn reaches(&self, node_id: &NodeId, within: &PaintBox) -> bool {
        self.stamps
            .get(node_id)
            .is_some_and(|stamp| intersects(&stamp.bounds, within))
    }

    /// Why `damage_since` gives what it gives, for a test that finds out what grew a small change into a large repaint: the
    /// nodes that differ from `last` and how, with the box each can draw in and what a box cutting it does.
    pub fn explain(&self, last: &PaintRecord, frame: &PaintBox) -> String {
        let mut lines = format!("{:?}", self.damage_since(last, frame));
        let mut moved = 0;
        for (node_id, stamp) in &self.stamps {
            let Some(before) = last.stamps.get(node_id) else {
                lines.push_str(&format!("\n  new {node_id:?} bounds={:?}", stamp.bounds));
                continue;
            };
            let mut why = Vec::new();
            if !same(&stamp.element, &before.element) && !stamp.element.paints_like(&before.element)
            {
                why.push("element");
            }
            if stamp.layout != before.layout {
                why.push("layout");
            }
            if !same_data(&stamp.layout.data, &before.layout.data) {
                why.push("data");
            }
            if stamp.effect != before.effect {
                why.push("effect");
            }
            if stamp.text_style != before.text_style {
                why.push("text");
            }
            if !same_option(&stamp.state, &before.state) {
                why.push("state");
            }
            if stamp.shape != before.shape {
                why.push("shape");
            }
            if why.is_empty() {
                continue;
            }
            moved += 1;
            if moved <= 16 {
                lines.push_str(&format!(
                    "\n  {node_id:?} {why:?} bounds={:?} area={:?}",
                    stamp.bounds, stamp.layout.area
                ));
            }
        }
        for (node_id, before) in &last.stamps {
            if !self.stamps.contains_key(node_id) {
                lines.push_str(&format!("\n  gone {node_id:?} bounds={:?}", before.bounds));
            }
        }
        lines.push_str(&format!("\n  {moved} nodes differ of {}", self.order.len()));
        lines.push_str(&format!(
            "\n  boxes before merging: {:?}",
            self.closed_boxes(last)
        ));
        lines
    }

    /// What a paint of `self` must repaint on top of the picture `last` painted, in a frame of `frame` pixels
    /// (`[0, 0, width, height]`).
    pub fn damage_since(&self, last: &PaintRecord, frame: &PaintBox) -> PaintDamage {
        match self.closed_boxes(last) {
            Some(boxes) => Self::merge(&boxes, &self.blur_reaches(), frame),
            None => PaintDamage::Whole,
        }
    }

    /// The boxes of [`damage_since`](Self::damage_since) before they are cut to the frame and merged; `None` when nothing of the
    /// last frame can be kept.
    fn closed_boxes(&self, last: &PaintRecord) -> Option<Vec<PaintBox>> {
        if self.scale_factor != last.scale_factor || last.order.is_empty() {
            return None;
        }
        let mut changed: FxHashSet<NodeId> = FxHashSet::default();
        for (node_id, stamp) in &self.stamps {
            match last.stamps.get(node_id) {
                Some(before) if !stamp.differs(before) => {}
                _ => {
                    changed.insert(*node_id);
                }
            }
        }
        // A node is drawn above everything before it in the order: two nodes that swapped are drawn differently where they
        // overlap. Of every pair that swapped, the one that is now later is marked, and its box holds the overlap.
        let mut furthest = 0;
        for node_id in &self.order {
            if let Some(before) = last.stamps.get(node_id) {
                if before.index < furthest {
                    changed.insert(*node_id);
                } else {
                    furthest = before.index;
                }
            }
        }
        // A node is drawn through what the nodes it depends on do to it (they clip it, scale it): through their shape, not
        // through their own picture.
        let shaped: FxHashSet<NodeId> = last
            .stamps
            .iter()
            .filter(|(node_id, before)| {
                self.stamps
                    .get(node_id)
                    .is_none_or(|now| now.shape != before.shape)
            })
            .map(|(node_id, _)| *node_id)
            .collect();
        for node_id in &self.order {
            if !changed.contains(node_id)
                && self.stamps[node_id]
                    .depends_on()
                    .any(|id| shaped.contains(&id) || !last.stamps.contains_key(&id))
            {
                changed.insert(*node_id);
            }
        }
        let mut boxes: Vec<PaintBox> = Vec::new();
        for node_id in &changed {
            boxes.push(self.stamps[node_id].bounds);
            if let Some(before) = last.stamps.get(node_id) {
                boxes.push(before.bounds);
            }
        }
        for (node_id, before) in &last.stamps {
            if !self.stamps.contains_key(node_id) {
                boxes.push(before.bounds);
            }
        }
        Some(boxes)
    }

    /// Where each node that draws from what is under it ([`EffectState::blur`]) reads: its area grown by the reach of its blur.
    fn blur_reaches(&self) -> Vec<PaintBox> {
        let scale = self.scale_factor as f32;
        self.stamps
            .values()
            .filter_map(|stamp| {
                let blur = stamp.effect.as_ref()?.blur?;
                let reach = (3.0 * blur * scale).ceil() as i32;
                let [left, top, right, bottom] = stamp.bounds;
                Some([left - reach, top - reach, right + reach, bottom + reach])
            })
            .collect()
    }

    /// Adds `damage`, cut to the frame, to `merged`, in one box with every box it touches.
    fn add(merged: &mut Vec<PaintBox>, damage: &PaintBox, frame: &PaintBox) {
        let mut damage = clamp(damage, frame);
        if is_empty(&damage) {
            return;
        }
        while let Some(at) = merged.iter().position(|other| touches(other, &damage)) {
            damage = union(&merged.swap_remove(at), &damage);
        }
        merged.push(damage);
    }

    /// `boxes` cut to the frame, with the ones that touch merged, and the whole frame when they cover a quarter of it or more:
    /// painting a large part in a buffer of its own and copying it out costs more than painting the picture where it is.
    ///
    /// What a node draws from what is under it is drawn again whole when anything under it is, so a box that meets the reach of
    /// one of `blurs` takes it in, and the boxes are merged again. This is done on the merged boxes: the box that holds two
    /// others can meet a reach that neither of them met. A frame is painted in at most [`MOST_BOXES`] boxes, and more are
    /// merged into the one that holds them, which can meet a reach in its turn.
    pub fn merge(boxes: &[PaintBox], blurs: &[PaintBox], frame: &PaintBox) -> PaintDamage {
        let mut merged: Vec<PaintBox> = Vec::new();
        for damage in boxes {
            Self::add(&mut merged, damage, frame);
        }
        let mut blurs: Vec<PaintBox> = blurs.to_vec();
        loop {
            while let Some(at) = blurs
                .iter()
                .position(|blur| merged.iter().any(|damage| intersects(damage, blur)))
            {
                let blur = blurs.swap_remove(at);
                Self::add(&mut merged, &blur, frame);
            }
            if merged.len() <= MOST_BOXES {
                break;
            }
            let all = merged
                .iter()
                .skip(1)
                .fold(merged[0], |all, one| union(&all, one));
            merged = vec![all];
        }
        let covered: i64 = merged.iter().map(pixels).sum();
        if covered * 4 >= pixels(frame) {
            return PaintDamage::Whole;
        }
        merged.sort_unstable();
        PaintDamage::Boxes(merged)
    }
}
