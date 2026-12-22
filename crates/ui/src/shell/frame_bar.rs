//! The titlebar of a window the compositor frames: the look of a [`HeaderBar`](crate::shell::HeaderBar) with
//! [`WindowControls`](crate::shell::WindowControls), for a window that has no bingux-ui tree of its own to draw one in.
//!
//! A program that draws no window of its own (a foot terminal, a GTK program without client-side decorations) gets its titlebar
//! from the compositor. The compositor draws no UI: a plugin hands it pictures. This module says what the pictures are and where
//! they go, so that the frame looks as the titlebar of a bingux-ui window does, in both colour schemes, at any scale, with the
//! same height, title type, buttons, spacing, hover and pressed layers:
//!
//! * [`FrameMetrics`] and [`FrameLayout`] are numbers: where the title and the three buttons sit on a bar of a given width. They
//!   hold no drawing, so a host that places nodes reads them without a renderer.
//! * [`FramePart`] is one picture of the bar: its fill, a title, or one button in one state. Each is an element that fills the
//!   box it is given ([`FramePart::element`]) and is drawn once for every look, then reused by every window that shows it: a
//!   resize moves the pictures and paints none (the fill is one pixel wide and is stretched over the bar).
//! * [`FrameBar`] is the whole bar in one tree, for the taxonomy and for tests that compare it with a header bar. It lays the same
//!   parts out with the same [`FrameLayout`].
//!
//! What the frame has that a header bar does not is the look of a window that is not the active one: its title and glyphs are in
//! the muted ink. A header bar of an application does not dim, because a window knows nothing of the focus of the others; the
//! compositor does.
//!
//! The bar is [`FrameMetrics::bar`] tall (the header's 48 px) and a hairline under it ([`FrameMetrics::hairline`]), the line a
//! [`Screen`](crate::shell::Screen) draws where its chrome meets the content. The window's content starts under both.

use freya::prelude::*;

use crate::component::ComponentName;
use crate::controls::path_label::text_width_at;
use crate::icons::Icon;
use crate::shell::window::{header_title, window_control_face};
use crate::style::*;
use crate::surface::use_tokens;
use crate::typography::{EMPHASIS, Ink};

/// A window button of the frame bar, left to right.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FrameButton {
    Minimise,
    /// Maximises; on a maximised window it is the restore button.
    Maximise,
    Close,
}

impl FrameButton {
    /// The three buttons in the order they sit on the bar.
    pub const ALL: [FrameButton; 3] = [
        FrameButton::Minimise,
        FrameButton::Maximise,
        FrameButton::Close,
    ];

    fn icon(self, maximised: bool) -> Icon {
        match self {
            FrameButton::Minimise => Icon::WindowMinimize,
            FrameButton::Maximise if maximised => Icon::WindowRestore,
            FrameButton::Maximise => Icon::WindowMaximize,
            FrameButton::Close => Icon::WindowClose,
        }
    }

    /// The icon theme's name of the button's glyph, which a host gives its node as the label for a screen reader or a test to
    /// find: the maximise button of a maximised window is `window-restore-symbolic`.
    pub fn icon_name(self, maximised: bool) -> &'static str {
        match self {
            FrameButton::Minimise => "window-minimize-symbolic",
            FrameButton::Maximise if maximised => "window-restore-symbolic",
            FrameButton::Maximise => "window-maximize-symbolic",
            FrameButton::Close => "window-close-symbolic",
        }
    }

    /// Close lights red under the pointer; the others take the hover layer.
    pub fn is_danger(self) -> bool {
        self == FrameButton::Close
    }
}

/// How the pointer is on a button.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum FrameButtonState {
    #[default]
    Rest,
    /// The pointer is over the button.
    Hovered,
    /// The pointer is over the button and its primary button is held down.
    Pressed,
}

/// One picture of the frame bar. Equal parts draw equal pictures in the same colour scheme and at the same scale, so a host keeps
/// one picture for each and shares it between windows.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum FramePart {
    /// The bar's fill and the hairline under it: [`FrameMetrics::height`] tall, and the same on every row across, so a host draws
    /// it one pixel wide and stretches it over the bar.
    Fill,
    /// The title on one line, ellipsised and centred in the box it is given, in the bar's height.
    Title { text: String, active: bool },
    /// One window button in a square [`FrameMetrics::target`] wide, its circle in the middle.
    Button {
        button: FrameButton,
        /// The window is maximised: the maximise button is the restore button.
        maximised: bool,
        active: bool,
        state: FrameButtonState,
    },
}

impl FramePart {
    /// The part as an element that fills the box it is put in.
    pub fn element(&self) -> Element {
        PartView(self.clone()).into()
    }
}

#[derive(PartialEq)]
struct PartView(FramePart);

impl Component for PartView {
    fn render(&self) -> impl IntoElement {
        let tokens = use_tokens();
        match &self.0 {
            FramePart::Fill => {
                // The bar is the chrome tone and the hairline under it lies over the content's colour, as a screen draws where its
                // chrome meets the content. Both are as tall as the desktop's regular header says, whatever density the tree is
                // asked at: a host that draws a picture of the part gives it exactly [`FrameMetrics::height`].
                let metrics = FrameMetrics::desktop();
                rect()
                    .component("FrameFill")
                    .tw(&tokens, &[w_full(), h_full(), flex_col()])
                    .child(
                        rect()
                            .width(Size::fill())
                            .height(Size::px(metrics.bar))
                            .tw(&tokens, &[bg(Paint::Sidebar)]),
                    )
                    .child(
                        rect()
                            .width(Size::fill())
                            .height(Size::px(metrics.hairline))
                            .tw(&tokens, &[bg(Paint::Bg)])
                            .child(rect().tw(&tokens, &[w_full(), h_full(), bg(Paint::Separator)])),
                    )
            }
            // A title and a button are drawn on the bar's own tone, so a picture of one is opaque and is what the bar shows where it
            // lies. A root draws its window's backdrop (black) behind anything it does not cover, so a part with no fill of its own
            // would be a black box over the bar.
            FramePart::Title { text, active } => {
                let ink = if *active { Ink::Text } else { Ink::Muted };
                rect()
                    .component("FrameTitle")
                    .tw(
                        &tokens,
                        &[
                            w_full(),
                            h_full(),
                            flex_row(),
                            items(Align::Center),
                            bg(Paint::Sidebar),
                        ],
                    )
                    .child(header_title(&tokens, EMPHASIS.in_ink(ink), text.clone()))
            }
            FramePart::Button {
                button,
                maximised,
                active,
                state,
            } => rect()
                .component("FrameButton")
                .tw(&tokens, &[w_full(), h_full(), center(), bg(Paint::Sidebar)])
                .child(window_control_face(
                    &tokens,
                    button.icon(*maximised),
                    button.is_danger(),
                    *state != FrameButtonState::Rest,
                    *state == FrameButtonState::Pressed,
                    *active,
                )),
        }
    }
}

/// The numbers of the frame bar, in logical pixels, from the header bar's own tokens.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FrameMetrics {
    /// The bar's height: [`Dim::Header`].
    pub bar: f32,
    /// The hairline under the bar: [`Dim::Hairline`].
    pub hairline: f32,
    /// The room between the last button and the bar's right edge: [`S2`].
    pub pad: f32,
    /// A window button's circle: [`Dim::WindowControl`].
    pub button: f32,
    /// What a hand presses of a window button, a square round its circle: [`Dim::WindowControlTarget`].
    pub target: f32,
    /// The room between two buttons, and between the controls and a title: [`S1`].
    pub gap: f32,
    /// The room before a title that starts the bar: [`S3`].
    pub start: f32,
}

/// Where the title and the buttons sit on a bar of one width: a box for each, in the bar's coordinates, top left first.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FrameLayout {
    /// The bar's width.
    pub width: f32,
    /// The bar and its hairline: where the window's content starts.
    pub height: f32,
    /// The title's box `(x, width)`, [`FrameMetrics::bar`] tall from the top of the bar; `None` with no title or no room for one.
    pub title: Option<(f32, f32)>,
    /// The `(x, y)` of the square [`FrameMetrics::target`] box of each button, in the order of [`FrameButton::ALL`].
    pub buttons: [(f32, f32); 3],
}

impl FrameMetrics {
    /// The numbers at the desktop's regular density, which every window the compositor frames is drawn at.
    pub fn desktop() -> Self {
        let class = SizeClass::Regular;
        Self {
            bar: Dim::Header.px_in(class),
            hairline: Dim::Hairline.px_in(class),
            pad: S2.px_in(class),
            button: Dim::WindowControl.px_in(class),
            target: Dim::WindowControlTarget.px_in(class),
            gap: S1.px_in(class),
            start: S3.px_in(class),
        }
    }

    /// The bar and its hairline: the room a window's layout leaves above its content.
    pub fn height(&self) -> f32 {
        self.bar + self.hairline
    }

    /// How wide the three buttons are together: their circles and the gaps between them.
    pub fn cluster(&self) -> f32 {
        3.0 * self.button + 2.0 * self.gap
    }

    /// How wide `title` is on one line in the bar's title type, as the bar draws it at the desktop's regular density. It needs no
    /// tree: the plugin that places the frames measures titles in a callback of the compositor.
    pub fn title_width(&self, title: &str) -> f32 {
        text_width_at(title, EMPHASIS, EMPHASIS.size.px_in(SizeClass::Regular))
    }

    /// Places the title and the buttons on a bar `width` wide for a title that is `natural` wide ([`title_width`](Self::title_width)).
    ///
    /// The title is centred on the bar and keeps clear of the buttons on both sides. A title too long for that is laid from the
    /// start of the bar, in the room before the buttons, as a header bar does it, and is cut with an ellipsis to fit.
    pub fn layout(&self, width: f32, natural: f32) -> FrameLayout {
        let first = width - self.pad - self.cluster();
        let across = (self.target - self.button) / 2.0;
        let buttons = std::array::from_fn(|at| {
            (
                first + at as f32 * (self.button + self.gap) - across,
                (self.bar - self.target) / 2.0,
            )
        });
        let natural = natural.ceil();
        let title = (natural > 0.0)
            .then(|| self.place_title(width, natural))
            .flatten();
        FrameLayout {
            width,
            height: self.height(),
            title,
            buttons,
        }
    }

    fn place_title(&self, width: f32, natural: f32) -> Option<(f32, f32)> {
        // The title is centred on the bar and clear of the buttons on both sides.
        let inset = self.cluster() + self.pad + self.gap;
        let content = (width - 2.0 * self.pad).max(0.0);
        let centred = (content - 2.0 * inset).max(0.0);
        // The room before the buttons, from the bar's start, when it would give the title more.
        let from_start = (content - self.cluster() - 2.0 * self.pad).max(0.0);
        let squeezed = centred < natural && from_start > centred + 1.0;
        let (left, room) = if squeezed {
            (
                self.start + self.gap + self.pad,
                (width - self.start - self.pad - self.cluster() - 2.0 * self.gap - 2.0 * self.pad)
                    .max(0.0),
            )
        } else {
            (
                self.pad + inset,
                (width - 2.0 * (self.pad + inset)).max(0.0),
            )
        };
        let shown = natural.min(room.floor());
        (shown > 0.0).then(|| (left + (room - shown) / 2.0, shown))
    }
}

/// The whole frame bar in one tree: a fill, the title and the three buttons, `width` wide. The compositor's host draws the same
/// parts as separate pictures; this is for the taxonomy and for tests that hold the parts to a header bar.
#[derive(Clone, PartialEq)]
pub struct FrameBar {
    title: String,
    width: f32,
    active: bool,
    maximised: bool,
    hovered: Option<FrameButton>,
    pressed: Option<FrameButton>,
}

impl FrameBar {
    /// A bar `width` logical pixels wide for the window titled `title`. It is the active window's, and not maximised.
    pub fn new(title: impl Into<String>, width: f32) -> Self {
        Self {
            title: title.into(),
            width,
            active: true,
            maximised: false,
            hovered: None,
            pressed: None,
        }
    }

    /// Whether the window has the keyboard: one that has not is drawn in the muted ink.
    pub fn active(mut self, active: bool) -> Self {
        self.active = active;
        self
    }

    /// Whether the window is maximised: its maximise button is then the restore button.
    pub fn maximised(mut self, maximised: bool) -> Self {
        self.maximised = maximised;
        self
    }

    /// Draws `button` as the pointer being over it.
    pub fn hovered(mut self, button: Option<FrameButton>) -> Self {
        self.hovered = button;
        self
    }

    /// Draws `button` as held down by the pointer.
    pub fn pressed(mut self, button: Option<FrameButton>) -> Self {
        self.pressed = button;
        self
    }
}

impl Component for FrameBar {
    fn render(&self) -> impl IntoElement {
        let metrics = FrameMetrics::desktop();
        let layout = metrics.layout(self.width, metrics.title_width(&self.title));
        let place = |x: f32, y: f32, width: f32, height: f32, part: FramePart| -> Element {
            rect()
                .position(Position::new_absolute().left(x).top(y))
                .width(Size::px(width))
                .height(Size::px(height))
                .child(part.element())
                .into()
        };
        let bar = rect()
            .component("FrameBar")
            .width(Size::px(self.width))
            .height(Size::px(layout.height))
            .child(place(0.0, 0.0, self.width, layout.height, FramePart::Fill))
            .maybe_child(layout.title.map(|(x, width)| {
                place(
                    x,
                    0.0,
                    width,
                    metrics.bar,
                    FramePart::Title {
                        text: self.title.clone(),
                        active: self.active,
                    },
                )
            }));
        FrameButton::ALL
            .into_iter()
            .zip(layout.buttons)
            .fold(bar, |bar, (button, (x, y))| {
                bar.child(place(
                    x,
                    y,
                    metrics.target,
                    metrics.target,
                    FramePart::Button {
                        button,
                        maximised: self.maximised,
                        active: self.active,
                        state: if self.pressed == Some(button) {
                            FrameButtonState::Pressed
                        } else if self.hovered == Some(button) {
                            FrameButtonState::Hovered
                        } else {
                            FrameButtonState::Rest
                        },
                    },
                ))
            })
    }
}
