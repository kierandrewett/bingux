//! The card's corners, outlines, shadows and the blur behind it, as the node's effects (`SearchOverlay.qml:984-1000`,
//! `PanelOutline.qml`, `PopupShadow.qml`), so that the buffer is the card and nothing more.

use bingux_shell_host::{Blur, Border, Look, Rgba, Shadow};
use bingux_ui::desktop::PopupChrome;
use bingux_ui::embed::Appearance;
use bingux_ui::style::Radius;
use bingux_ui::theme::Tokens;

fn colour(bytes: [u8; 4]) -> Rgba {
    Rgba::new(bytes[0], bytes[1], bytes[2], bytes[3])
}

/// The card's look in the palette the renderer allows: the same chrome as a popup card with the search card's radius (18).
pub fn card(appearance: &Appearance, flat: bool) -> Look {
    let accent = bingux_ui::theme::accent_named(&appearance.accent).unwrap_or("blue");
    let tokens = Tokens::new(accent, appearance.scheme, appearance.reduced_motion);
    let tokens = if flat {
        tokens.flat_desktop()
    } else {
        tokens.desktop()
    };
    let chrome = PopupChrome::of(&tokens);
    Look {
        radius: f64::from(Radius::Search.px()),
        background: None,
        shadows: chrome
            .shadows
            .iter()
            .map(|layer| Shadow {
                offset_x: f64::from(layer.x),
                offset_y: f64::from(layer.y),
                blur: f64::from(layer.blur),
                spread: f64::from(layer.spread),
                colour: Rgba::new(0, 0, 0, (layer.opacity * 255.0).round() as u8),
                inset: false,
            })
            .collect(),
        borders: vec![
            Border {
                width: 1.0,
                offset: 0.0,
                colour: colour(chrome.outline),
                inset: true,
            },
            Border {
                width: 1.0,
                offset: 0.0,
                colour: colour(chrome.outer_outline),
                inset: false,
            },
        ],
        blur: chrome.blur.then(Blur::default),
    }
}
