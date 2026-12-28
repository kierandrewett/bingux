//! What the dock's tiles and the window switcher's headers share of their badges: the cut an icon takes round one
//! (`AppIcon.qml:67-100`, the `badgeMask` of `DockBadge.cutoutMargin` clearance round each badge) and how wide a badge that holds
//! text is.

use freya::prelude::*;

use crate::controls::path_label::text_width_at;
use crate::controls::text_width;
use crate::typography::TextStyle;

/// The cut that clears the icon round a badge whose box is `width` by `height` at `left`, `top` in the icon, and `margin` past each
/// edge (`DockBadge.cutoutMargin`), as strong as the badge is visible.
pub(super) fn badge_cut(
    (left, top): (f32, f32),
    (width, height): (f32, f32),
    margin: f32,
    strength: f32,
) -> CutOut {
    CutOut {
        x: left - margin,
        y: top - margin,
        width: width + margin * 2.0,
        height: height + margin * 2.0,
        radius: height / 2.0 + margin,
        strength,
    }
}

/// How wide a badge is that holds `text` in `style` with `padding` in all: as wide as the drawn text, at least `least` (a circle).
/// The text is measured as the label draws it, at `size` or, with none, at the style's own. Before the engine has its fonts there is
/// nothing to measure and the badge is the circle.
pub(super) fn text_badge_width(
    text: &str,
    style: TextStyle,
    size: Option<f32>,
    padding: f32,
    least: f32,
) -> f32 {
    let width = match size {
        Some(size) => text_width_at(text, style, size),
        None => Some(text_width(text, style)),
    };
    width.map_or(least, |width| (width + padding).max(least))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::style::desktop::DESK_TEXT_STRONG;

    #[test]
    fn a_badge_is_as_wide_as_its_measured_text_and_at_least_a_circle() {
        let width = |text: &str| text_badge_width(text, DESK_TEXT_STRONG, Some(8.0), 0.0, 12.0);
        assert_eq!(width("1"), 12.0, "a digit is narrower than the circle");
        assert!(
            width("99+") > 12.0,
            "three characters are wider: {}",
            width("99+")
        );
        assert!(width("99+") > width("99"), "and a plus adds to two digits");
        let measured = text_width_at("99+", DESK_TEXT_STRONG, 8.0).expect("the fonts are there");
        assert_eq!(width("99+"), measured.max(12.0));
        assert_eq!(
            text_badge_width("99+", DESK_TEXT_STRONG, Some(8.0), 12.0, 12.0),
            measured + 12.0
        );
    }

    #[test]
    fn the_docks_count_badge_grows_with_its_text_past_the_circle() {
        let style = crate::desktop::count::count_style();
        let wide = |text: &str| text_badge_width(text, style, None, 12.0, 24.0);
        assert_eq!(
            wide("7"),
            24.0,
            "a digit and its padding fit the 24 px circle"
        );
        assert!(
            wide("99+") > 24.0,
            "three characters do not: {}",
            wide("99+")
        );
    }

    #[test]
    fn the_cut_reaches_the_margin_past_each_edge() {
        let cut = badge_cut((10.0, 4.0), (20.0, 12.0), 1.0, 0.5);
        assert_eq!(
            (cut.x, cut.y, cut.width, cut.height),
            (9.0, 3.0, 22.0, 14.0)
        );
        assert_eq!((cut.radius, cut.strength), (7.0, 0.5));
    }
}
