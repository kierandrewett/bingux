//! A window whose header holds only its title and the window buttons: the slim header bar, over an empty page.
//!
//! ```sh
//! cargo build --example title_only
//! ```
//!
//! It is the window `tests/desktop/parity-window-frames.py` puts beside the titlebar the compositor draws for a program that has
//! none of its own: the two are made of the same `HeaderBar::new(title).slim(true)` with `WindowControls` in a `Screen`, so they
//! should match to the pixel. The title is the first argument (`Terminal` by default).
//!
//! The window is 760 px wide, more than [`bingux_ui::theme::NARROW_BELOW`]: a narrower bingux-ui window is a phone's and draws the
//! compact density (a 44 px slim bar), where a frame the compositor draws is always the desktop's regular one (32 px).

use bingux_ui::prelude::*;
use bingux_ui::theme::{SharedTokens, load_tokens};
use freya::prelude::*;

fn main() {
    let title = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "Terminal".to_owned());
    Application::new("bingux-title-only")
        .title(title.clone())
        .size(760.0, 420.0)
        .borderless()
        .run(move || Root(title.clone()));
}

/// The window root: it provides the tokens the window host reads.
#[derive(PartialEq)]
struct Root(String);

impl Component for Root {
    fn render(&self) -> impl IntoElement {
        let tokens = load_tokens();
        let shared = use_hook(move || SharedTokens(State::create(tokens)));
        use_provide_root_context(move || shared);
        let tokens = *shared.0.read();
        let _ = use_init_theme(|| bingux_ui::theme::freya_theme(&tokens));
        WindowHost::new(OverlayHost::new(Page(self.0.clone())))
    }
}

#[derive(PartialEq)]
struct Page(String);

impl Component for Page {
    fn render(&self) -> impl IntoElement {
        Screen::new(
            HeaderBar::new(self.0.clone())
                .slim(true)
                .trailing(WindowControls),
        )
        .content(rect())
    }
}
