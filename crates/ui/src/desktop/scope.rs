//! The desktop's scope: the density and the palette it is pinned to, and a stand-in for the wallpaper.

use freya::prelude::*;

use super::paint;
use crate::style::*;
use crate::surface::use_tokens;
use crate::theme::SharedTokens;

/// Draws `child` as the shell does: at the desktop's one density, in the desktop's one palette.
///
/// The sizes are fixed (a 32 px bar, a 36 px switch row), and bingux-ui's size class grows
/// controls for a finger: a touch on a laptop's screen would otherwise make the bar and every
/// popup taller. Everything below this scope reads the regular class and a mouse, whatever the
/// window did.
///
/// The colours are `Theme.qml`'s, which has one set of surfaces, the dark one, in every GNOME
/// colour scheme; the scheme changes only the accent (`accentColorFor`: the GNOME accent, lifted
/// 22 % towards white under `prefer-dark`). Below this scope [`Tokens::desktop`] is what
/// [`use_tokens`] gives: the surfaces dark whatever scheme the window or the session is in, and
/// the accent as the QML computes it for that scheme. It follows the window's accent and scheme
/// as they change. An app keeps its own scheme everywhere outside the scope.
///
/// [`Tokens::desktop`]: crate::theme::Tokens::desktop
pub fn desktop_scope(child: impl Into<Element>) -> DesktopScope {
    DesktopScope {
        child: child.into(),
    }
}

/// See [`desktop_scope`].
#[derive(PartialEq)]
pub struct DesktopScope {
    child: Element,
}

impl Component for DesktopScope {
    fn render(&self) -> impl IntoElement {
        use_provide_context(|| WindowDensity::new(SizeClass::Regular, PointerKind::Mouse));
        let window = use_consume::<SharedTokens>();
        let mut own = use_hook(|| State::create(window.0.peek().desktop()));
        use_side_effect(move || {
            own.set_if_modified(window.0.read().desktop());
        });
        use_provide_context(|| SharedTokens(own));
        rect().child(self.child.clone())
    }
}

/// A stand-in for the wallpaper behind glass ([`DeskPaint::Stage`]): a specimen of a bar, a
/// card or a tooltip is shown on it, so its translucent fill reads as it does in the shell
/// and not against a white page. It holds `child` with `margin` of room all round.
pub fn stage(child: impl Into<Element>) -> Stage {
    Stage {
        child: child.into(),
        margin: S4,
    }
}

/// See [`stage`].
#[derive(PartialEq)]
pub struct Stage {
    child: Element,
    margin: Space,
}

impl Stage {
    /// The room round the child.
    pub fn room(mut self, margin: Space) -> Self {
        self.margin = margin;
        self
    }
}

impl Component for Stage {
    fn render(&self) -> impl IntoElement {
        let tokens = use_tokens();
        rect()
            .tw(
                &tokens,
                &[
                    w_full(),
                    p(self.margin),
                    bg(paint(DeskPaint::Stage)),
                    rounded(Radius::Card),
                ],
            )
            .child(self.child.clone())
    }
}

/// `child` under the flat palette of software rendering ([`Tokens::flat_desktop`]): opaque
/// surfaces, no shadow and no blur, and no motion. A host whose renderer cannot blur wraps its
/// whole tree in this, as `Theme.qml` switches on `softwareRendering`; a specimen shows the
/// two looks side by side. It is [`desktop_scope`] with the flat palette, in either order, and
/// follows the window's accent and scheme as they change.
///
/// It pins the same density as [`desktop_scope`], so a host chooses one of the two by its renderer
/// and needs no other. (An `EmbedRoot` pins the density for every root it
/// makes and for the popups that grow from it, whatever scope the tree has.)
///
/// [`Tokens::flat_desktop`]: crate::theme::Tokens::flat_desktop
pub fn flat_desktop_scope(child: impl Into<Element>) -> FlatDesktopScope {
    FlatDesktopScope {
        child: child.into(),
    }
}

/// See [`flat_desktop_scope`].
#[derive(PartialEq)]
pub struct FlatDesktopScope {
    child: Element,
}

impl Component for FlatDesktopScope {
    fn render(&self) -> impl IntoElement {
        use_provide_context(|| WindowDensity::new(SizeClass::Regular, PointerKind::Mouse));
        let window = use_consume::<SharedTokens>();
        let mut own = use_hook(|| State::create(window.0.peek().desktop().flat_desktop()));
        use_side_effect(move || {
            own.set_if_modified(window.0.read().desktop().flat_desktop());
        });
        use_provide_context(|| SharedTokens(own));
        rect().child(self.child.clone())
    }
}
