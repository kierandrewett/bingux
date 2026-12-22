//! The launcher's input row: `SearchOverlay.qml:1022-1205`.
//!
//! A 52 px row on the card, no fill and no ring (the caret and the selection show where the keyboard is): the search glyph
//! at 18 px, the text in 19 px at 56 px, a muted word of progress and a clear button at the right. Three things differ
//! from [`text_field`](crate::controls::text_field):
//!
//! - The row takes its keys from its owner. A launcher moves a selection with Up and Down, completes with Tab, opens a
//!   preview with Right at the end of the text and closes it with Left, so the owner reads them before the text does and
//!   sends the ones it does not take on. The field reports its caret ([`FieldReading`]) for the owner's rules about "the
//!   caret is at the end".
//! - A completion hint: the rest of the selected result's name, drawn faintly after the typed text. It is shown while the
//!   caret is at the end of the text, nothing is selected and the text and the hint fit.
//! - An owner can act on the field ([`FieldAction`]): select its text, replace it and put the caret at the end, or give
//!   it the keyboard back.
//!
//! The text, the placeholder and the status word are the owner's.

use freya::prelude::*;

use crate::component::ComponentName;

use super::bar::desk_icon_button;
use super::paint;
use super::symbolic::symbolic_icon;
use super::tooltip::AnchorRect;
use crate::controls::text_width;
use crate::style::desktop::DESK_TEXT;
use crate::style::*;
use crate::surface::use_tokens;
use crate::typography::{Ink, TextStyle};

/// What the owner needs to know of the field after each change.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FieldReading {
    /// The field has the keyboard.
    pub focused: bool,
    /// The caret, in characters; `None` while the field has no caret (it is not focused, or shows its placeholder).
    pub caret: Option<usize>,
    /// How many characters the text has.
    pub chars: usize,
    /// Some of the text is selected.
    pub selecting: bool,
}

impl FieldReading {
    /// The caret is after the last character and nothing is selected.
    pub fn at_end(self) -> bool {
        !self.selecting && self.caret == Some(self.chars)
    }
}

/// What an owner asks of the field.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FieldAction {
    /// Select all the text, so typing replaces it.
    SelectAll,
    /// Replace the text and put the caret after it.
    SetText(String),
    /// Take the keyboard.
    Focus,
}

/// The type of the input: 19 px in the text colour (`Theme.searchInputFontSize`).
pub const INPUT_TEXT: TextStyle = TextStyle {
    size: TextSize::Search,
    ..DESK_TEXT
};

/// The width the text may not use: the room the status word and the clear button take, from `rightMargin` of the QML
/// (`inlineStatus.width + (clear shown ? 52 : 28)`).
fn right_margin(status_width: f32, clear: bool) -> f32 {
    status_width + if clear { 52.0 } else { 28.0 }
}

/// How far the text starts from the row's left edge (`SearchOverlay.qml:1052`).
pub const TEXT_LEFT: f32 = 56.0;

/// How tall the row is: [`Dim::SearchInput`].
pub fn input_height() -> f32 {
    Dim::SearchInput.px()
}

/// The launcher's input over `value`.
pub fn search_input(value: State<String>) -> SearchInput {
    SearchInput {
        value,
        placeholder: String::new(),
        hint: String::new(),
        status: String::new(),
        label: String::new(),
        clear_label: String::new(),
        read_only: false,
        clear_enabled: true,
        actions: None,
        on_change: None,
        on_reading: None,
        on_clear_hover: None,
    }
}

/// See [`search_input`].
#[derive(Clone, PartialEq)]
pub struct SearchInput {
    value: State<String>,
    placeholder: String,
    hint: String,
    status: String,
    label: String,
    clear_label: String,
    read_only: bool,
    clear_enabled: bool,
    actions: Option<State<Option<FieldAction>>>,
    on_change: Option<EventHandler<String>>,
    on_reading: Option<EventHandler<FieldReading>>,
    on_clear_hover: Option<EventHandler<Option<AnchorRect>>>,
}

impl SearchInput {
    /// What the empty field says.
    pub fn placeholder(mut self, text: impl Into<String>) -> Self {
        self.placeholder = text.into();
        self
    }

    /// The faint rest of a completion, drawn after the typed text; empty for none.
    pub fn hint(mut self, hint: impl Into<String>) -> Self {
        self.hint = hint.into();
        self
    }

    /// A muted word at the right of the field: what is going on ("Searching", "Opening"); empty for none.
    pub fn status(mut self, status: impl Into<String>) -> Self {
        self.status = status.into();
        self
    }

    /// The field's name for a screen reader.
    pub fn label(mut self, label: impl Into<String>) -> Self {
        self.label = label.into();
        self
    }

    /// The clear button's name and tooltip.
    pub fn clear_label(mut self, label: impl Into<String>) -> Self {
        self.clear_label = label.into();
        self
    }

    /// The text cannot be edited, and the clear button is off (an activation is running).
    pub fn read_only(mut self, read_only: bool) -> Self {
        self.read_only = read_only;
        self.clear_enabled = !read_only;
        self
    }

    /// The state an owner writes a [`FieldAction`] to; the field runs it and clears it.
    pub fn actions(mut self, actions: State<Option<FieldAction>>) -> Self {
        self.actions = Some(actions);
        self
    }

    /// Called with the text after every edit and after the clear button.
    pub fn on_change(mut self, on_change: impl Into<EventHandler<String>>) -> Self {
        self.on_change = Some(on_change.into());
        self
    }

    /// Called when the caret, the selection, the focus or the length of the text changed.
    pub fn on_reading(mut self, on_reading: impl Into<EventHandler<FieldReading>>) -> Self {
        self.on_reading = Some(on_reading.into());
        self
    }

    /// Told where the clear button is (in the field's window) when the pointer arrives at it, and `None` when it leaves: what an
    /// owner needs to show the tooltip of [`crate::desktop::tooltip_bubble`] under it (`ShellTooltip` on `clearQueryButton`).
    pub fn on_clear_hover(mut self, on_hover: impl Into<EventHandler<Option<AnchorRect>>>) -> Self {
        self.on_clear_hover = Some(on_hover.into());
        self
    }
}

impl Component for SearchInput {
    fn render(&self) -> impl IntoElement {
        let tokens = use_tokens();
        crate::focus::claim_initial_focus();
        let height = input_height();
        let id = use_a11y();
        let probe = use_state(InputProbe::default);
        let command = use_state::<Option<InputCommand>>(|| None);
        let request = use_state::<Option<InputRequest>>(|| None);
        let mut value = self.value;
        let mut width = use_state(|| 0.0_f32);
        let on_change = self.on_change.clone();
        let on_reading = self.on_reading.clone();
        let has_text = !value.read().is_empty();
        let clear = has_text;

        if let Some(actions) = self.actions {
            use_side_effect(move || {
                let Some(action) = actions.read().clone() else {
                    return;
                };
                let mut actions = actions;
                actions.set(None);
                let mut command = command;
                let mut request = request;
                match action {
                    FieldAction::SelectAll => command.set(Some(InputCommand::SelectAll)),
                    FieldAction::SetText(text) => {
                        let end = text.chars().count();
                        value.set(text);
                        request.set(Some(InputRequest::SelectRange { start: end, end }));
                        id.request_focus();
                    }
                    FieldAction::Focus => id.request_focus(),
                }
            });
        }

        let seen = *probe.read();
        let reading = FieldReading {
            focused: seen.focused,
            caret: seen.cursor,
            chars: seen.chars,
            selecting: seen.selection.is_some(),
        };
        use_side_effect_with_deps(&reading, move |reading: &FieldReading| {
            if let Some(on_reading) = &on_reading {
                on_reading.call(*reading);
            }
        });

        let status_width = if self.status.is_empty() {
            0.0
        } else {
            text_width(&self.status, crate::style::desktop::DESK_CAPTION).min(220.0)
        };
        let right = right_margin(status_width, clear);
        let colour = |paint: DeskPaint| Preference::Specific(paint.color(&tokens));
        let colours = InputColorsThemePartial {
            background: Some(Preference::Specific(Color::TRANSPARENT)),
            focus_background: Some(Preference::Specific(Color::TRANSPARENT)),
            border_fill: Some(Preference::Specific(Color::TRANSPARENT)),
            focus_border_fill: Some(Preference::Specific(Color::TRANSPARENT)),
            color: Some(colour(DeskPaint::Text)),
            placeholder_color: Some(colour(DeskPaint::Muted)),
        };
        let layout = InputLayoutThemePartial {
            corner_radius: Some(Preference::Specific(CornerRadius::new_all(0.0))),
            padding: Some(Preference::Specific(Gaps::new(0.0, right, 0.0, TEXT_LEFT))),
        };
        let mut input = Input::new(value)
            .width(Size::fill())
            .height(Size::px(height))
            .theme_colors(colours)
            .theme_layout(layout)
            .auto_focus(true)
            .read_only(self.read_only)
            .a11y_id(id)
            .role(AccessibilityRole::SearchInput)
            .command(command)
            .probe(probe)
            .request(request)
            .on_pre_key_down(move |event: Event<KeyboardEventData>| {
                // A chord the field has no edit for is the owner's: it types nothing and keeps bubbling.
                match &event.key {
                    Key::Character(text) => {
                        !crate::controls::text_field::chord_types_no_text(&event.modifiers, text)
                    }
                    _ => true,
                }
            })
            .on_validate(move |validator: InputValidator| {
                if let Some(on_change) = &on_change {
                    on_change.call(validator.text().clone());
                }
                validator.set_valid(true);
            });
        if !self.placeholder.is_empty() {
            input = input.placeholder(self.placeholder.clone());
        }
        if !self.label.is_empty() {
            input = input.a11y_label(self.label.clone());
        }

        let glyph = rect()
            .position(
                Position::new_absolute()
                    .top((height - 20.0) / 2.0)
                    .left(18.0),
            )
            .child(
                symbolic_icon("system-search-symbolic")
                    .paint(paint(DeskPaint::Muted))
                    .edge(20.0),
            );

        // The hint starts where the typed text ends, on the same line.
        let typed = value.read().clone();
        let typed_width = text_width(&typed, INPUT_TEXT);
        // The text and the hint share the room between the margins; the hint shows only while the typed text fits.
        let room = width() - TEXT_LEFT - right;
        let hint = (!self.hint.is_empty() && has_text && reading.at_end() && typed_width < room)
            .then(|| {
                let line = INPUT_TEXT.size.px() * INPUT_TEXT.leading;
                rect()
                    .position(
                        Position::new_absolute()
                            .top((height - line) / 2.0)
                            .left(TEXT_LEFT + typed_width),
                    )
                    .width(Size::px(room - typed_width))
                    .opacity(0.35)
                    .child(
                        INPUT_TEXT
                            .label(&tokens, self.hint.clone())
                            .max_lines(1)
                            .text_overflow(TextOverflow::Ellipsis),
                    )
            });

        let status = (!self.status.is_empty()).then(|| {
            let line = 12.0 * 1.21;
            rect()
                .position(
                    Position::new_absolute()
                        .top((height - line) / 2.0)
                        .right(if clear { 46.0 } else { 14.0 }),
                )
                .child(
                    crate::style::desktop::DESK_CAPTION
                        .label(&tokens, self.status.clone())
                        .max_lines(1)
                        .text_overflow(TextOverflow::Ellipsis),
                )
        });

        let clear_button = clear.then(|| {
            let on_change = self.on_change.clone();
            let mut button =
                desk_icon_button("edit-clear-symbolic", self.clear_label.clone(), move |()| {
                    value.set(String::new());
                    if let Some(on_change) = &on_change {
                        on_change.call(String::new());
                    }
                })
                .enabled(self.clear_enabled)
                .quiet()
                .refocus(id);
            if let Some(on_hover) = self.on_clear_hover.clone() {
                button = button.on_hover(on_hover);
            }
            rect()
                .position(
                    Position::new_absolute()
                        .top((height - 32.0) / 2.0)
                        .right(8.0),
                )
                .child(button)
        });

        rect()
            .component("SearchInput")
            .width(Size::fill())
            .height(Size::px(height))
            .on_sized(move |event: Event<SizedEventData>| width.set_if_modified(event.area.width()))
            .tw(
                &tokens,
                &[font(INPUT_TEXT.in_ink(Ink::Desk(DeskPaint::Text)))],
            )
            .child(input)
            .child(glyph)
            .maybe_child(hint)
            .maybe_child(status)
            .maybe_child(clear_button)
    }
}
