//! How a card is drawn on the renderer the compositor has: the appearance the roots are made with, and the tokens a free card's chrome comes from.

use bingux_shell_host::Caps;
use bingux_ui::embed::Appearance;
use bingux_ui::theme::{Tokens, accent_named};

/// What the renderer decided that does not follow the desktop's appearance.
pub struct Style {
    /// The renderer draws no `program` effects, so no blur: cards take the flat palette (opaque, `Theme.flatSurfaces`) and every
    /// motion is off, as the QML does under software rendering.
    pub flat: bool,
    /// The appearance the roots are made with (`EmbedContent::new` gives them the scheme and accent the desktop has): with
    /// motion off when the compositor, the environment or a flat renderer says so.
    pub appearance: Appearance,
}

/// The style of a popup card on a renderer with `caps`.
pub fn card_style(caps: &Caps) -> Style {
    let flat = !caps.program;
    let mut appearance = Appearance::default();
    appearance.reduced_motion |= caps.reduced_motion || flat;
    Style { flat, appearance }
}

/// The tokens a free card (a dialog, a label, a hint) takes its chrome from: the desktop's scheme and accent, or the flat ones on a
/// renderer with no blur.
pub fn card_tokens(appearance: &Appearance, caps: &Caps) -> Tokens {
    let tokens = Tokens::new(
        accent_named(&appearance.accent).unwrap_or("blue"),
        appearance.scheme,
        false,
    );
    if caps.program {
        tokens
    } else {
        tokens.flat_desktop()
    }
}
