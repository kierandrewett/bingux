//! The popup card: the material of `ShellPopup.qml`, `PanelOutline.qml` and `PopupShadow.qml`.
//!
//! A card is a rounded translucent fill with a 1 px inner outline, a 1 px outer stroke in
//! black and a three-layer shadow, over a blurred backdrop. A host that places the card as a
//! node of the compositor wants those as node effects (a corner mask, a stroke, shadows, a
//! backdrop blur) and the tree to draw only the fill and the content; [`PopupChrome`] is that
//! description as plain data. A tree that draws everything itself (an app using the glass
//! look, a specimen in the taxonomy) uses [`popup_card`] with [`ChromeDraw::Tree`].

use freya::prelude::*;

use crate::component::ComponentName;

use super::paint;
use crate::style::desktop::{card_frame, space};
use crate::style::*;
use crate::surface::use_tokens;
use crate::theme::Tokens;

/// The pieces of a popup card, in plain numbers: what a host draws as node effects. Colours
/// are straight (not premultiplied) 8-bit red, green, blue and alpha.
#[derive(Clone, Debug, PartialEq)]
pub struct PopupChrome {
    /// The corner radius of the card and of the backdrop blur's mask: 20 px
    /// (`Theme.cardRadius`, `ShellPopup.cornerRadius`).
    pub radius: f32,
    /// The fill: [`DeskPaint::Popup`], translucent, or flat and opaque.
    pub surface: [u8; 4],
    /// The 1 px line just inside the card's edge: [`DeskPaint::Outline`]. It blends over what is
    /// behind the card, not over the fill (the fill stops 1 px inside it), so a host draws it as a
    /// node border over the backdrop; [`ChromeDraw::Host`] leaves that ring of the buffer clear.
    pub outline: [u8; 4],
    /// The 1 px stroke just outside it: [`DeskPaint::OuterOutline`]
    /// (`PanelOutline.qml`).
    pub outer_outline: [u8; 4],
    /// The shadow, outermost layer first; empty when flat ([`POPUP_SHADOW`]).
    pub shadows: Vec<ShadowLayer>,
    /// Whether the compositor blurs what is behind the card, under its corner mask. False when
    /// flat (`BackgroundEffect` is off in software mode).
    pub blur: bool,
    /// The inset of the content from the card's edge: 16 px (`Theme.popupPadding`).
    pub padding: f32,
    /// The card's width until its content asks for another: 320 px (`ShellPopup.popupWidth`).
    pub width: f32,
    /// How long the card takes to open and to close, 0 under reduced motion.
    pub open_ms: u64,
    pub close_ms: u64,
}

/// How far a card is revealed: the scale and the opacity to draw it at.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Reveal {
    pub scale: f32,
    pub opacity: f32,
}

fn bytes(colour: Color) -> [u8; 4] {
    [colour.r(), colour.g(), colour.b(), colour.a()]
}

impl PopupChrome {
    /// The card's chrome in `tokens` (`ShellPopup.qml`'s defaults).
    pub fn of(tokens: &Tokens) -> Self {
        let flat = tokens.reduce_transparency;
        Self {
            radius: Desk::CARD_RADIUS,
            surface: bytes(DeskPaint::Popup.color(tokens)),
            outline: bytes(DeskPaint::Outline.color(tokens)),
            outer_outline: bytes(DeskPaint::OuterOutline.color(tokens)),
            shadows: if flat {
                Vec::new()
            } else {
                POPUP_SHADOW.to_vec()
            },
            blur: !flat,
            padding: space::POPUP_PAD.fixed_px(),
            width: Dim::DeskPopup.px_in(SizeClass::Regular),
            open_ms: DeskMotion::PopupOpen.duration(tokens),
            close_ms: DeskMotion::PopupClose.duration(tokens),
        }
    }

    /// The chrome of the switcher's strip and the search card: the same card on
    /// [`DeskPaint::Overlay`], the more transparent surface, with the content 8 px in
    /// (`WindowSwitcher.qml:523-541`).
    pub fn overlay(tokens: &Tokens) -> Self {
        Self {
            surface: bytes(DeskPaint::Overlay.color(tokens)),
            padding: 8.0,
            ..Self::of(tokens)
        }
    }

    /// The chrome of a dialog (`ShellDialogCard.qml:415-423`): radius 24, [`DeskPaint::Bar`]'s
    /// fill, the inner outline and nothing else (no outer stroke, no shadow, no blur), the content
    /// 12 px in.
    pub fn dialog(tokens: &Tokens) -> Self {
        Self {
            radius: Desk::SHELL_RADIUS,
            surface: bytes(DeskPaint::Bar.color(tokens)),
            outer_outline: [0, 0, 0, 0],
            shadows: Vec::new(),
            blur: false,
            padding: 12.0,
            width: 420.0,
            ..Self::of(tokens)
        }
    }

    /// The chrome of a display label (`IdentifySurface.qml:242-255`): radius 24 on the popup's
    /// fill with both outlines, and neither shadow nor blur; the content 20 px in.
    pub fn display_label(tokens: &Tokens) -> Self {
        Self {
            radius: Desk::SHELL_RADIUS,
            shadows: Vec::new(),
            blur: false,
            padding: 20.0,
            ..Self::of(tokens)
        }
    }

    /// The chrome of the workspace change card (`WorkspaceChangeSurface.qml:46-70`): radius 24 on the popup's fill with both
    /// outlines, and neither shadow nor blur; the content 16 px in (`Theme.osdPadding`).
    pub fn workspace_change(tokens: &Tokens) -> Self {
        Self {
            padding: space::POPUP_PAD.fixed_px(),
            ..Self::display_label(tokens)
        }
    }

    /// How far out of the card's box its shadow reaches, in px: what a buffer drawn with the
    /// shadow must add on every side.
    pub fn shadow_reach(&self) -> f32 {
        self.shadows
            .iter()
            .map(|layer| layer.blur + layer.spread + layer.x.abs().max(layer.y.abs()))
            .fold(0.0, f32::max)
    }

    /// The card `elapsed` ms into opening (`ShellPopup.qml:141-157`): the scale and the opacity
    /// grow together from [`Desk::POPUP_INITIAL_SCALE`] and 0 along out cubic. Under reduced
    /// motion it is whole at once.
    pub fn open_at(&self, elapsed_ms: f32) -> Reveal {
        if self.open_ms == 0 {
            return Reveal {
                scale: 1.0,
                opacity: 1.0,
            };
        }
        let progress = DeskMotion::PopupOpen
            .curve()
            .at(elapsed_ms / self.open_ms as f32);
        Reveal {
            scale: Desk::POPUP_INITIAL_SCALE + (1.0 - Desk::POPUP_INITIAL_SCALE) * progress,
            opacity: progress,
        }
    }

    /// The card `elapsed` ms into closing (`ShellPopup.qml:159-166`): it keeps its size and
    /// fades out along out cubic.
    pub fn close_at(&self, elapsed_ms: f32) -> Reveal {
        if self.close_ms == 0 {
            return Reveal {
                scale: 1.0,
                opacity: 0.0,
            };
        }
        let progress = DeskMotion::PopupClose
            .curve()
            .at(elapsed_ms / self.close_ms as f32);
        Reveal {
            scale: 1.0,
            opacity: 1.0 - progress,
        }
    }
}

/// Who draws the card's corners, outlines and shadows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChromeDraw {
    /// The tree draws all of it: a rounded fill, both outlines and the shadow, which spill
    /// outside the card's box. For a window that has room round the card.
    Tree,
    /// The host draws it from [`PopupChrome`], so the tree paints a square fill edge to edge
    /// and the buffer stays tight to the card.
    Host,
}

/// A popup card around `content` (`ShellPopup.qml`): 320 px wide, the content 16 px from the
/// edge, clipped to the corners.
pub fn popup_card(content: impl Into<Element>) -> PopupCard {
    PopupCard {
        content: content.into(),
        draw: ChromeDraw::Tree,
        width: Dim::DeskPopup,
        width_px: None,
        height_px: None,
        surface: DeskPaint::Popup,
        padding: space::POPUP_PAD,
    }
}

/// See [`popup_card`].
#[derive(PartialEq)]
pub struct PopupCard {
    content: Element,
    draw: ChromeDraw,
    width: Dim,
    width_px: Option<f32>,
    height_px: Option<f32>,
    surface: DeskPaint,
    padding: Space,
}

impl PopupCard {
    pub fn draw(mut self, draw: ChromeDraw) -> Self {
        self.draw = draw;
        self
    }

    /// The card's width: [`Dim::DeskPopup`] by default.
    pub fn width(mut self, width: Dim) -> Self {
        self.width = width;
        self
    }

    /// The card's width in px, for a card that is as wide as its content wants (a menu's).
    pub fn width_px(mut self, width: f32) -> Self {
        self.width_px = Some(width);
        self
    }

    /// The card's height in px, for a card whose content is as tall as the card lets it be (a picker's grid): the content
    /// fills what the padding leaves. Without it the card is as tall as its content.
    pub fn height_px(mut self, height: f32) -> Self {
        self.height_px = Some(height);
        self
    }

    /// The surface: [`DeskPaint::Popup`] by default, [`DeskPaint::Overlay`] for the search and
    /// switcher cards, which are more transparent.
    pub fn surface(mut self, surface: DeskPaint) -> Self {
        self.surface = surface;
        self
    }

    /// The inset of the content from the card's edge: 16 px by default (`ShellPopup.contentPadding`;
    /// a menu's is 8).
    pub fn inset(mut self, padding: Space) -> Self {
        self.padding = padding;
        self
    }
}

impl Component for PopupCard {
    fn render(&self) -> impl IntoElement {
        let tokens = use_tokens();
        // The fill sits 1 px inside the frame, so the outline's ring is the only thing there:
        // it blends over what is behind the card, as `ShellPopup.qml`'s does. Drawn by a host,
        // the ring is left clear in the buffer for the host's border effect to blend over.
        // The inset is measured from the card's edge, as the QML's margin is: the fill's own
        // padding is that less the 1 px the outline takes.
        let inner = Space::new(
            self.padding.fixed_px() - space::EDGE.fixed_px(),
            self.padding.fixed_px() - space::EDGE.fixed_px(),
        );
        let fill = rect()
            .tw(
                &tokens,
                &[w_full(), p(inner), clip(), bg(paint(self.surface))],
            )
            .maybe(self.height_px.is_some(), |fill| {
                fill.tw(&tokens, &[h_full()])
            })
            .child(self.content.clone());
        let frame = rect().component("PopupCard").tw(&tokens, &[p(space::EDGE)]);
        let frame = match self.height_px {
            Some(height) => frame.height(Size::px(height)),
            None => frame,
        };
        let frame = match self.width_px {
            Some(width) => frame.width(Size::px(width)),
            None => frame.tw(&tokens, &[w(self.width)]),
        };
        match self.draw {
            ChromeDraw::Tree => card_frame(frame, &tokens, Desk::CARD_RADIUS).child(fill.tw(
                &tokens,
                &[rounded_by(Radius::Overlay, -space::EDGE.fixed_px())],
            )),
            ChromeDraw::Host => frame.child(fill),
        }
    }
}
