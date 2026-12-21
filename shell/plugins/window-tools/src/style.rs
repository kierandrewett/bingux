//! How a card looks on the renderer the compositor has: its node effects, and the appearance the roots are made with.

use bingux_shell_host::embed::chrome_look;
use bingux_shell_host::{Caps, Look};
use bingux_ui::access::Access;
use bingux_ui::desktop::PopupChrome;
use bingux_ui::embed::Appearance;
use bingux_ui::theme::{Scheme, Tokens, accent_named};

/// What the renderer decided.
pub struct Style {
    /// A popup card's node effects: its corners, the 1 px outline inside the edge, the 1 px black stroke outside it and the blur
    /// behind (`ShellPopup.qml`, `PanelOutline.qml`). No shadow: the QML's menus set no `windowShadow`.
    pub look: Look,
    /// The renderer draws no `program` effects, so no blur: cards take the flat palette (opaque, `Theme.flatSurfaces`) and every
    /// motion is off, as the QML does under software rendering.
    pub flat: bool,
    /// The appearance the roots are made with: the one asked for, with motion off when the compositor, the environment or a flat
    /// renderer says so.
    pub appearance: Appearance,
}

/// The style of a popup card on a renderer with `caps`, for `appearance`.
pub fn card_style(appearance: &Appearance, caps: &Caps) -> Style {
    let flat = !caps.program;
    let mut appearance = appearance.clone();
    appearance.reduced_motion |= caps.reduced_motion || flat;
    let access = Access::current();
    let tokens = Tokens::with_access(
        accent_named(&appearance.accent).unwrap_or("blue"),
        appearance.scheme,
        Access {
            reduced_motion: appearance.reduced_motion,
            reduce_transparency: flat || access.reduce_transparency,
            ..access
        },
    );
    let mut look = chrome_look(&PopupChrome::of(&tokens));
    look.shadows.clear();
    Style {
        look,
        flat,
        appearance,
    }
}

/// The tokens a free card (a dialog, a label, a hint) is drawn with: the dark ones, or the flat ones on a renderer with no blur.
pub fn card_tokens(caps: &Caps) -> Tokens {
    let tokens = Tokens::new("blue", Scheme::PreferDark, false);
    if caps.program {
        tokens
    } else {
        tokens.flat_desktop()
    }
}
