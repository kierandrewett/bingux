//! The emoji picker's card: `EmojiPicker.qml:503-750`.
//!
//! A search field and the skin-tone button over a strip of eleven categories, a grid of emoji eight to a row, and a footer that
//! names the chosen emoji and says what Enter does. The card is the host's to place and to give its corners
//! ([`PopupChrome::of`](super::PopupChrome::of): `EmojiPicker.qml` sets no `surfaceColor`, so it is the popup's 80 % fill, not
//! the search card's), and 440 by 408 px with 16 px of padding: the content is [`EMOJI_CONTENT_WIDTH`] by [`EMOJI_CONTENT_HEIGHT`].
//!
//! The picker is a face over a model that is not here. What is shown ([`EmojiView`]) comes from the owner, and every pointer
//! action goes back to it ([`EmojiActions`]): the QML keeps the query, the results, the selection, the skin tone and the keyboard's
//! place in the picker's root, and so does a host. So does the keyboard: an owner reads the keys before the tree does, because
//! the field's Left and Right move the selection and not the caret (`EmojiPicker.qml:525-536`), and Tab, Up and Down move the
//! keyboard between the field, the tone button, the category strip and the grid. The tree draws the ring of the place the owner
//! says the keyboard is in ([`EmojiFocus`]) and gives the typed keys to the field only while the owner says it is there.
//!
//! - **Field**: 40 px high, 12 px of padding, radius 8, the elevated fill, a 1 px outline while it has the keyboard.
//! - **Tone button**: 40 px square, radius 8, the hand in the chosen tone at 24 px; selected while its row of six is open.
//!   The row sits 4 px under the button, right-aligned to it, padding 6, radius 10, six 36 by 38 buttons 2 px apart. It is a popover:
//!   the opaque popover surface, an edge, the raised shadow, on a paint layer of its own over the strip and the grid it covers.
//! - **Categories**: eleven buttons 32 px high that share the width, 2 px apart. The first two have a symbolic icon (16 px), the
//!   others a glyph (18 px).
//! - **Grid**: cells of one eighth of the width by 48 px, a button 2 px smaller each way in each cell, the glyph at 28 px,
//!   scrolled by a virtual list; the selected cell has the selection layer and the hovered one the hover layer. A keyboard move
//!   brings the chosen row into view over 140 ms, out cubic ([`DeskMotion::GridScroll`], [`EmojiView::reveal`]); the wheel or a drag takes
//!   the content over from the glide where it is drawn; a new result list
//!   starts at the top ([`EmojiView::reset`]). The wheel and the keys move the one scroll position the list holds.
//! - **Footer**: 12 px, the chosen emoji's name (or the error, in the danger red) at the left, the hint at the right.
//!
//! The glyphs are `Noto Color Emoji`, as the QML names it.

use std::rc::Rc;

use freya::prelude::*;

use super::AnchorRect;
use super::control::{ControlState, control_surface};
use super::paint;
use super::symbolic::symbolic_icon;
use crate::component::ComponentName;
use crate::controls::press::use_press;
use crate::i18n_id;
use crate::style::desktop::DESK_SMALL;
use crate::style::*;
use crate::surface::use_tokens;
use crate::typography::Ink;

/// The card's width and height: `popupWidth` and `popupHeight` (`EmojiPicker.qml:11-12`).
pub const EMOJI_CARD_WIDTH: f32 = 440.0;
pub const EMOJI_CARD_HEIGHT: f32 = 408.0;
/// What is inside the 16 px of padding.
pub const EMOJI_CONTENT_WIDTH: f32 = 408.0;
pub const EMOJI_CONTENT_HEIGHT: f32 = 376.0;
/// Emoji to a row (`cellWidth: width / 8`).
pub const EMOJI_COLUMNS: usize = 8;
/// A cell's height (`cellHeight: 48`).
pub const EMOJI_CELL_HEIGHT: f32 = 48.0;
/// The field, the tone button and a tone option's row.
const FIELD_HEIGHT: f32 = 40.0;
const CATEGORY_HEIGHT: f32 = 32.0;
/// The curve of the grid's glide ([`DeskMotion::GridScroll`]) as the plain function the scroll controller takes.
fn grid_ease(t: f32) -> f32 {
    DeskMotion::GridScroll.curve().at(t)
}

/// The face of every emoji (`font.family: "Noto Color Emoji"`).
// ui-lint: allow(the name of a font family, not text a person reads)
const EMOJI_FONT: &str = "Noto Color Emoji";

/// One emoji of the grid.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EmojiCell {
    /// The glyph, in the chosen skin tone.
    pub emoji: String,
    /// Its name, the footer's text and the button's name for a screen reader.
    pub name: String,
}

/// A category of the strip.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EmojiCategory {
    /// What the model filters by: `""` for all, `recent`, or a group of the catalogue.
    pub id: &'static str,
    /// The message ID of the tooltip and the button's name.
    pub label: &'static str,
    /// The glyph the button shows; `None` for the two that show a symbolic icon.
    pub glyph: Option<&'static str>,
}

/// The eleven categories, in order (`EmojiPicker.qml:67-124`).
pub const EMOJI_CATEGORIES: [EmojiCategory; 11] = [
    EmojiCategory {
        id: "",
        label: i18n_id!("ui-emoji-category-all"),
        glyph: None,
    },
    EmojiCategory {
        id: "recent",
        label: i18n_id!("ui-emoji-category-recent"),
        glyph: None,
    },
    EmojiCategory {
        // ui-lint: allow(a group name of the catalogue data, not shown)
        id: "Smileys & Emotion",
        label: i18n_id!("ui-emoji-category-smileys"),
        glyph: Some("😀"),
    },
    EmojiCategory {
        // ui-lint: allow(a group name of the catalogue data, not shown)
        id: "People & Body",
        label: i18n_id!("ui-emoji-category-people"),
        glyph: Some("👋"),
    },
    EmojiCategory {
        // ui-lint: allow(a group name of the catalogue data, not shown)
        id: "Animals & Nature",
        label: i18n_id!("ui-emoji-category-nature"),
        glyph: Some("🌿"),
    },
    EmojiCategory {
        // ui-lint: allow(a group name of the catalogue data, not shown)
        id: "Food & Drink",
        label: i18n_id!("ui-emoji-category-food"),
        glyph: Some("🍋"),
    },
    EmojiCategory {
        // ui-lint: allow(a group name of the catalogue data, not shown)
        id: "Travel & Places",
        label: i18n_id!("ui-emoji-category-travel"),
        glyph: Some("🚀"),
    },
    EmojiCategory {
        id: "Activities",
        label: i18n_id!("ui-emoji-category-activities"),
        glyph: Some("⚽"),
    },
    EmojiCategory {
        id: "Objects",
        label: i18n_id!("ui-emoji-category-objects"),
        glyph: Some("💡"),
    },
    EmojiCategory {
        id: "Symbols",
        label: i18n_id!("ui-emoji-category-symbols"),
        glyph: Some("💛"),
    },
    EmojiCategory {
        id: "Flags",
        label: i18n_id!("ui-emoji-category-flags"),
        glyph: Some("🏁"),
    },
];

/// The hand in each skin tone, for the tone button and its row (`skinTones`).
pub const SKIN_TONES: [&str; 6] = ["✋", "✋🏻", "✋🏼", "✋🏽", "✋🏾", "✋🏿"];
/// The message ID of each tone's name (`skinToneNames`).
pub const SKIN_TONE_IDS: [&str; 6] = [
    i18n_id!("ui-emoji-tone-default"),
    i18n_id!("ui-emoji-tone-light"),
    i18n_id!("ui-emoji-tone-medium-light"),
    i18n_id!("ui-emoji-tone-medium"),
    i18n_id!("ui-emoji-tone-medium-dark"),
    i18n_id!("ui-emoji-tone-dark"),
];

/// Where the keyboard is in the picker.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum EmojiFocus {
    /// The search field: typed keys go to it.
    #[default]
    Search,
    /// The skin-tone button.
    Tone,
    /// The selected category's button.
    Category,
    /// One of the six options of the open tone row.
    ToneOption(usize),
}

/// What the picker shows.
#[derive(Clone, Debug, PartialEq)]
pub struct EmojiView {
    /// The query in the field.
    pub query: String,
    /// The results, in order.
    pub cells: Rc<Vec<EmojiCell>>,
    /// The index of the chosen emoji; past the end when there are none.
    pub selected: usize,
    /// The chosen category's id.
    pub category: String,
    /// The chosen skin tone, 0 to 5.
    pub tone: usize,
    /// Whether the row of tones is open.
    pub tone_open: bool,
    /// Where the keyboard is. The tone button and the category strip show their ring while it is on them: the keyboard
    /// only gets there by a key (`visualFocus`), a press sends it back to the field.
    pub focus: EmojiFocus,
    /// An error, shown in the footer and, when there are no results, in the grid.
    pub error: String,
    /// What the grid says when there is nothing in it and no error.
    pub empty: String,
    /// The right of the footer: what Enter does.
    pub hint: String,
    /// Counts the keyboard moves of the selection: each brings the chosen row into view.
    pub reveal: u64,
    /// Counts the new result lists: each scrolls to the top.
    pub reset: u64,
}

impl EmojiView {
    /// The chosen emoji, if there is one.
    pub fn chosen(&self) -> Option<&EmojiCell> {
        self.cells.get(self.selected)
    }
}

/// What a pointer does in the picker: the owner's model changes and shows the result.
#[derive(Clone, PartialEq)]
pub struct EmojiActions {
    /// The field's text changed.
    pub on_query: EventHandler<String>,
    /// The pointer came over the emoji at this index.
    pub on_hover: EventHandler<usize>,
    /// The emoji at this index was pressed.
    pub on_choose: EventHandler<usize>,
    /// A category was pressed.
    pub on_category: EventHandler<String>,
    /// The tone button was pressed.
    pub on_tone_button: EventHandler<()>,
    /// A tone of the open row was pressed.
    pub on_tone: EventHandler<usize>,
    /// A press landed outside the open tone row.
    pub on_outside: EventHandler<()>,
    /// The pointer came to a control that has a tooltip, or left it (`None`). The owner draws the card, over the control and outside
    /// the picker's own surface (`EmojiPicker.qml:566-570,677-681`: the tips are popups, which a card's edge does not cut).
    pub on_tip: EventHandler<Option<EmojiTip>>,
}

/// A control of the picker that has a tooltip, as the pointer rests on it.
#[derive(Clone, Debug, PartialEq)]
pub struct EmojiTip {
    /// Names the control: `tone`, or `category:` and the category's id.
    pub key: String,
    /// What the tooltip says.
    pub text: String,
    /// The control's box in the picker's pixels.
    pub anchor: AnchorRect,
}

/// A control that asks for a tooltip: the pointer coming to it says where it is and what to say, and leaving it takes the request
/// back. `fill` makes the box as wide as the share a flexing parent gives it.
#[derive(PartialEq)]
struct TipSource {
    key: String,
    text: String,
    child: Element,
    fill: bool,
    on_tip: EventHandler<Option<EmojiTip>>,
}

impl Component for TipSource {
    fn render(&self) -> impl IntoElement {
        let tokens = use_tokens();
        // The control's box in the picker's pixels, as it last laid out.
        let mut area = use_state(|| (0.0_f32, 0.0_f32, 0.0_f32, 0.0_f32));
        let (enter, leave) = (self.on_tip.clone(), self.on_tip.clone());
        let (key, text) = (self.key.clone(), self.text.clone());
        let host = rect()
            .on_sized(move |event: Event<SizedEventData>| {
                area.set_if_modified((
                    event.area.min_x(),
                    event.area.min_y(),
                    event.area.width(),
                    event.area.height(),
                ));
            })
            // Over and out, as the tooltip of the other controls: they also fire for the control's own children.
            .on_pointer_over(move |_: Event<PointerEventData>| {
                let (x, y, width, height) = *area.peek();
                enter.call(Some(EmojiTip {
                    key: key.clone(),
                    text: text.clone(),
                    anchor: AnchorRect {
                        x,
                        y,
                        width,
                        height,
                    },
                }));
            })
            .on_pointer_out(move |_: Event<PointerEventData>| leave.call(None));
        let host = if self.fill {
            host.tw(&tokens, &[w_full()])
        } else {
            host
        };
        host.child(self.child.clone())
    }
}

/// The picker over `view`.
pub fn emoji_picker(view: EmojiView, actions: EmojiActions) -> EmojiPicker {
    EmojiPicker { view, actions }
}

/// See [`emoji_picker`].
#[derive(PartialEq)]
pub struct EmojiPicker {
    view: EmojiView,
    actions: EmojiActions,
}

/// A button of the picker that shows glyphs: the tone button, a tone option, a category and an emoji. It is a control surface
/// (`ControlCentreButtonSurface`) with the glyph in the middle.
#[derive(PartialEq)]
struct GlyphButton {
    name: &'static str,
    label: String,
    glyph: Option<String>,
    icon: Option<&'static str>,
    size: (f32, f32),
    font: f32,
    radius: Radius,
    selected: bool,
    ring: bool,
    on_enter: Option<EventHandler<()>>,
    on_press: EventHandler<()>,
}

impl Component for GlyphButton {
    fn render(&self) -> impl IntoElement {
        let tokens = use_tokens();
        let mut hovering = use_state(|| false);
        let mut pressing = use_state(|| false);
        let press = use_press();
        let on_press = self.on_press.clone();
        let on_enter = self.on_enter.clone();
        let state = ControlState {
            hovered: hovering(),
            pressed: pressing(),
            selected: self.selected,
            enabled: true,
            focused: self.ring,
        };
        let content: Element = match (&self.glyph, self.icon) {
            (_, Some(icon)) => symbolic_icon(icon)
                .size(IconSize::Control)
                .colour(DeskPaint::Text.color(&tokens))
                .into_element(),
            (Some(glyph), None) => label()
                .text(glyph.clone())
                .font_family(EMOJI_FONT)
                // ui-lint: allow(an emoji glyph's size: no text style has 24 or 28 px)
                .font_size(self.font)
                .max_lines(1)
                .into_element(),
            (None, None) => rect().into_element(),
        };
        control_surface(&tokens, Paint::Transparent, state, self.radius)
            .component(self.name)
            .a11y_role(AccessibilityRole::Button)
            .a11y_alt(self.label.clone())
            .width(Size::px(self.size.0))
            .height(Size::px(self.size.1))
            .tw(
                &tokens,
                &[flex_row(), items(Align::Center), justify(Align::Center)],
            )
            .on_pointer_enter(move |_| {
                hovering.set(true);
                if let Some(on_enter) = &on_enter {
                    on_enter.call(());
                }
            })
            .on_pointer_leave(move |_| {
                hovering.set(false);
                pressing.set_if_modified(false);
            })
            .on_pointer_down(move |event: Event<PointerEventData>| {
                event.stop_propagation();
                pressing.set(true);
                press.begin(&event, None);
            })
            .on_global_pointer_move(move |event: Event<PointerEventData>| press.moved(&event))
            .on_global_pointer_up(move |_| {
                press.release();
                pressing.set_if_modified(false);
            })
            .on_press(move |event: Event<PressEventData>| {
                event.stop_propagation();
                if press.tap(&event) {
                    on_press.call(());
                }
            })
            .child(content)
    }
}

/// A row of eight emoji of the grid.
struct GridRow {
    cells: Rc<Vec<EmojiCell>>,
    /// A cell's width: an eighth of the grid's (`cellWidth: width / 8`).
    cell: f32,
    row: usize,
    selected: Option<usize>,
    actions: EmojiActions,
}

impl PartialEq for GridRow {
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.cells, &other.cells)
            && self.cell == other.cell
            && self.row == other.row
            && self.selected == other.selected
            && self.actions == other.actions
    }
}

impl Component for GridRow {
    fn render(&self) -> impl IntoElement {
        let tokens = use_tokens();
        let first = self.row * EMOJI_COLUMNS;
        let end = (first + EMOJI_COLUMNS).min(self.cells.len());
        let width = self.cell;
        rect()
            .tw(&tokens, &[flex_row()])
            .height(Size::px(EMOJI_CELL_HEIGHT))
            .children((first..end).map(|index| {
                let cell = &self.cells[index];
                let hover = self.actions.on_hover.clone();
                let choose = self.actions.on_choose.clone();
                // The button is the cell less 2 px each way, at the cell's top left corner (`width: cellWidth - 2`).
                rect()
                    .key(index)
                    .width(Size::px(width))
                    .height(Size::px(EMOJI_CELL_HEIGHT))
                    .child(GlyphButton {
                        name: "EmojiTile",
                        label: cell.name.clone(),
                        glyph: Some(cell.emoji.clone()),
                        icon: None,
                        size: (width - 2.0, EMOJI_CELL_HEIGHT - 2.0),
                        font: 28.0,
                        radius: Radius::Inner,
                        selected: self.selected == Some(index),
                        ring: false,
                        on_enter: Some(EventHandler::new(move |()| hover.call(index))),
                        on_press: EventHandler::new(move |()| choose.call(index)),
                    })
                    .into_element()
            }))
    }
}

impl Component for EmojiPicker {
    fn render(&self) -> impl IntoElement {
        let tokens = use_tokens();
        let view = &self.view;
        let actions = &self.actions;
        let input_id = use_a11y();
        let mut value = use_state(|| view.query.clone());
        let probe = use_state(InputProbe::default);
        let mut scroll = use_scroll_controller(ScrollConfig::default);
        let mut viewport = use_state(Area::default);
        let mut width = use_state(|| EMOJI_CONTENT_WIDTH);
        // Where the tone button and its row are in the window, for a press to tell the popover from what is outside it.
        let mut button_area = use_state(Area::default);
        let mut row_area = use_state(Area::default);

        // `text: root.query`: the field shows what the model says, which a new open resets.
        let query = view.query.clone();
        use_side_effect_with_deps(&query, move |query: &String| {
            if *value.peek() != *query {
                value.set(query.clone());
            }
        });

        // The keyboard is in the field only while the model says so: a field that kept it would take the typed keys.
        let in_field = view.focus == EmojiFocus::Search;
        use_side_effect_with_deps(&in_field, move |in_field: &bool| {
            if *in_field {
                input_id.request_focus();
            } else {
                input_id.request_unfocus();
            }
        });

        // A new list starts at the top at once. The scroll view holds the position; this only tells it.
        use_side_effect_with_deps(&view.reset, move |_: &u64| {
            scroll.stop();
            scroll.scroll_to_y(0);
        });

        // A move of the selection with the keys brings its row into view: the nearest edge, over the duration and along the curve of
        // `gridScroll` (a jump under reduced motion, which makes the duration 0). The effect reads the choice, the count and the content's place with `peek`, so it neither keeps the values
        // of the render that made it nor runs again when the wheel moves the content, and it ignores the `reveal` it is mounted
        // with.
        let selected = use_reactive(&view.selected);
        let cells = view.cells.len();
        let count = use_reactive(&cells);
        let revealed = use_state(|| view.reveal);
        let glide_ms = use_reactive(&DeskMotion::GridScroll.duration(&tokens));
        use_side_effect_with_deps(&view.reveal, move |reveal: &u64| {
            let mut revealed = revealed;
            if *reveal == *revealed.peek() {
                return;
            }
            revealed.set(*reveal);
            let rows = count.peek().div_ceil(EMOJI_COLUMNS) as f32;
            let content = rows * EMOJI_CELL_HEIGHT;
            let height = viewport.peek().height();
            let top = (*selected.peek() / EMOJI_COLUMNS) as f32 * EMOJI_CELL_HEIGHT;
            let bottom = top + EMOJI_CELL_HEIGHT;
            let current = -(scroll.offset().1 as f32);
            let mut destination = current;
            if top < destination {
                destination = top;
            } else if bottom > destination + height {
                destination = bottom - height;
            }
            destination = destination.clamp(0.0, (content - height).max(0.0));
            let to = -(destination.round() as i32);
            match *glide_ms.peek() {
                0 => scroll.scroll_to_y(to),
                ms => scroll.glide_to_y(to, ms, grid_ease),
            };
        });

        // The search row.
        let on_query = actions.on_query.clone();
        let colour = |paint: DeskPaint| Preference::Specific(paint.color(&tokens));
        let colours = InputColorsThemePartial {
            background: Some(colour(DeskPaint::Elevated)),
            focus_background: Some(colour(DeskPaint::Elevated)),
            border_fill: Some(Preference::Specific(Paint::Transparent.color(&tokens))),
            focus_border_fill: Some(colour(DeskPaint::Outline)),
            color: Some(colour(DeskPaint::Text)),
            placeholder_color: Some(colour(DeskPaint::Muted)),
        };
        let layout = InputLayoutThemePartial {
            corner_radius: Some(Preference::Specific(CornerRadius::new_all(8.0))),
            padding: Some(Preference::Specific(Gaps::new(0.0, 12.0, 0.0, 12.0))),
        };
        let field = Input::new(value)
            // The row's room less the tone button and the 8 px gap: a field that fills would push the button out.
            // ui-lint: allow(the row's room less the tone button, measured at run time)
            .width(Size::px((width() - FIELD_HEIGHT - 8.0).max(0.0)))
            .height(Size::px(FIELD_HEIGHT))
            .theme_colors(colours)
            .theme_layout(layout)
            .placeholder(crate::tr!("ui-emoji-search-placeholder"))
            .a11y_id(input_id)
            .a11y_label(crate::tr!("ui-emoji-search-label"))
            .role(AccessibilityRole::SearchInput)
            .probe(probe)
            // The owner took the keys it wants before the tree; a chord the field has no edit for is not typed.
            .on_pre_key_down(move |event: Event<KeyboardEventData>| match &event.key {
                Key::Character(text) => {
                    !crate::controls::text_field::chord_types_no_text(&event.modifiers, text)
                }
                _ => true,
            })
            .on_validate(move |validator: InputValidator| {
                on_query.call(validator.text().clone());
                validator.set_valid(true);
            });

        let tone_button = GlyphButton {
            name: "EmojiToneButton",
            label: crate::tr!(
                "ui-emoji-tone-button",
                tone = crate::i18n::text(SKIN_TONE_IDS[view.tone.min(5)])
            ),
            glyph: Some(SKIN_TONES[view.tone.min(5)].to_string()),
            icon: None,
            size: (FIELD_HEIGHT, FIELD_HEIGHT),
            font: 24.0,
            radius: Radius::Inner,
            selected: view.tone_open,
            ring: view.focus == EmojiFocus::Tone,
            on_enter: None,
            on_press: actions.on_tone_button.clone(),
        };
        let search_row = rect()
            .tw(&tokens, &[flex_row(), gap(S2), w_full()])
            .height(Size::px(FIELD_HEIGHT))
            .child(field)
            // `ShellTooltip { text: "Skin tone" }` on the button, 500 ms of rest, `visible: toneButton.hovered && !tonePopup.opened`
            // (`EmojiPicker.qml:566-570`): none while the tone row is open. The wrapper measures the button, which the row's
            // outside-click test reads.
            .child(
                rect()
                    .on_sized(move |event: Event<SizedEventData>| {
                        button_area.set_if_modified(event.area)
                    })
                    .child(if view.tone_open {
                        tone_button.into_element()
                    } else {
                        TipSource {
                            key: "tone".to_owned(),
                            text: crate::tr!("ui-emoji-tone-tip"),
                            child: tone_button.into_element(),
                            fill: false,
                            on_tip: actions.on_tip.clone(),
                        }
                        .into_element()
                    }),
            );

        // The category strip: eleven buttons that share the width, 2 px apart.
        let strip = rect()
            .tw(
                &tokens,
                &[
                    flex_row(),
                    w_full(),
                    grow_children(),
                    gap(Space::new(2.0, 2.0)),
                ],
            )
            .height(Size::px(CATEGORY_HEIGHT))
            .children(EMOJI_CATEGORIES.iter().map(|category| {
                let chosen = view.category == category.id;
                let on_category = actions.on_category.clone();
                let id = category.id.to_string();
                rect()
                    .key(category.id)
                    .tw(&tokens, &[w_flex()])
                    .height(Size::px(CATEGORY_HEIGHT))
                    .child(TipSource {
                        key: format!("category:{}", category.id),
                        // The category's name on 500 ms of rest (`EmojiPicker.qml:677-681`).
                        text: crate::i18n::text(category.label),
                        // A flexing child has no width of its own to give the button: it fills the share.
                        child: GlyphButtonFill {
                            label: category.label,
                            glyph: category.glyph,
                            icon: match category.id {
                                "" => Some("view-grid-symbolic"),
                                "recent" => Some("document-open-recent-symbolic"),
                                _ => None,
                            },
                            selected: chosen,
                            ring: chosen && view.focus == EmojiFocus::Category,
                            on_press: EventHandler::new(move |()| on_category.call(id.clone())),
                        }
                        .into_element(),
                        fill: true,
                        on_tip: actions.on_tip.clone(),
                    })
                    .into_element()
            }));

        // The grid: rows of eight in a virtual list.
        let data = RowsData {
            cell: width() / EMOJI_COLUMNS as f32,
            cells: view.cells.clone(),
            selected: view.selected,
            actions: actions.clone(),
        };
        let rows = cells.div_ceil(EMOJI_COLUMNS);
        let list = VirtualScrollView::new_with_data_controlled(
            data,
            |item, data: &RowsData| {
                let first = item.index * EMOJI_COLUMNS;
                let chosen = (first..first + EMOJI_COLUMNS)
                    .contains(&data.selected)
                    .then_some(data.selected);
                Element::from(GridRow {
                    cells: data.cells.clone(),
                    cell: data.cell,
                    row: item.index,
                    selected: chosen,
                    actions: data.actions.clone(),
                })
            },
            scroll,
        )
        .length(rows)
        .item_size(EMOJI_CELL_HEIGHT)
        .scroll_with_arrows(false)
        // Qt draws the grid's scroll bar only while it is used (`ScrollBar` of the grid, as needed); the scroll view's bar does the
        // same, it shows while the content moves and fades out at rest.
        .show_scrollbar(true)
        .initial_size(viewport.peek().size)
        .on_sized(move |event: Event<SizedEventData>| viewport.set_if_modified(event.area));

        let empty = (cells == 0).then(|| {
            let text = if view.error.is_empty() {
                view.empty.clone()
            } else {
                view.error.clone()
            };
            rect()
                .position(Position::new_absolute().top(0.0).left(0.0))
                .expanded()
                .tw(
                    &tokens,
                    &[flex_row(), items(Align::Center), justify(Align::Center)],
                )
                .child(
                    crate::style::desktop::DESK_TEXT
                        .label(&tokens, text)
                        // ui-lint: allow(the label's ink is the muted token, resolved here)
                        .color(DeskPaint::Muted.color(&tokens))
                        .max_lines(1),
                )
        });
        let grid = rect()
            .component("EmojiGrid")
            .tw(&tokens, &[w_full(), h_flex()])
            .child(list)
            .maybe_child(empty);

        // The footer: the chosen name, or the error, and the hint.
        let (left, ink) = if view.error.is_empty() {
            (
                view.chosen()
                    .map(|cell| cell.name.clone())
                    .unwrap_or_default(),
                DeskPaint::Muted,
            )
        } else {
            (view.error.clone(), DeskPaint::SliderWarning)
        };
        let footer = rect()
            .component("EmojiFooter")
            .tw(
                &tokens,
                &[
                    flex_row(),
                    w_full(),
                    grow_children(),
                    items(Align::Center),
                    gap(S2),
                ],
            )
            .child(
                rect().tw(&tokens, &[w_flex()]).child(
                    DESK_SMALL
                        .in_ink(Ink::Desk(ink))
                        .label(&tokens, left)
                        .max_lines(1)
                        .text_overflow(TextOverflow::Ellipsis),
                ),
            )
            .child(
                DESK_SMALL
                    .in_ink(Ink::Desk(DeskPaint::Muted))
                    .label(&tokens, view.hint.clone())
                    .max_lines(1),
            );

        // The row of tones is a popover over the strip and the grid. It has the popover surface, which is opaque, its edge and the
        // raised shadow. It sits on a layer of its own, because the cells it covers are deeper in the tree and would otherwise be
        // painted over it. It hangs 4 px under the button and ends at its right edge.
        let tones = view.tone_open.then(|| {
            let options = SKIN_TONES.iter().enumerate().map(|(index, glyph)| {
                let on_tone = actions.on_tone.clone();
                GlyphButton {
                    name: "EmojiToneOption",
                    label: crate::tr!(
                        "ui-emoji-tone-option",
                        tone = crate::i18n::text(SKIN_TONE_IDS[index])
                    ),
                    glyph: Some((*glyph).to_string()),
                    icon: None,
                    size: (36.0, 38.0),
                    font: 24.0,
                    radius: Radius::Well,
                    selected: view.tone == index,
                    ring: false,
                    on_enter: None,
                    on_press: EventHandler::new(move |()| on_tone.call(index)),
                }
                .into_element()
            });
            let tone_width = 6.0 * 36.0 + 5.0 * 2.0 + 12.0;
            rect()
                .component("EmojiToneRow")
                .layer(crate::layers::EMOJI_TONES)
                .on_sized(move |event: Event<SizedEventData>| row_area.set_if_modified(event.area))
                .position(
                    Position::new_absolute()
                        .top(FIELD_HEIGHT + 4.0)
                        .left(width() - tone_width),
                )
                .width(Size::px(tone_width))
                .tw(
                    &tokens,
                    &[
                        flex_row(),
                        gap(Space::new(2.0, 2.0)),
                        p(Space::new(6.0, 6.0)),
                        rounded(Radius::Tab),
                        bg(Paint::Popover),
                        border(Line::Edge(paint(DeskPaint::Outline))),
                        shadow(Elevation::Raised),
                    ],
                )
                .on_pointer_down(|event: Event<PointerEventData>| event.stop_propagation())
                .children(options)
        });

        // A press outside the button and the row closes the row. The button belongs to the popover, so a press on it leaves the
        // row open.
        let outside = actions.on_outside.clone();
        let open = view.tone_open;
        rect()
            .component("EmojiPicker")
            .expanded()
            .tw(&tokens, &[flex_col(), gap(S2), grow_children()])
            .on_sized(move |event: Event<SizedEventData>| width.set_if_modified(event.area.width()))
            .on_global_pointer_down(move |event: Event<PointerEventData>| {
                if !open {
                    return;
                }
                let at = event.global_location();
                let (x, y) = (at.x as f32, at.y as f32);
                let within = |area: Area| {
                    x >= area.min_x() && x <= area.max_x() && y >= area.min_y() && y <= area.max_y()
                };
                if !within(*button_area.peek()) && !within(*row_area.peek()) {
                    outside.call(());
                }
            })
            .child(search_row)
            .child(strip)
            .child(grid)
            .child(footer)
            .maybe_child(tones)
    }
}

/// The data every row of the grid is drawn from.
#[derive(Clone, PartialEq)]
struct RowsData {
    cell: f32,
    cells: Rc<Vec<EmojiCell>>,
    selected: usize,
    actions: EmojiActions,
}

/// A category's button, as wide as the share the strip gives it.
#[derive(PartialEq)]
struct GlyphButtonFill {
    label: &'static str,
    glyph: Option<&'static str>,
    icon: Option<&'static str>,
    selected: bool,
    ring: bool,
    on_press: EventHandler<()>,
}

impl Component for GlyphButtonFill {
    fn render(&self) -> impl IntoElement {
        let tokens = use_tokens();
        let mut hovering = use_state(|| false);
        let mut pressing = use_state(|| false);
        let press = use_press();
        let on_press = self.on_press.clone();
        let state = ControlState {
            hovered: hovering(),
            pressed: pressing(),
            selected: self.selected,
            enabled: true,
            focused: self.ring,
        };
        let content: Element = match (self.icon, self.glyph) {
            (Some(icon), _) => symbolic_icon(icon)
                .size(IconSize::Control)
                .colour(DeskPaint::Text.color(&tokens))
                .into_element(),
            (None, Some(glyph)) => label()
                .text(glyph)
                // ui-lint: allow(an emoji glyph's size: no text style has 18 px)
                .font_size(18.0)
                .max_lines(1)
                .into_element(),
            (None, None) => rect().into_element(),
        };
        control_surface(&tokens, Paint::Transparent, state, Radius::Inner)
            .component("EmojiCategory")
            .a11y_role(AccessibilityRole::Button)
            .a11y_alt(crate::i18n::text(self.label))
            .tw(
                &tokens,
                &[flex_row(), items(Align::Center), justify(Align::Center)],
            )
            .on_pointer_enter(move |_| hovering.set(true))
            .on_pointer_leave(move |_| {
                hovering.set(false);
                pressing.set_if_modified(false);
            })
            .on_pointer_down(move |event: Event<PointerEventData>| {
                event.stop_propagation();
                pressing.set(true);
                press.begin(&event, None);
            })
            .on_global_pointer_move(move |event: Event<PointerEventData>| press.moved(&event))
            .on_global_pointer_up(move |_| {
                press.release();
                pressing.set_if_modified(false);
            })
            .on_press(move |event: Event<PressEventData>| {
                event.stop_propagation();
                if press.tap(&event) {
                    on_press.call(());
                }
            })
            .child(content)
    }
}
