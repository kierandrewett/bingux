//! The card's corners, outlines, shadows and the blur behind it, as the node's effects (`SearchOverlay.qml:984-1000`,
//! `PanelOutline.qml`, `PopupShadow.qml`), so that the buffer is the card and nothing more.

use bingux_shell_host::Look;
use bingux_shell_host::embed::chrome_look;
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
