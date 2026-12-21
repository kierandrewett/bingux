//! The icon of an activated launcher row growing away (`SearchLaunchEffect.qml`).
//!
//! A copy of the row's icon is drawn over everything, centred where the row was clicked or on the icon itself, and grows to four
//! times its size while it fades out, over 260 ms along out cubic. It draws nothing under reduced motion. The owner places the
//! square it is drawn in ([`burst_edge`] across) and takes it away when the motion is over.

use freya::prelude::*;

use crate::component::ComponentName;

use super::search_row::{RowIcon, picture_of};
use crate::motion::use_tween_with;
use crate::style::*;
use crate::surface::use_tokens;

/// How many times its size the icon grows to (`SearchLaunchEffect.maximumScale`).
pub const BURST_SCALE: f32 = 4.0;

/// The side of the square a burst of an icon of `edge` pixels is drawn in.
pub fn burst_edge(edge: f32) -> f32 {
    edge * BURST_SCALE
}

/// An icon of `edge` pixels that grows and fades, in a square [`burst_edge`] across.
pub fn icon_burst(icon: RowIcon, edge: f32) -> IconBurst {
    IconBurst { icon, edge }
}

/// See [`icon_burst`].
#[derive(Clone, PartialEq)]
pub struct IconBurst {
    icon: RowIcon,
    edge: f32,
}

impl Component for IconBurst {
    fn render(&self) -> impl IntoElement {
        let tokens = use_tokens();
        let duration = DeskMotion::LaunchEffect.duration(&tokens);
        let progress = use_tween_with(
            0.0,
            1.0,
            duration,
            DeskMotion::LaunchEffect.curve().function(),
        );
        let side = burst_edge(self.edge);
        let size = self.edge * (1.0 + (BURST_SCALE - 1.0) * progress);
        let shown = if duration == 0 { 0.0 } else { 1.0 - progress };
        rect()
            .component("IconBurst")
            .width(Size::px(side))
            .height(Size::px(side))
            .opacity(shown)
            .tw(&tokens, &[center()])
            .child(picture_of(&self.icon, &tokens, size))
    }
}
