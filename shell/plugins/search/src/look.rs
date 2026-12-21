//! The card's corners, outlines, shadows and the blur behind it, as the node's effects (`SearchOverlay.qml:984-1000`,
//! `PanelOutline.qml`, `PopupShadow.qml`), so that the buffer is the card and nothing more.

use bingux_shell_host::{Blur, Border, Caps, Curve, Look, PopupMotion, Rgba, Shadow};
use bingux_ui::desktop::PopupChrome;
use bingux_ui::embed::Appearance;
use bingux_ui::style::Radius;
use bingux_ui::theme::Tokens;

/// What the compositor's node shadow needs to look like the QML's `RectangularShadow` for the same layers (`PopupShadow.qml:11-34`):
/// its `blur` and its `opacity` read stronger and wider than Qt's. Measured on a gles session with the reference wallpaper: the
/// luminance profile under the empty card's bottom edge, 4 to 95 px out, against the reference session's; the layers as the QML
/// lists them gave a squared error of 626 (the edge at 11 against the reference's 18 on a backdrop of 36); a sweep of the two
/// factors gave 15.7 at these values and 30.8 or more at the other pairs tried.
const SHADOW_OPACITY: f32 = 0.55;
const SHADOW_BLUR: f64 = 0.6;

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
                blur: f64::from(layer.blur) * SHADOW_BLUR,
                spread: f64::from(layer.spread),
                colour: Rgba::new(
                    0,
                    0,
                    0,
                    (layer.opacity * SHADOW_OPACITY * 255.0).round() as u8,
                ),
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
    let look = Look {
        radius: f64::from(chrome.radius),
        background: None,
        shadows: Vec::new(),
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
    };
    let motion = (chrome.open_ms > 0 || chrome.close_ms > 0).then(|| PopupMotion {
        seconds: chrome.open_ms as f64 / 1000.0,
        curve: Curve::OutCubic,
        slide: 0.0,
        close: Some((chrome.close_ms as f64 / 1000.0, Curve::OutCubic)),
    });
    (look, motion, appearance)
}
