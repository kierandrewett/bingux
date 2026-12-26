//! What a node looks like beyond its pixels: corner radius, shadows, borders, a fill and the glass behind it.
//!
//! The buffer a surface draws is tight to its card, so none of this is in the picture. The compositor draws it as node
//! effects, which keeps hit tests on the card and lets the blur run on the GPU. [`Look`] is data a plugin builds from the
//! design tokens; [`Look::apply`] writes it to a node.

use gnoblin::blur::{self, Settings as Blur};
use crate::stage::{Fx, Nid, Result, Rgba, Stage, Val};

/// The most outer shadows, inset shadows and borders a node takes.
const MOST_EACH: usize = 8;

/// What the renderer can draw and what the user asked for, read once from the seat.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Caps {
    /// Drop shadows.
    pub shadow: bool,
    /// Inner shadows.
    pub inset_shadow: bool,
    /// Borders.
    pub border: bool,
    /// Background fills.
    pub background: bool,
    /// `program` effects: the backdrop blur. The software renderer has none.
    pub program: bool,
    /// The user asked for reduced motion; the compositor lands timed writes at once.
    pub reduced_motion: bool,
}

impl Caps {
    /// Reads the seat's `effect_kinds` and `reduced_motion` through `stage`.
    pub fn read(stage: &mut dyn Stage) -> Self {
        let kinds = stage.effect_kinds();
        let has = |name: &str| kinds.iter().any(|kind| kind == name);
        Self {
            shadow: has("shadow"),
            inset_shadow: has("inset-shadow"),
            border: has("border"),
            background: has("background"),
            program: has("program"),
            reduced_motion: stage.reduced_motion(),
        }
    }
}

/// A shadow.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shadow {
    /// Horizontal offset in logical pixels.
    pub offset_x: f64,
    /// Vertical offset in logical pixels.
    pub offset_y: f64,
    /// Blur radius in logical pixels.
    pub blur: f64,
    /// How far it grows before blurring.
    pub spread: f64,
    /// Its colour.
    pub colour: Rgba,
    /// Whether it lies inside the shape.
    pub inset: bool,
}

/// A border.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Border {
    /// Stroke width in logical pixels.
    pub width: f64,
    /// Distance from the edge.
    pub offset: f64,
    /// Its colour.
    pub colour: Rgba,
    /// Whether it lies inside the shape.
    pub inset: bool,
}

/// The look of one node.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Look {
    /// The corner radius in logical pixels, for every corner.
    pub radius: f64,
    /// A fill under the content, in the rounded shape.
    pub background: Option<Rgba>,
    /// Shadows, outer and inner, in paint order.
    pub shadows: Vec<Shadow>,
    /// Borders in paint order.
    pub borders: Vec<Border>,
    /// The blur behind the node.
    pub blur: Option<Blur>,
}

impl Look {
    /// Whether the look wants a blur this renderer cannot draw: the content then uses its flat palette, as the QML does in
    /// software mode.
    pub fn is_flat(&self, caps: &Caps) -> bool {
        self.blur.is_some() && !caps.program
    }

    /// The effects list for `caps`, in paint order. What the renderer lacks is left out rather than sent, so the node's
    /// `skipped` list stays empty on a renderer that is working as designed.
    pub fn effects(&self, caps: &Caps) -> Vec<Fx> {
        let mut effects = Vec::new();
        let shadow = |shadow: &Shadow| Fx::Shadow {
            offset_x: shadow.offset_x,
            offset_y: shadow.offset_y,
            blur: shadow.blur,
            spread: shadow.spread,
            colour: shadow.colour,
            inset: shadow.inset,
        };
        if caps.shadow {
            effects.extend(
                self.shadows
                    .iter()
                    .filter(|s| !s.inset)
                    .take(MOST_EACH)
                    .map(shadow),
            );
        }
        if caps.program {
            effects.extend(self.blur.as_ref().and_then(blur::plan).map(Fx::Blur));
        }
        if caps.background {
            effects.extend(self.background.map(|colour| Fx::Background { colour }));
        }
        if caps.inset_shadow {
            effects.extend(
                self.shadows
                    .iter()
                    .filter(|s| s.inset)
                    .take(MOST_EACH)
                    .map(shadow),
            );
        }
        if caps.border {
            effects.extend(
                self.borders
                    .iter()
                    .take(MOST_EACH)
                    .map(|border| Fx::Border {
                        width: border.width,
                        offset: border.offset,
                        colour: border.colour,
                        inset: border.inset,
                    }),
            );
        }
        effects
    }

    /// Writes the radius and the effects to `node`.
    ///
    /// # Errors
    ///
    /// The stage refused a write.
    pub fn apply(&self, stage: &mut dyn Stage, node: Nid, caps: &Caps) -> Result<()> {
        stage.set(node, "corner_radius", Val::Num(self.radius))?;
        stage.set_effects(node, &self.effects(caps))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: Caps = Caps {
        shadow: true,
        inset_shadow: true,
        border: true,
        background: true,
        program: true,
        reduced_motion: false,
    };

    fn look() -> Look {
        let black = Rgba::new(0, 0, 0, 0x80);
        Look {
            radius: 12.0,
            background: Some(Rgba::new(30, 30, 30, 0xcc)),
            shadows: vec![
                Shadow {
                    offset_x: 0.0,
                    offset_y: 4.0,
                    blur: 16.0,
                    spread: 0.0,
                    colour: black,
                    inset: false,
                },
                Shadow {
                    offset_x: 0.0,
                    offset_y: 1.0,
                    blur: 0.0,
                    spread: 0.0,
                    colour: black,
                    inset: true,
                },
            ],
            borders: vec![Border {
                width: 1.0,
                offset: 0.0,
                colour: black,
                inset: true,
            }],
            blur: Some(Blur::default()),
        }
    }

    fn kinds(effects: &[Fx]) -> Vec<&'static str> {
        effects
            .iter()
            .map(|fx| match fx {
                Fx::Shadow { inset: false, .. } => "shadow",
                Fx::Shadow { inset: true, .. } => "inset",
                Fx::Border { .. } => "border",
                Fx::Background { .. } => "background",
                Fx::Blur(_) => "program",
            })
            .collect()
    }

    #[test]
    fn effects_come_in_the_compositors_paint_order() {
        assert_eq!(
            kinds(&look().effects(&ALL)),
            ["shadow", "program", "background", "inset", "border"]
        );
    }

    #[test]
    fn a_renderer_without_programs_gets_no_blur_and_the_look_is_flat() {
        let caps = Caps {
            program: false,
            ..ALL
        };
        assert_eq!(
            kinds(&look().effects(&caps)),
            ["shadow", "background", "inset", "border"]
        );
        assert!(look().is_flat(&caps));
        assert!(!look().is_flat(&ALL));
        assert!(
            !Look::default().is_flat(&caps),
            "a look that asks for no blur is never flat"
        );
    }

    #[test]
    fn a_renderer_that_draws_nothing_gets_an_empty_list() {
        assert!(look().effects(&Caps::default()).is_empty());
    }

    #[test]
    fn no_more_than_eight_of_a_kind() {
        let one = look().shadows[0];
        let many = Look {
            shadows: vec![one; 12],
            ..Look::default()
        };
        assert_eq!(many.effects(&ALL).len(), 8);
    }
}
