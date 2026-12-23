//! The shell's dialog card: `ShellDialogCard.qml`.
//!
//! A title, a body, room for content, and up to two buttons on the right. The primary button is
//! the action the dialog is for, and the secondary one is the way out. A danger dialog makes the
//! primary button destructive and puts the keyboard on the safe one. Escape dismisses.
//!
//! The card is the host's to place and to give its corners: [`PopupChrome::dialog`] describes the
//! corners and the border as data, and [`ChromeDraw::Host`] leaves them to the host.

use freya::prelude::*;

use super::{ButtonTone, ChromeDraw, control_switch, desk_button, paint};
use crate::a11y::Semantics;
use crate::component::ComponentName;
use crate::style::desktop::{DESK_HEADING, DESK_TEXT, DESK_TEXT_STRONG, card_frame, space};
use crate::style::*;
use crate::surface::use_tokens;
use crate::typography::{Ink, TextStyle};

/// The card's width unless the dialog says another (`ShellDialogCard.qml:402`).
pub const DIALOG_WIDTH: f32 = 420.0;
/// The most lines a title takes (`ShellDialogCard.qml:441`).
const TITLE_LINES: usize = 2;

/// The width of a shortcut's keys in [`desk_dialog_row`] (`FirstLoginIntro.qml:170`).
const KEYS_WIDTH: f32 = 160.0;
/// The body of the card and what a shortcut does: regular, in the muted colour (`ShellDialogCard.qml`, `FirstLoginIntro.qml:178`).
const BODY: TextStyle = TextStyle {
    ink: Ink::Desk(DeskPaint::Muted),
    ..DESK_TEXT
};
/// The line under a switch row's title: one step under the body (`Theme.fontSize - 1`, 13 px), muted (`ShortcutHost.qml:249-253`).
const DETAIL: TextStyle = TextStyle {
    size: TextSize::Sm,
    ..BODY
};

/// A dialog of `title` and `body`; either may be empty and is then left out.
pub fn desk_dialog(title: impl Into<String>, body: impl Into<String>) -> DeskDialog {
    DeskDialog {
        title: title.into(),
        body: body.into(),
        danger: false,
        primary: None,
        secondary: None,
        primary_enabled: true,
        focus_primary: None,
        content: None,
        rows: Vec::new(),
        switch_rows: Vec::new(),
        width: DIALOG_WIDTH,
        draw: ChromeDraw::Host,
        on_dismiss: EventHandler::new(|_: ()| {}),
        on_size: None,
    }
}

/// See [`desk_dialog`].
#[derive(PartialEq)]
pub struct DeskDialog {
    title: String,
    body: String,
    danger: bool,
    primary: Option<(String, EventHandler<()>)>,
    secondary: Option<(String, EventHandler<()>)>,
    primary_enabled: bool,
    focus_primary: Option<bool>,
    content: Option<Element>,
    rows: Vec<(String, String)>,
    switch_rows: Vec<DeskDialogSwitchRow>,
    width: f32,
    draw: ChromeDraw,
    on_dismiss: EventHandler<()>,
    on_size: Option<EventHandler<(f32, f32)>>,
}

impl DeskDialog {
    /// The primary button is destructive (`tone: "danger"`): a tinted danger fill, and the secondary
    /// button has the keyboard unless [`focus_primary`](Self::focus_primary) says otherwise.
    pub fn danger(mut self) -> Self {
        self.danger = true;
        self
    }

    /// The primary button: the accent button, or the danger one.
    pub fn primary(
        mut self,
        text: impl Into<String>,
        on_press: impl Into<EventHandler<()>>,
    ) -> Self {
        self.primary = Some((text.into(), on_press.into()));
        self
    }

    /// The secondary button: the way out.
    pub fn secondary(
        mut self,
        text: impl Into<String>,
        on_press: impl Into<EventHandler<()>>,
    ) -> Self {
        self.secondary = Some((text.into(), on_press.into()));
        self
    }

    /// Greys the primary button and makes it inert.
    pub fn primary_enabled(mut self, enabled: bool) -> Self {
        self.primary_enabled = enabled;
        self
    }

    /// Which button has the keyboard when the card opens: the primary one when true. By default the
    /// primary one, unless the dialog is a danger one (`ShellDialogCard.qml:392`).
    pub fn focus_primary(mut self, primary: bool) -> Self {
        self.focus_primary = Some(primary);
        self
    }

    /// Content between the body and the buttons.
    pub fn content(mut self, content: impl Into<Element>) -> Self {
        self.content = Some(content.into());
        self
    }

    /// A list of shortcuts under the body, one [`desk_dialog_row`] for each `(keys, what they do)`, after the content.
    pub fn rows(
        mut self,
        rows: impl IntoIterator<Item = (impl Into<String>, impl Into<String>)>,
    ) -> Self {
        self.rows = rows
            .into_iter()
            .map(|(keys, text)| (keys.into(), text.into()))
            .collect();
        self
    }

    /// A list of choices under the rows, one [`desk_dialog_switch_row`] each: the person switches each on or off before the
    /// primary button decides.
    pub fn switch_rows(mut self, rows: impl IntoIterator<Item = DeskDialogSwitchRow>) -> Self {
        self.switch_rows = rows.into_iter().collect();
        self
    }

    /// The card's width in px, 420 by default.
    pub fn width(mut self, width: f32) -> Self {
        self.width = width;
        self
    }

    /// Who draws the corners and the border: the host by default.
    pub fn draw(mut self, draw: ChromeDraw) -> Self {
        self.draw = draw;
        self
    }

    /// Runs when Escape is pressed inside the card.
    pub fn on_dismiss(mut self, on_dismiss: impl Into<EventHandler<()>>) -> Self {
        self.on_dismiss = on_dismiss.into();
        self
    }

    /// Runs with the card's width and height whenever its layout gives it a new size. A host that places the card reads its
    /// height here: it depends on how the title and the body wrap.
    pub fn on_size(mut self, on_size: impl Into<EventHandler<(f32, f32)>>) -> Self {
        self.on_size = Some(on_size.into());
        self
    }
}

impl Component for DeskDialog {
    fn render(&self) -> impl IntoElement {
        let tokens = use_tokens();
        let dismiss = self.on_dismiss.clone();
        let sized = self.on_size.clone();
        let focus_primary = self.focus_primary.unwrap_or(!self.danger);
        // `focusDefault` (`ShellDialogCard.qml:408-411`): the primary when asked and present, else
        // the secondary when present, else the primary.
        let primary_first = (focus_primary && self.primary.is_some()) || self.secondary.is_none();

        let title = (!self.title.is_empty()).then(|| {
            DESK_HEADING
                .paragraph(&tokens, self.title.clone())
                .max_lines(TITLE_LINES)
                .text_overflow(TextOverflow::Ellipsis)
                .a11y_role(AccessibilityRole::Heading)
        });
        let body = (!self.body.is_empty()).then(|| BODY.paragraph(&tokens, self.body.clone()));
        let buttons = (self.primary.is_some() || self.secondary.is_some()).then(|| {
            let secondary = self.secondary.as_ref().map(|(text, on_press)| {
                desk_button(text.clone(), on_press.clone()).auto_focus(!primary_first)
            });
            let primary = self.primary.as_ref().map(|(text, on_press)| {
                desk_button(text.clone(), on_press.clone())
                    .tone(if self.danger {
                        ButtonTone::Danger
                    } else {
                        ButtonTone::Primary
                    })
                    .enabled(self.primary_enabled)
                    .auto_focus(primary_first)
            });
            rect()
                .tw(
                    &tokens,
                    &[w_full(), flex_row(), justify(Align::End), gap(S2), pt(S2)],
                )
                .maybe_child(secondary)
                .maybe_child(primary)
        });
        let column = rect()
            .tw(&tokens, &[flex_col(), gap(S2), p(space::PAD), w_full()])
            .maybe_child(title)
            .maybe_child(body)
            .maybe_child(self.content.clone().map(|content| {
                rect()
                    .tw(&tokens, &[w_full(), flex_col(), gap(S2)])
                    .child(content)
            }))
            .maybe_child((!self.rows.is_empty()).then(|| {
                rect()
                    .tw(&tokens, &[w_full(), flex_col(), gap(S2)])
                    .children(self.rows.iter().map(|(keys, text)| {
                        desk_dialog_row(keys.clone(), text.clone()).into_element()
                    }))
            }))
            .maybe_child((!self.switch_rows.is_empty()).then(|| {
                rect()
                    .tw(&tokens, &[w_full(), flex_col(), gap(S2)])
                    .children(
                        self.switch_rows
                            .iter()
                            .map(|row| row.clone().into_element()),
                    )
            }))
            .maybe_child(buttons);
        let card = rect()
            .component("DeskDialog")
            .a11y_role(AccessibilityRole::Dialog)
            .a11y_alt(self.title.clone())
            .a11y_builder({
                let body = self.body.clone();
                move |builder| builder.set_description(body.clone())
            })
            // ui-lint: allow(the card's width is the dialog's)
            .width(Size::px(self.width))
            .tw(&tokens, &[bg(paint(DeskPaint::Bar)), clip()])
            .on_key_down(move |event: Event<KeyboardEventData>| {
                if event.key == Key::Named(NamedKey::Escape) {
                    event.stop_propagation();
                    dismiss.call(());
                }
            })
            .on_sized(move |event: Event<SizedEventData>| {
                if let Some(sized) = &sized {
                    sized.call((event.area.width(), event.area.height()));
                }
            })
            .child(column);
        match self.draw {
            ChromeDraw::Host => card,
            ChromeDraw::Tree => card_frame(
                card.tw(&tokens, &[rounded_by(Radius::Overlay, 4.0)]),
                &tokens,
                Desk::SHELL_RADIUS,
            ),
        }
    }
}

/// One shortcut of a dialog's list: the keys in 160 px of semibold text, and what they do beside
/// them, 16 px apart (`FirstLoginIntro.qml:163-190`).
pub fn desk_dialog_row(keys: impl Into<String>, text: impl Into<String>) -> DeskDialogRow {
    DeskDialogRow {
        keys: keys.into(),
        text: text.into(),
    }
}

/// See [`desk_dialog_row`].
#[derive(PartialEq)]
pub struct DeskDialogRow {
    keys: String,
    text: String,
}

impl Component for DeskDialogRow {
    fn render(&self) -> impl IntoElement {
        let tokens = use_tokens();
        rect()
            .component("DeskDialogRow")
            .tw(&tokens, &[w_full(), flex_row(), gap(S4)])
            .child(
                rect()
                    // ui-lint: allow(the keys column is 160 px wide)
                    .width(Size::px(KEYS_WIDTH))
                    .child(DESK_TEXT_STRONG.paragraph(&tokens, self.keys.clone())),
            )
            .child(
                rect()
                    .width(Size::flex(1.0))
                    .child(BODY.paragraph(&tokens, self.text.clone())),
            )
    }
}

/// One choice of a dialog's list: a title over a muted line of detail, and a switch at the right, 8 px apart
/// (`ShortcutHost.qml:107-260`). A disabled row has a switch that cannot be moved.
pub fn desk_dialog_switch_row(
    title: impl Into<String>,
    detail: impl Into<String>,
    on: bool,
    on_toggle: impl Into<EventHandler<bool>>,
) -> DeskDialogSwitchRow {
    DeskDialogSwitchRow {
        title: title.into(),
        detail: detail.into(),
        on,
        enabled: true,
        on_toggle: on_toggle.into(),
    }
}

/// See [`desk_dialog_switch_row`].
#[derive(Clone, PartialEq)]
pub struct DeskDialogSwitchRow {
    title: String,
    detail: String,
    on: bool,
    enabled: bool,
    on_toggle: EventHandler<bool>,
}

impl DeskDialogSwitchRow {
    /// Whether the switch can be moved: on by default.
    pub fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }
}

impl Component for DeskDialogSwitchRow {
    fn render(&self) -> impl IntoElement {
        let tokens = use_tokens();
        rect()
            .component("DeskDialogSwitchRow")
            .tw(
                &tokens,
                &[
                    w_full(),
                    flex_row(),
                    grow_children(),
                    items(Align::Center),
                    gap(S2),
                ],
            )
            .child(
                rect()
                    .width(Size::flex(1.0))
                    .tw(&tokens, &[flex_col(), gap(S0_5)])
                    .child(
                        DESK_TEXT
                            .paragraph(&tokens, self.title.clone())
                            .text_overflow(TextOverflow::Ellipsis),
                    )
                    .child(
                        DETAIL
                            .paragraph(&tokens, self.detail.clone())
                            .max_lines(1)
                            .text_overflow(TextOverflow::Ellipsis),
                    ),
            )
            .child(
                rect().child(
                    control_switch(self.on, self.on_toggle.clone())
                        .enabled(self.enabled)
                        .semantics(Semantics::new().label(self.title.clone())),
                ),
            )
    }
}
