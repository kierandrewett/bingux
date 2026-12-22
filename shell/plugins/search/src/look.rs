//! The card's corners, outlines, shadows and the blur behind it, as the node's effects (`SearchOverlay.qml:984-1000`,
//! `PanelOutline.qml`, `PopupShadow.qml`), so that the buffer is the card and nothing more.

use bingux_shell_host::embed::{chrome_look, menu_tokens};
use bingux_shell_host::{Caps, Curve, Look, PopupMotion};
use bingux_ui::desktop::PopupChrome;
use bingux_ui::embed::Appearance;
use bingux_ui::style::Radius;
use bingux_ui::theme::Tokens;

/// The card's look in the scheme and accent of `appearance` and the palette the renderer allows: the same chrome as a popup card
/// ([`chrome_look`], which turns the shadow token into the compositor's node shadow for every surface alike) with the search card's
/// radius (18). The card's content keeps its node in it as the appearance changes ([`bingux_shell_host::embed::EmbedContent::follow_look`]).
pub fn card(appearance: &Appearance, caps: &Caps) -> Look {
    let accent = bingux_ui::theme::accent_named(&appearance.accent).unwrap_or("blue");
    let tokens = Tokens::new(accent, appearance.scheme, appearance.reduced_motion);
    let tokens = if caps.program {
        tokens.desktop()
    } else {
        tokens.flat_desktop()
    };
    Look {
        radius: f64::from(Radius::Search.px()),
        ..chrome_look(&PopupChrome::of(&tokens))
    }
}

/// How the application menu's card moves: it fades in over 160 ms and out over 120 ms (`Theme.popupOpenMotion`,
/// `Theme.popupCloseMotion`), and not at all when motion is off.
pub fn menu_motion(appearance: &Appearance, caps: &Caps) -> Option<PopupMotion> {
    let chrome = PopupChrome::of(&menu_tokens(appearance, caps));
    (chrome.open_ms > 0 || chrome.close_ms > 0).then(|| PopupMotion {
        seconds: chrome.open_ms as f64 / 1000.0,
        curve: Curve::OutCubic,
        slide: 0.0,
        close: Some((chrome.close_ms as f64 / 1000.0, Curve::OutCubic)),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const GPU: Caps = Caps {
        shadow: true,
        inset_shadow: true,
        border: true,
        background: true,
        program: true,
        reduced_motion: false,
    };

    /// `SearchOverlay.qml:940-943`: a `BackgroundEffect` on the card with the card's radius, which `BackgroundEffect.qml` turns
    /// on whenever the renderer is not the software one. The card blurs the wallpaper behind its translucent fill.
    #[test]
    fn the_card_blurs_the_backdrop_under_its_corners_on_a_gpu_renderer() {
        let look = card(&Appearance::default(), &GPU);
        assert!(
            look.blur.is_some(),
            "the card asks the compositor to blur behind it"
        );
        assert_eq!(
            look.radius, 18.0,
            "the blur is masked by the card's own corners"
        );
        assert!(!look.is_flat(&GPU));
        assert_eq!(look.shadows.len(), 3, "and casts the popup shadow");
    }

    /// `BackgroundEffect.qml:15`: `enabled: requested && !Theme.softwareRendering`, and the card takes the flat palette.
    #[test]
    fn the_card_has_no_blur_and_no_shadow_on_the_software_renderer() {
        let software = Caps::default();
        let look = card(&Appearance::default(), &software);
        assert!(look.blur.is_none());
        assert!(look.shadows.is_empty());
    }
}
