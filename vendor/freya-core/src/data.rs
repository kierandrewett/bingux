use std::{
    borrow::Cow,
    hash::Hash,
    ops::{Deref, DerefMut},
    rc::Rc,
};

use cursor_icon::CursorIcon;
use torin::{prelude::Area, torin::Torin};

use crate::{
    accessibility::{
        dirty_nodes::AccessibilityDirtyNodes,
        focusable::Focusable,
        groups::AccessibilityGroups,
        id::{AccessibilityGenerator, AccessibilityId},
        tree::ACCESSIBILITY_ROOT_ID,
    },
    element::ElementExt,
    layers::{Layer, Layers},
    node_id::NodeId,
    prelude::{AccessibilityFocusStrategy, CursorStyle},
    style::{
        border::Border, color::Color, corner_radius::CornerRadius, fill::Fill,
        font_feature::FontFeature, font_size::FontSize, font_slant::FontSlant,
        font_weight::FontWeight, font_width::FontWidth, letter_spacing::LetterSpacing,
        scale::Scale, shadow::Shadow, text_align::TextAlign, text_decoration::TextDecoration,
        text_direction::TextDirection, text_height::TextHeightBehavior,
        text_overflow::TextOverflow, text_shadow::TextShadow, transform_origin::TransformOrigin,
    },
};

#[derive(Debug, Default, Clone, PartialEq)]
pub struct LayoutData {
    pub layout: torin::node::Node,
}

impl From<torin::node::Node> for LayoutData {
    fn from(layout: torin::node::Node) -> Self {
        LayoutData { layout }
    }
}

impl Deref for LayoutData {
    type Target = torin::node::Node;

    fn deref(&self) -> &Self::Target {
        &self.layout
    }
}

impl DerefMut for LayoutData {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.layout
    }
}

#[derive(Debug, Default, Clone, PartialEq)]
pub struct EffectData {
    pub cursor: Option<CursorIcon>,
    pub cursor_visible: Option<bool>,
    pub overflow: Overflow,
    pub rotation: Option<f32>,
    pub scale: Option<Scale>,
    pub transform_origin: TransformOrigin,
    pub opacity: Option<f32>,
    pub blur: Option<f32>,
    pub edge_fade: Option<EdgeFade>,
    pub cut_outs: Vec<CutOut>,
    pub desaturate: Option<f32>,
    pub silhouette_shadow: Option<SilhouetteShadow>,
    pub scrollable: bool,
    pub interactive: Interactive,
}

/// A rounded rectangle that is taken out of what the element draws, so what is behind shows through: `x` and `y` are from the element's
/// top left corner and every number is in logical pixels. `strength` is how much of it is taken out, from `0.0` to `1.0`, and
/// scales with a badge fading in or out.
#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub struct CutOut {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub radius: f32,
    pub strength: f32,
}

/// A shadow cast by the drawn shape of what is inside an element (its alpha, not its box): offset by `x` and `y` logical pixels,
/// of which `sharp` (`0.0..=1.0`) is the unblurred shape and the rest is blurred with a Gaussian of `sigma` logical pixels. The
/// colour's alpha is the strength of the shadow as a whole: `sharp` only moves weight between the two parts.
#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub struct SilhouetteShadow {
    pub x: f32,
    pub y: f32,
    pub sigma: f32,
    pub sharp: f32,
    pub colour: Color,
}

/// A soft fade of everything inside an element at its top and bottom edges: the part of what is drawn there that shows goes from
/// nothing at the edge to all of it, along a smoothstep, over `top` and `bottom` logical pixels. A strength under 1 leaves that
/// part of the edge showing at the edge (`1 - strength` of it), as the QML shell's list fade does while a list is scrolled only
/// a little. It is a mask over the content of the element, as a layer's mask is, so what the card behind it shows is not faded.
#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub struct EdgeFade {
    /// How far down from the top edge the fade reaches, in logical pixels.
    pub top: f32,
    /// How much of the top edge is faded, from `0.0` (none) to `1.0` (all of it at the edge itself).
    pub top_strength: f32,
    /// How far up from the bottom edge the fade reaches, in logical pixels.
    pub bottom: f32,
    /// How much of the bottom edge is faded, from `0.0` to `1.0`.
    pub bottom_strength: f32,
    /// Bingux patch: how far above the element's bottom edge the ramp's end is, in logical pixels (negative: below it). A
    /// card that is one of a column cut off at a viewport draws its share of the column's fade: the ramp ends at the viewport's
    /// edge, not at the card's own. `0.0` is the element's own edge.
    pub bottom_shift: f32,
}

#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[derive(Debug, Default, Clone, PartialEq)]
pub struct StyleState {
    pub background: Fill,
    pub corner_radius: CornerRadius,
    pub borders: Vec<Border>,
    pub shadows: Vec<Shadow>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct CursorStyleData {
    pub color: Color,
    pub highlight_color: Color,
    pub style: CursorStyle,
}

impl Default for CursorStyleData {
    fn default() -> Self {
        Self {
            color: Color::BLACK,
            highlight_color: Color::from_argb(128, 87, 108, 188),
            style: CursorStyle::default(),
        }
    }
}

#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[derive(Debug, Clone, PartialEq, Hash)]
pub struct TextStyleState {
    pub font_size: FontSize,
    pub color: Fill,
    pub text_align: TextAlign,
    /// Inherited from the parent unless set; see [`TextDirection`].
    pub direction: TextDirection,
    pub font_families: Vec<Cow<'static, str>>,
    pub text_height: TextHeightBehavior,
    pub text_overflow: TextOverflow,
    pub text_shadows: Vec<TextShadow>,
    pub text_decoration: TextDecoration,
    pub font_slant: FontSlant,
    pub font_weight: FontWeight,
    pub font_width: FontWidth,
    pub letter_spacing: LetterSpacing,
    pub font_features: Vec<FontFeature>,
}

impl Default for TextStyleState {
    fn default() -> Self {
        Self {
            font_size: FontSize::default(),
            color: Fill::Color(Color::BLACK),
            text_align: TextAlign::default(),
            direction: TextDirection::default(),
            font_families: Vec::new(),
            text_height: TextHeightBehavior::default(),
            text_overflow: TextOverflow::default(),
            text_shadows: Vec::new(),
            text_decoration: TextDecoration::default(),
            font_slant: FontSlant::default(),
            font_weight: FontWeight::default(),
            font_width: FontWidth::default(),
            letter_spacing: LetterSpacing::default(),
            font_features: Vec::new(),
        }
    }
}

impl TextStyleState {
    /// The alignment with `Start` and `End` resolved against the direction, so
    /// a cursor in an empty line is put on the right side.
    pub fn resolved_align(&self) -> TextAlign {
        match (self.text_align, self.direction) {
            (TextAlign::Start, TextDirection::Ltr) | (TextAlign::End, TextDirection::Rtl) => {
                TextAlign::Left
            }
            (TextAlign::Start, TextDirection::Rtl) | (TextAlign::End, TextDirection::Ltr) => {
                TextAlign::Right
            }
            (align, _) => align,
        }
    }

    pub fn from_data(parent: &TextStyleState, data: &TextStyleData) -> Self {
        let color = data.color.as_ref().unwrap_or(&parent.color).clone();

        let text_align = data.text_align.unwrap_or_default();
        let direction = data.direction.unwrap_or(parent.direction);
        let text_height = data.text_height.unwrap_or_default();
        let text_overflow = data.text_overflow.clone().unwrap_or_default();
        let text_shadows = data.text_shadows.clone();
        let text_decoration = data.text_decoration.unwrap_or_default();

        // Font values can be inherited
        let font_size = data.font_size.unwrap_or(parent.font_size);
        let font_slant = data.font_slant.unwrap_or(parent.font_slant);
        let font_weight = data.font_weight.unwrap_or(parent.font_weight);
        let font_width = data.font_width.unwrap_or(parent.font_width);
        let letter_spacing = data.letter_spacing.unwrap_or(parent.letter_spacing);
        let mut font_families = data.font_families.clone();
        font_families.extend_from_slice(&parent.font_families);
        let mut font_features = parent.font_features.clone();
        font_features.extend_from_slice(&data.font_features);

        Self {
            color,
            text_align,
            direction,
            text_height,
            text_overflow,
            text_shadows,
            text_decoration,
            font_size,
            font_slant,
            font_weight,
            font_width,
            letter_spacing,
            font_families,
            font_features,
        }
    }

    pub fn update(
        &mut self,
        node_id: NodeId,
        parent_text_style: &Self,
        element: &Rc<dyn ElementExt>,
        layout: &mut Torin<NodeId>,
    ) -> bool {
        let text_style_data = element.text_style();

        let text_style = Self::from_data(parent_text_style, &text_style_data);
        let is_equal = *self == text_style;

        *self = text_style;

        if !is_equal {
            // TODO: Only invalidate label and paragraphs
            layout.invalidate(node_id);
        }

        !is_equal
    }
}

#[derive(Debug, Clone, PartialEq, Default, Hash)]
pub struct TextStyleData {
    pub color: Option<Fill>,
    pub font_size: Option<FontSize>,
    pub font_families: Vec<Cow<'static, str>>,
    pub text_align: Option<TextAlign>,
    /// Inherited: `None` keeps the parent's.
    pub direction: Option<TextDirection>,
    pub text_height: Option<TextHeightBehavior>,
    pub text_overflow: Option<TextOverflow>,
    pub text_shadows: Vec<TextShadow>,
    pub text_decoration: Option<TextDecoration>,
    pub font_slant: Option<FontSlant>,
    pub font_weight: Option<FontWeight>,
    pub font_width: Option<FontWidth>,
    pub letter_spacing: Option<LetterSpacing>,
    pub font_features: Vec<FontFeature>,
}

#[derive(Debug, Default)]
pub struct LayerState {
    pub layer: i16,
}

impl LayerState {
    pub fn create_for_root(layers: &mut Layers) -> Self {
        layers.mark_stale();
        Self { layer: 0 }
    }

    pub fn remove(self, layers: &mut Layers) {
        layers.mark_stale();
    }

    pub fn update(
        &mut self,
        parent_layer: &Self,
        element: &Rc<dyn ElementExt>,
        layers: &mut Layers,
    ) {
        let layer = match element.layer() {
            Layer::Relative(relative_layer) => parent_layer
                .layer
                .saturating_add(relative_layer)
                .saturating_add(1),
            Layer::Overlay => parent_layer.layer.saturating_add(i16::MAX / 16),
            Layer::OverlayLevel(overlay_level) => {
                (overlay_level.max(1) as i16).saturating_mul(i16::MAX / 16)
            }
        };
        // A new node is in no list yet: adding it marked the lists stale already.
        if layer != self.layer {
            self.layer = layer;
            layers.mark_stale();
        }
    }
}

/// Whether content overflowing an element's bounds is shown or clipped.
#[derive(Clone, Debug, PartialEq, Eq, Default, Copy)]
pub enum Overflow {
    /// Let children paint outside the element's bounds. This is the default.
    #[default]
    None,
    /// Clip children to the element's bounds.
    Clip,
}

/// Whether an element (and its descendants) responds to pointer events.
///
/// Converts from a `bool`, where `true` is [`Interactive::Yes`].
#[derive(Clone, Debug, PartialEq, Eq, Default, Copy)]
pub enum Interactive {
    /// The element receives pointer events. This is the default.
    #[default]
    Yes,
    /// The element ignores pointer events, letting them pass through.
    No,
}

impl From<bool> for Interactive {
    fn from(value: bool) -> Self {
        match value {
            true => Interactive::Yes,
            false => Interactive::No,
        }
    }
}

#[derive(PartialEq, Default, Debug, Clone)]
pub struct EffectState {
    pub overflow: Overflow,
    pub clips: Rc<[NodeId]>,

    pub rotations: Rc<[NodeId]>,
    pub rotation: Option<f32>,

    pub scales: Rc<[NodeId]>,
    pub scale: Option<Scale>,

    pub transform_origin: TransformOrigin,

    pub opacities: Rc<[f32]>,
    /// Bingux patch: the element each of `opacities` belongs to, so what is inside it can be drawn as one group.
    pub opacity_owners: Rc<[NodeId]>,

    pub fades: Rc<[NodeId]>,

    /// The elements whose cut-outs are taken out of what is inside them.
    pub cut_outs: Rc<[NodeId]>,

    /// How far each ancestor that desaturates what is inside it does, from `0.0` (as it is) to `1.0` (grey).
    pub desaturations: Rc<[f32]>,

    /// The shadows of the shapes inside the ancestors that cast them.
    pub silhouette_shadows: Rc<[SilhouetteShadow]>,

    pub blur: Option<f32>,

    pub scrollables: Rc<[NodeId]>,

    pub interactive: Interactive,
}

impl EffectState {
    pub fn update(
        &mut self,
        parent_node_id: NodeId,
        parent_effect_state: &Self,
        node_id: NodeId,
        effect_data: Option<Cow<'_, EffectData>>,
        layer: Layer,
    ) {
        *self = Self {
            overflow: Overflow::default(),
            blur: None,
            rotation: None,
            scale: None,
            transform_origin: TransformOrigin::default(),
            ..parent_effect_state.clone()
        };

        match layer {
            Layer::Overlay | Layer::OverlayLevel(_) => {
                self.clips = Rc::default();
                self.fades = Rc::default();
                self.cut_outs = Rc::default();
            }
            Layer::Relative(_) if parent_effect_state.overflow == Overflow::Clip => {
                let mut clips = parent_effect_state.clips.to_vec();
                clips.push(parent_node_id);
                if self.clips.as_ref() != clips {
                    self.clips = Rc::from(clips);
                }
            }
            _ => {}
        }

        if let Some(effect_data) = effect_data {
            self.overflow = effect_data.overflow;
            self.blur = effect_data.blur;
            self.transform_origin = effect_data.transform_origin;

            if let Some(rotation) = effect_data.rotation {
                let mut rotations = parent_effect_state.rotations.to_vec();
                rotations.push(node_id);
                self.rotation = Some(rotation);
                if self.rotations.as_ref() != rotations {
                    self.rotations = Rc::from(rotations);
                }
            }

            if let Some(scale) = effect_data.scale {
                let mut scales = parent_effect_state.scales.to_vec();
                scales.push(node_id);
                self.scale = Some(scale);
                if self.scales.as_ref() != scales {
                    self.scales = Rc::from(scales);
                }
            }

            if effect_data.edge_fade.is_some() {
                let mut fades = self.fades.to_vec();
                fades.push(node_id);
                self.fades = Rc::from(fades);
            }

            if !effect_data.cut_outs.is_empty() {
                let mut cut_outs = self.cut_outs.to_vec();
                cut_outs.push(node_id);
                self.cut_outs = Rc::from(cut_outs);
            }

            if let Some(amount) = effect_data.desaturate {
                let mut desaturations = parent_effect_state.desaturations.to_vec();
                desaturations.push(amount);
                self.desaturations = Rc::from(desaturations);
            }

            if let Some(shadow) = effect_data.silhouette_shadow {
                let mut shadows = parent_effect_state.silhouette_shadows.to_vec();
                shadows.push(shadow);
                self.silhouette_shadows = Rc::from(shadows);
            }

            if let Some(opacity) = effect_data.opacity {
                let mut opacities = parent_effect_state.opacities.to_vec();
                opacities.push(opacity);
                if self.opacities.as_ref() != opacities {
                    self.opacities = Rc::from(opacities);
                }
                let mut owners = parent_effect_state.opacity_owners.to_vec();
                owners.push(node_id);
                if self.opacity_owners.as_ref() != owners {
                    self.opacity_owners = Rc::from(owners);
                }
            }

            if effect_data.scrollable {
                let mut scrolls = parent_effect_state.scrollables.to_vec();
                scrolls.push(node_id);
                if self.scrollables.as_ref() != scrolls {
                    self.scrollables = Rc::from(scrolls);
                }
            }

            if effect_data.interactive == Interactive::No {
                self.interactive = Interactive::No;
            }
        }
    }

    pub fn is_visible(&self, layout: &Torin<NodeId>, area: &Area) -> bool {
        // Skip elements that are completely out of any their parent's viewport
        for viewport_id in self.clips.iter() {
            let viewport = layout.get(viewport_id).unwrap().visible_area();
            if !viewport.intersects(area) {
                return false;
            }
        }
        true
    }
}

#[derive(PartialEq, Clone)]
pub struct AccessibilityState {
    pub a11y_id: AccessibilityId,
    pub a11y_focusable: Focusable,
    pub a11y_member_of: Option<AccessibilityId>,
    a11y_intrinsic_id: AccessibilityId,
}

impl AccessibilityState {
    pub fn create(
        node_id: NodeId,
        element: &Rc<dyn ElementExt>,
        accessibility_diff: &mut AccessibilityDirtyNodes,
        accessibility_generator: &AccessibilityGenerator,
        accessibility_groups: &mut AccessibilityGroups,
    ) -> Self {
        let data = element.accessibility();

        let a11y_intrinsic_id = if node_id == NodeId::ROOT {
            ACCESSIBILITY_ROOT_ID
        } else {
            AccessibilityId(accessibility_generator.new_id())
        };
        let a11y_id = data
            .a11y_id
            .filter(|_| node_id != NodeId::ROOT)
            .unwrap_or(a11y_intrinsic_id);

        accessibility_diff.add_or_update(node_id);

        if let Some(member_of) = data.builder.member_of() {
            let group = accessibility_groups.entry(member_of).or_default();
            // This is not perfect as it assumes that order of creation is the same as the UI order
            // But we can't either assume that all the members are from the same parent so knowing their UI order gets trickier
            // So for no we just push to the end of the vector
            group.push(a11y_id);
        }

        if data.a11y_auto_focus {
            accessibility_diff.request_auto_focus(AccessibilityFocusStrategy::Node(a11y_id));
        }

        Self {
            a11y_id,
            a11y_focusable: data.a11y_focusable.clone(),
            a11y_member_of: data.builder.member_of(),
            a11y_intrinsic_id,
        }
    }

    pub fn remove(
        self,
        node_id: NodeId,
        parent_id: NodeId,
        accessibility_diff: &mut AccessibilityDirtyNodes,
        accessibility_groups: &mut AccessibilityGroups,
    ) {
        accessibility_diff.remove(node_id, parent_id);

        if let Some(member_of) = self.a11y_member_of {
            let group = accessibility_groups.get_mut(&member_of).unwrap();
            group.retain(|id| *id != self.a11y_id);
        }
    }

    pub fn update(
        &mut self,
        node_id: NodeId,
        element: &Rc<dyn ElementExt>,
        accessibility_diff: &mut AccessibilityDirtyNodes,
        accessibility_groups: &mut AccessibilityGroups,
    ) {
        let data = element.accessibility();

        if let Some(member_of) = self.a11y_member_of
            && self.a11y_member_of != data.builder.member_of()
        {
            let group = accessibility_groups.get_mut(&member_of).unwrap();
            group.retain(|id| *id != self.a11y_id);
        }

        let a11y_id = data.a11y_id.unwrap_or(self.a11y_intrinsic_id);
        if self.a11y_id != a11y_id {
            accessibility_diff.add_or_update(node_id);
            self.a11y_id = a11y_id;
        }

        if let Some(member_of) = data.builder.member_of() {
            let group = accessibility_groups.entry(member_of).or_default();
            // This is not perfect as it assumes that order of creation is the same as the UI order
            // But we can't either assume that all the members are from the same parent so knowing their UI order gets trickier
            // So for no we just push to the end of the vector
            group.push(self.a11y_id);

            self.a11y_member_of = Some(member_of);
        }

        self.a11y_focusable = data.a11y_focusable.clone();
    }
}

#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[derive(Debug, Default, Clone, PartialEq)]
pub struct AccessibilityData {
    pub a11y_id: Option<AccessibilityId>,
    pub a11y_auto_focus: bool,
    pub a11y_focusable: Focusable,
    pub builder: accesskit::Node,
}
