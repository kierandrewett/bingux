//! A window that plays the motions of bingux-ui by itself, for measuring how they run in an application window.
//!
//! ```sh
//! cargo build --release --example motion_probe --features winit
//! BINGUX_ANIM_LOG=/tmp/anim.log BINGUX_FRAME_STATS=1 target/release/examples/motion_probe
//! ```
//!
//! Every 1.5 seconds the page of a month grid slides to the next month ([`slide_pages`], the month slide of the shell's calendar) and
//! a revealed block opens or closes ([`reveal`]). With `BINGUX_ANIM_LOG` every step of the animation clock is logged, and with
//! `BINGUX_FRAME_STATS` the time each frame spends in layout, render and present is printed once a second. The window is a
//! Wayland client like every application, so its frames are paced by the compositor's frame callbacks.

use std::time::Duration;

use bingux_ui::motion::{reveal, slide_pages};
use bingux_ui::prelude::*;
use bingux_ui::style::*;
use bingux_ui::theme::{SharedTokens, load_tokens};
use bingux_ui::typography;
use freya::prelude::*;

/// How often the probe starts its motions.
const EVERY: Duration = Duration::from_millis(1500);

fn main() {
    Application::new("bingux-motion-probe")
        .title("Motion probe")
        .size(520.0, 520.0)
        .borderless()
        .run(|| Root);
}

/// The window root: it provides the tokens the window host reads.
#[derive(PartialEq)]
struct Root;

impl Component for Root {
    fn render(&self) -> impl IntoElement {
        let tokens = load_tokens();
        let shared = use_hook(move || SharedTokens(State::create(tokens)));
        use_provide_root_context(move || shared);
        let tokens = *shared.0.read();
        let _ = use_init_theme(|| bingux_ui::theme::freya_theme(&tokens));
        WindowHost::new(OverlayHost::new(Page))
    }
}

#[derive(PartialEq)]
struct Page;

impl Component for Page {
    fn render(&self) -> impl IntoElement {
        Screen::new(
            HeaderBar::new("Motion probe")
                .slim(true)
                .trailing(WindowControls),
        )
        .content(Motions)
    }
}

/// A month grid of 42 days that slides, and a block that opens and closes, on a timer.
#[derive(PartialEq)]
struct Motions;

impl Component for Motions {
    fn render(&self) -> impl IntoElement {
        let tokens = use_tokens();
        let mut month = use_state(|| 0_u64);
        let mut open = use_state(|| false);
        use_hook(move || {
            spawn(async move {
                loop {
                    timer(EVERY).await;
                    month.set(month() + 1);
                    open.set(!open());
                }
            });
        });
        let page = month();
        let grid = rect()
            .tw(&tokens, &[flex_col(), w_full()])
            .height(Size::px(240.0))
            .children((0..6).map(|row| {
                rect()
                    .tw(&tokens, &[flex_row(), w_full(), grow_children()])
                    .children((0..7).map(move |column| {
                        rect()
                            .width(Size::flex(1.0))
                            .height(Size::px(40.0))
                            .tw(&tokens, &[center()])
                            .child(styled_label(
                                typography::BODY,
                                format!("{}", (page * 3 + row * 7 + column) % 31 + 1),
                            ))
                            .into_element()
                    }))
                    .into_element()
            }));
        vstack(S3)
            .child(rect().width(Size::px(336.0)).child(slide_pages(page, grid)))
            .child(reveal(
                open(),
                rect()
                    .width(Size::px(336.0))
                    .height(Size::px(120.0))
                    .tw(&tokens, &[bg(Paint::Accent)]),
            ))
    }
}
