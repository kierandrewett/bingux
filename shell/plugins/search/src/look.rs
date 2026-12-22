//! The card's corners, outlines, shadows and the blur behind it, as the node's effects (`SearchOverlay.qml:984-1000`,
//! `PanelOutline.qml`, `PopupShadow.qml`), so that the buffer is the card and nothing more.

use bingux_shell_host::embed::chrome_look;
use bingux_shell_host::{Caps, Curve, Look, PopupMotion};
use bingux_ui::desktop::PopupChrome;
use bingux_ui::embed::Appearance;
use bingux_ui::style::Radius;
use bingux_ui::theme::Tokens;

/// The card's look in the palette the renderer allows: the same chrome as a popup card ([`chrome_look`], which turns the shadow token
/// into the compositor's node shadow for every surface alike) with the search card's radius (18).
pub fn card(appearance: &Appearance, flat: bool) -> Look {
    let accent = bingux_ui::theme::accent_named(&appearance.accent).unwrap_or("blue");
    let tokens = Tokens::new(accent, appearance.scheme, appearance.reduced_motion);
    let tokens = if flat {
        tokens.flat_desktop()
    } else {
        tokens.desktop()
    };
    Look {
        radius: f64::from(Radius::Search.px()),
        ..chrome_look(&PopupChrome::of(&tokens))
    }
}

/// How the application menu's card looks and moves on a renderer with `caps`: the chrome of every menu of the shell, which fades in
/// over 160 ms and out over 120 ms (`Theme.popupOpenMotion`, `Theme.popupCloseMotion`), with no shadow (the QML's menus set no
/// `windowShadow`). The renderer without `program` effects has no blur: the card takes the flat palette and every motion is off.
pub fn menu(appearance: &Appearance, caps: &Caps) -> (Look, Option<PopupMotion>, Appearance) {
    let flat = !caps.program;
    let mut appearance = appearance.clone();
    appearance.reduced_motion |= caps.reduced_motion || flat;
    let accent = bingux_ui::theme::accent_named(&appearance.accent).unwrap_or("blue");
    let access = bingux_ui::access::Access::current();
    let tokens = Tokens::with_access(
        accent,
        appearance.scheme,
        bingux_ui::access::Access {
            reduced_motion: appearance.reduced_motion,
            reduce_transparency: flat || access.reduce_transparency,
            ..access
        },
    );
    let chrome = PopupChrome::of(&tokens);
    // The QML's menus set no `windowShadow`.
    let look = Look {
        shadows: Vec::new(),
        ..chrome_look(&chrome)
    };
    let motion = (chrome.open_ms > 0 || chrome.close_ms > 0).then(|| PopupMotion {
        seconds: chrome.open_ms as f64 / 1000.0,
        curve: Curve::OutCubic,
        slide: 0.0,
        close: Some((chrome.close_ms as f64 / 1000.0, Curve::OutCubic)),
    });
    (look, motion, appearance)
}
