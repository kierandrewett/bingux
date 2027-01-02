//! The kiosk screen: a card over a darkened picture, for a flow that owns the whole display (a login, a first-run setup, an
//! installer). `KioskScreen.qml`, `KioskCard.qml`, `KioskPage.qml` and `KioskPageStack.qml` of `shell/bingux`.
//!
//! Nothing here knows what the flow is. The caller passes the size of the display and of the bar it reserves
//! ([`KioskMetrics`]), what the card says ([`KioskChrome`]: a title, a lead, the buttons) and its page; it hears one
//! [`KioskEvent`] for the back button, the primary and the secondary action, whether they came from a press or from Return and
//! Escape. The card is [wide](KioskMetrics::wide), a 16:9 window-like surface with the title and lead down the left and the page
//! on the right (or under a header that runs across, with [`KioskChrome::body_full`]), or [compact](KioskMetrics::compact), the
//! login's 420 px card with a title row, a body of a fixed height and a footer.
//!
//! [`kiosk_page_stack`] moves between pages: the leaving page fades out and slides 16 px, the entering page does the reverse, in
//! 120 ms. Under reduced motion (which a flat renderer is) the change cuts.
//!
//! The picture behind the card is the host's, or the tree's: [`ChromeDraw::Host`] leaves the picture, the scrim and the card's
//! corners and outline to the host as node effects, so a surface can be exactly as large as the card; [`ChromeDraw::Tree`] draws
//! them all (the gradient under the picture, the picture blurred, the scrim), for a program that owns the display.

use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;

use freya::animation::*;
use freya::prelude::*;

use super::{ButtonTone, ChromeDraw, desk_button};
use crate::component::ComponentName;
use crate::line_height::natural_line;
use crate::motion::use_tween_eased;
use crate::style::desktop::{
    DESK_TEXT, DeskMotion, clipped, filled_round, outlined_frame, px_label, px_qml_paragraph,
    qt_darker, white,
};
use crate::style::*;
use crate::surface::use_tokens;
use crate::theme::Tokens;

/// The share of the card's inner width the left column takes (`KioskCard.leftWidthRatio`).
const LEFT_RATIO: f32 = 0.34;
/// How far a page slides while it fades (`KioskPage.qml:19-29`).
pub const PAGE_SLIDE: f32 = 16.0;
/// The title's and the lead's `lineHeight` (`KioskCard.qml:168`, `:178`): proportional, a multiple of the face's natural line.
pub(super) const TITLE_LINE_HEIGHT: f32 = 1.05;
pub(super) const LEAD_LINE_HEIGHT: f32 = 1.25;
/// The widest the compact card is (`KioskCard.qml:46`).
const COMPACT_WIDTH: f32 = 420.0;
/// The room the compact card keeps at each side of the screen (`Theme.paddingLarge`, twice).
const COMPACT_MARGIN: f32 = 40.0;
/// The compact card's padding and the gap between its rows (`Theme.paddingLarge`, `Theme.gap`).
const COMPACT_PAD: f32 = 20.0;
const COMPACT_GAP: f32 = 8.0;
/// The height of a row of the compact card: its title row and its buttons (36 px).
const COMPACT_ROW: f32 = 36.0;
/// The compact card's primary button is at least this wide (`KioskCard.qml:117`).
const COMPACT_PRIMARY: f32 = 110.0;
/// The card's corner radius (`Theme.cardRadius`).
pub const CARD_RADIUS: f32 = 20.0;
/// The blur of the picture the screen draws itself: `MultiEffect` `blurMax` 64 is about a 21 px deviation.
const BACKDROP_BLUR: f32 = 21.0;

/// What the screen and its card measure: the geometry of `KioskCard.qml`, from the size of the display and the height of the bar
/// the display reserves. The caller reads sizes from here to make its pages (`ui_scale` scales every type and gap of a page).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct KioskMetrics {
    screen: (f32, f32),
    bar: f32,
    wide: bool,
    body_height: f32,
    footer: bool,
}

impl KioskMetrics {
    /// The wide card: 16:9, at most 90% of the width, in the room under the bar with a margin of 4% of the height at each
    /// side (`KioskCard.qml:33-40`).
    pub fn wide(screen: (f32, f32), bar: f32) -> Self {
        Self {
            screen,
            bar,
            wide: true,
            body_height: 0.0,
            footer: true,
        }
    }

    /// The compact card: 420 px wide, or the screen less 40, and as tall as its title row, a body of `body_height` and its
    /// footer, plus its padding.
    pub fn compact(screen: (f32, f32), bar: f32, body_height: f32) -> Self {
        Self {
            screen,
            bar,
            wide: false,
            body_height,
            footer: true,
        }
    }

    /// Whether the compact card's footer row has a button to show. A footer with none is 0 high, but its gap above stays, as the
    /// QML's `ColumnLayout` keeps the spacing of a `RowLayout` whose children are all hidden: the card is 36 px shorter.
    pub fn with_footer(mut self, shown: bool) -> Self {
        self.footer = shown;
        self
    }

    /// Whether the footer row of the compact card is 36 high (see [`with_footer`](Self::with_footer)).
    pub fn has_footer(&self) -> bool {
        self.footer
    }

    /// The height of the compact card's footer row.
    fn footer_row(&self) -> f32 {
        if self.footer { COMPACT_ROW } else { 0.0 }
    }

    /// Whether the card is the wide one.
    pub fn is_wide(&self) -> bool {
        self.wide
    }

    /// The size of the display.
    pub fn screen(&self) -> (f32, f32) {
        self.screen
    }

    /// The card's size: `frameWidth` and `frameHeight` of the wide card, or the compact card's own.
    pub fn frame(&self) -> (f32, f32) {
        let (width, height) = self.screen;
        if self.wide {
            let margin = (height * 0.04).round();
            let frame_width = (width * 0.9)
                .min((height - self.bar - 2.0 * margin) * 16.0 / 9.0)
                .round()
                .max(0.0);
            (frame_width, (frame_width * 9.0 / 16.0).round())
        } else {
            let frame_width = COMPACT_WIDTH.min(width - COMPACT_MARGIN);
            (
                frame_width,
                COMPACT_ROW
                    + COMPACT_GAP
                    + self.body_height
                    + COMPACT_GAP
                    + self.footer_row()
                    + 2.0 * COMPACT_PAD,
            )
        }
    }

    /// The scale of type and gaps: 1.08 at 1280 by 800 and 1.5 from 1080 lines up for the wide card, 1 for the compact one
    /// (`KioskCard.uiScale`).
    pub fn ui_scale(&self) -> f32 {
        if self.wide {
            (self.frame().1 / 600.0).clamp(1.0, 1.5)
        } else {
            1.0
        }
    }

    /// The padding round the wide card's content: 6% of its height (`framePad`).
    pub fn pad(&self) -> f32 {
        (self.frame().1 * 0.06).round()
    }

    /// The height of the footer's buttons: `round(44 uiScale)`.
    pub fn footer(&self) -> f32 {
        (44.0 * self.ui_scale()).round()
    }

    /// The card's top left corner on the display: centred, and lower by half the bar in the wide card or by 4% of the height in
    /// the compact one (`KioskScreen.qml:148`).
    pub fn origin(&self) -> (f32, f32) {
        let (frame_width, frame_height) = self.frame();
        let (width, height) = self.screen;
        let offset = if self.wide {
            (self.bar / 2.0).round()
        } else {
            (height * 0.04).round()
        };
        (
            ((width - frame_width) / 2.0).round(),
            ((height - frame_height) / 2.0 + offset).round(),
        )
    }

    /// What the wide card holds, inside its padding.
    pub fn inner(&self) -> (f32, f32) {
        let (width, height) = self.frame();
        let pad = self.pad();
        ((width - 2.0 * pad).max(0.0), (height - 2.0 * pad).max(0.0))
    }

    /// The width of the left column of the wide card.
    pub fn left_width(&self) -> f32 {
        (self.inner().0 * LEFT_RATIO).round()
    }

    /// The size of a page's room in the wide card: the right column, or under the header when `body_full`, whose height is
    /// `header` (the title and lead). The page is laid out in a box of this size.
    pub fn body(&self, body_full: bool, header: f32) -> (f32, f32) {
        let (inner_width, inner_height) = self.inner();
        let pad = self.pad();
        if body_full {
            let used = header + pad * 0.6;
            (
                inner_width,
                (inner_height - self.footer() - pad * 0.6 - used).max(0.0),
            )
        } else {
            let right = self.left_width() + pad;
            (
                (inner_width - right).max(0.0),
                (inner_height - self.footer() - pad * 0.6).max(0.0),
            )
        }
    }

    /// The title's size: 34 px, 26 px over a full body, times the scale, rounded (`KioskCard.qml:166`).
    fn title_px(&self, body_full: bool) -> f32 {
        ((if body_full { 26.0 } else { 34.0 }) * self.ui_scale()).round()
    }

    /// The lead's size: 17 px times the scale, rounded (`KioskCard.qml:177`).
    fn lead_px(&self) -> f32 {
        (17.0 * self.ui_scale()).round()
    }

    /// The gap between the title and the lead: 14 px times the scale, rounded (`KioskCard.qml:157`).
    fn header_gap(&self) -> f32 {
        (14.0 * self.ui_scale()).round()
    }

    /// The height of the wide card's header, a title of one line over `lead_lines` lines of lead (none: no lead). Each line
    /// of a Qt `Text` is the face's natural line times its `lineHeight`, and the column puts the gap between the two
    /// (`KioskCard.qml:152-180`, [`crate::line_height`]). What a page that sizes itself before the card has laid it out passes
    /// to [`body`](Self::body) when `body_full`.
    pub fn header(&self, body_full: bool, lead_lines: usize) -> f32 {
        let title = natural_line(self.title_px(body_full), false) * TITLE_LINE_HEIGHT;
        if lead_lines == 0 {
            return title;
        }
        let lead = natural_line(self.lead_px(), false) * LEAD_LINE_HEIGHT;
        title + self.header_gap() + lead * lead_lines as f32
    }
}

/// What the card says and which buttons it has (the properties of `KioskScreen.qml:21-35`).
#[derive(Clone, Debug, PartialEq)]
pub struct KioskChrome {
    /// The card's title.
    pub title: String,
    /// One or two sentences under the title, on the left of the wide card.
    pub lead: String,
    /// The back button shows, and Escape goes back.
    pub back: bool,
    /// The primary button's text.
    pub primary: String,
    pub primary_enabled: bool,
    pub primary_visible: bool,
    /// The secondary button's text and icon.
    pub secondary: String,
    pub secondary_icon: Option<String>,
    pub secondary_visible: bool,
    /// Wide card: the title and lead run across the top and the page takes the whole width.
    pub body_full: bool,
}

impl Default for KioskChrome {
    fn default() -> Self {
        Self {
            title: String::new(),
            lead: String::new(),
            back: false,
            primary: String::new(),
            primary_enabled: true,
            primary_visible: true,
            secondary: String::new(),
            secondary_icon: None,
            secondary_visible: false,
            body_full: false,
        }
    }
}

/// What a person did on the card.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KioskEvent {
    /// The back button, or Escape while it shows.
    Back,
    /// The primary button, or Return while it shows and is enabled and no text field has the keyboard.
    Primary,
    /// The secondary button.
    Secondary,
}

/// The centred card of a kiosk screen: the back button, title and lead, the page, and the secondary and primary actions. Return
/// takes the primary action, and Escape the back button, as `KioskScreen.qml:169-184` has it; a text field that has the keyboard
/// keeps Return for itself ([`kiosk_field`](super::kiosk_field)).
pub fn kiosk_card(
    metrics: KioskMetrics,
    chrome: KioskChrome,
    body: impl Into<Element>,
    on_event: impl Into<EventHandler<KioskEvent>>,
) -> KioskCard {
    KioskCard {
        metrics,
        chrome,
        body: body.into(),
        draw: ChromeDraw::Tree,
        on_event: on_event.into(),
    }
}

/// See [`kiosk_card`].
#[derive(PartialEq)]
pub struct KioskCard {
    metrics: KioskMetrics,
    chrome: KioskChrome,
    body: Element,
    draw: ChromeDraw,
    on_event: EventHandler<KioskEvent>,
}

impl KioskCard {
    /// Who draws the card's corners and its outline: the tree ([`ChromeDraw::Tree`], the default) or the host as node effects
    /// ([`ChromeDraw::Host`]), which leaves the 1 px ring round the card clear for the host's outline.
    pub fn draw(mut self, draw: ChromeDraw) -> Self {
        self.draw = draw;
        self
    }
}

impl Component for KioskCard {
    fn render(&self) -> impl IntoElement {
        let tokens = use_tokens();
        let metrics = self.metrics;
        let chrome = &self.chrome;
        let root = use_a11y();
        // Return and Escape are the card's whatever has the keyboard, so the card takes it when the page changes: the control
        // that had it may be gone with the page.
        use_side_effect_with_deps(
            &(chrome.title.clone(), chrome.lead.clone()),
            move |_: &(String, String)| root.request_focus(),
        );

        let (frame_width, frame_height) = metrics.frame();
        let ui = metrics.ui_scale();
        let pad = metrics.pad();
        let surface = super::paint(DeskPaint::Popup).color(&tokens);
        let ring = white(0.12);

        let can_primary = chrome.primary_visible && chrome.primary_enabled;
        let can_back = chrome.back;
        let key_events = self.on_event.clone();
        let on_key_down = move |event: Event<KeyboardEventData>| match &event.key {
            Key::Named(NamedKey::Enter) if can_primary => {
                event.stop_propagation();
                key_events.call(KioskEvent::Primary);
            }
            Key::Named(NamedKey::Escape) if can_back => {
                event.stop_propagation();
                key_events.call(KioskEvent::Back);
            }
            _ => {}
        };

        let content = if metrics.is_wide() {
            self.wide(&tokens, ui, pad)
        } else {
            self.compact(&tokens)
        };

        // The fill sits 1 px inside the frame so that the outline's ring is all that is there: it blends over the picture behind
        // the card, as the QML's border does, and a host that draws the outline as a node effect gets the ring clear.
        let fill = rect()
            .position(Position::new_absolute().top(1.0).left(1.0))
            // ui-lint: allow(the card's inner box is the measured frame less its 1 px outline)
            .width(Size::px(frame_width - 2.0))
            // ui-lint: allow(the card's inner box is the measured frame less its 1 px outline)
            .height(Size::px(frame_height - 2.0));
        let fill = match self.draw {
            ChromeDraw::Tree => filled_round(fill, CARD_RADIUS - 1.0, surface),
            ChromeDraw::Host => filled_round(fill, 0.0, surface),
        };
        let frame = rect()
            .component("KioskCard")
            .a11y_id(root)
            .a11y_focusable(true)
            .a11y_auto_focus(true)
            .a11y_role(AccessibilityRole::Group)
            .a11y_alt(chrome.title.clone())
            .on_key_down(on_key_down)
            .width(Size::px(frame_width))
            .height(Size::px(frame_height));
        let frame = match self.draw {
            ChromeDraw::Tree => outlined_frame(frame, CARD_RADIUS, ring, None),
            ChromeDraw::Host => frame,
        };
        frame.child(fill).child(content)
    }
}

impl KioskCard {
    /// The wide card's content (`KioskCard.qml:127-217`): the back button, the title and lead, the page, and the two actions.
    fn wide(&self, tokens: &Tokens, ui: f32, pad: f32) -> Element {
        let metrics = self.metrics;
        let chrome = &self.chrome;
        let (inner_width, inner_height) = metrics.inner();
        let left = metrics.left_width();
        let footer = metrics.footer();
        let text = DeskPaint::Text.color(tokens);
        let muted = DeskPaint::Muted.color(tokens);
        let title_px = metrics.title_px(chrome.body_full);
        let lead_px = metrics.lead_px();
        let gap = metrics.header_gap();

        let header_width = if chrome.body_full {
            inner_width - (44.0 * ui).round()
        } else {
            left - pad * 0.5
        };
        // `KioskCard.qml:159-179`: the title has `lineHeight: 1.05`, the lead `1.25`, each a multiple of the face's natural line.
        let header = rect()
            .width(Size::px(header_width))
            .child(px_qml_paragraph(
                DESK_TEXT.semibold(),
                tokens,
                chrome.title.clone(),
                title_px,
                TITLE_LINE_HEIGHT,
                text,
            ))
            .maybe_child((!chrome.lead.is_empty()).then(|| {
                rect()
                    .width(Size::fill())
                    .tw(tokens, &[pt(Space::new(gap, gap))])
                    .child(px_qml_paragraph(
                        DESK_TEXT,
                        tokens,
                        chrome.lead.clone(),
                        lead_px,
                        LEAD_LINE_HEIGHT,
                        muted,
                    ))
            }));

        let page = if chrome.body_full {
            // The title and lead run across the top, indented past the back button; the page takes what is left between them
            // and the footer.
            let indent = (44.0 * ui).round();
            let header = rect()
                .width(Size::px(inner_width))
                .tw(tokens, &[pl(Space::new(indent, indent))])
                .child(header);
            rect()
                .width(Size::px(inner_width))
                .height(Size::px(inner_height))
                .child(header)
                .child(
                    rect()
                        .width(Size::px(inner_width))
                        // ui-lint: allow(the gap under the title is 0.6 of the card's measured padding)
                        .height(Size::px((pad * 0.6).round())),
                )
                .child(
                    // The room under the body (the gap and the footer) is the wrapper's own padding: a flex child sized next to a
                    // spacer sibling takes the spacer's room too, and the page ran over the buttons.
                    rect()
                        .width(Size::px(inner_width))
                        .height(Size::flex(1.0))
                        // ui-lint: allow(the gap over the footer is 0.6 of the card's measured padding)
                        .padding(Gaps::new(0.0, 0.0, (pad * 0.6).round() + footer, 0.0))
                        .child(self.body.clone()),
                )
        } else {
            let (body_width, body_height) = metrics.body(false, 0.0);
            let right = left + pad;
            rect()
                .width(Size::px(inner_width))
                .height(Size::px(inner_height))
                .child(
                    rect()
                        .position(
                            Position::new_absolute()
                                .top((inner_height * 0.2).round())
                                .left(0.0),
                        )
                        .child(header),
                )
                .child(
                    rect()
                        .position(Position::new_absolute().top(0.0).left(right))
                        .width(Size::px(body_width))
                        .height(Size::px(body_height))
                        .child(self.body.clone()),
                )
        };

        let on_back = self.on_event.clone();
        let on_primary = self.on_event.clone();
        let on_secondary = self.on_event.clone();
        let back = chrome.back.then(|| {
            rect()
                .position(Position::new_absolute().top(0.0).left(0.0))
                .child(
                    desk_button("", move |()| on_back.call(KioskEvent::Back))
                        .icon("go-previous-symbolic")
                        .flat()
                        .height_px((40.0 * ui).round())
                        .width_px((40.0 * ui).round())
                        .name(crate::tr!("ui-kiosk-back")),
                )
        });
        let secondary = (chrome.secondary_visible).then(|| {
            let button = desk_button(chrome.secondary.clone(), move |()| {
                on_secondary.call(KioskEvent::Secondary)
            })
            .flat()
            .height_px(footer);
            let button = match &chrome.secondary_icon {
                Some(icon) => button.icon(icon.clone()),
                None => button,
            };
            rect()
                .position(Position::new_absolute().bottom(0.0).left(0.0))
                .child(button)
        });
        let primary = chrome.primary_visible.then(|| {
            rect()
                .position(Position::new_absolute().bottom(0.0).right(0.0))
                .child(
                    desk_button(chrome.primary.clone(), move |()| {
                        on_primary.call(KioskEvent::Primary)
                    })
                    .tone(ButtonTone::Primary)
                    .enabled(chrome.primary_enabled)
                    .height_px(footer)
                    .width_px((150.0 * ui).round()),
                )
        });
        rect()
            .position(Position::new_absolute().top(pad).left(pad))
            .width(Size::px(inner_width))
            .height(Size::px(inner_height))
            .child(page)
            .maybe_child(back)
            .maybe_child(secondary)
            .maybe_child(primary)
            .into_element()
    }

    /// The compact card's content (`KioskCard.qml:60-125`): a title row with an optional back button, the body, the footer.
    fn compact(&self, tokens: &Tokens) -> Element {
        let metrics = self.metrics;
        let chrome = &self.chrome;
        let (frame_width, _) = metrics.frame();
        let inner = frame_width - 2.0 * COMPACT_PAD;
        let text = DeskPaint::Text.color(tokens);
        let on_back = self.on_event.clone();
        let on_primary = self.on_event.clone();
        let on_secondary = self.on_event.clone();
        let back = if chrome.back {
            desk_button("", move |()| on_back.call(KioskEvent::Back))
                .icon("go-previous-symbolic")
                .flat()
                .width_px(COMPACT_ROW)
                .height_px(COMPACT_ROW)
                .name(crate::tr!("ui-kiosk-back"))
                .into_element()
        } else {
            rect()
                .width(Size::px(COMPACT_ROW))
                .height(Size::px(COMPACT_ROW))
                .into_element()
        };
        let title = rect()
            .width(Size::flex(1.0))
            .height(Size::px(COMPACT_ROW))
            .tw(tokens, &[justify(Align::Center)])
            .child(
                px_label(
                    DESK_TEXT.semibold(),
                    tokens,
                    chrome.title.clone(),
                    DESK_TEXT.size.px() + 3.0,
                    text,
                )
                .max_lines(1)
                .text_overflow(TextOverflow::Ellipsis)
                .text_align(TextAlign::Center)
                .width(Size::fill()),
            );
        let title_row = rect()
            .width(Size::px(inner))
            .height(Size::px(COMPACT_ROW))
            .tw(tokens, &[flex_row(), grow_children(), items(Align::Center)])
            .child(back)
            .child(title)
            .child(
                rect()
                    .width(Size::px(COMPACT_ROW))
                    .height(Size::px(COMPACT_ROW)),
            );
        let secondary = chrome.secondary_visible.then(|| {
            let button = desk_button(chrome.secondary.clone(), move |()| {
                on_secondary.call(KioskEvent::Secondary)
            })
            .flat();
            match &chrome.secondary_icon {
                Some(icon) => button.icon(icon.clone()),
                None => button,
            }
        });
        let primary = chrome.primary_visible.then(|| {
            desk_button(chrome.primary.clone(), move |()| {
                on_primary.call(KioskEvent::Primary)
            })
            .tone(ButtonTone::Primary)
            .enabled(chrome.primary_enabled)
            .width_px(COMPACT_PRIMARY)
        });
        let footer = rect()
            .width(Size::px(inner))
            .height(Size::px(metrics.footer_row()))
            .tw(
                tokens,
                &[flex_row(), items(Align::Center), justify(Align::Between)],
            )
            .child(rect().tw(tokens, &[flex_row()]).maybe_child(secondary))
            .maybe_child(primary);
        rect()
            .position(Position::new_absolute().top(COMPACT_PAD).left(COMPACT_PAD))
            .width(Size::px(inner))
            .child(title_row)
            .child(
                rect()
                    .width(Size::px(inner))
                    .height(Size::px(metrics.body_height))
                    .tw(tokens, &[my(S2)])
                    .child(self.body.clone()),
            )
            .child(footer)
            .into_element()
    }
}

// ---- Pages ---------------------------------------------------------------------------------------------------------------

/// The pages of a card, one on show and, for 120 ms after a change, the one that left (`KioskPageStack.qml`, `KioskPage.qml`):
/// the leaving page fades out and slides 16 px, the entering page does the reverse, over `Theme.motion`. The page is passed as
/// its `key` and its element each time; a new `key` is a change of page, `forward` says in which direction it went. The stack keeps the
/// element of the page that left for as long as its fade takes, so the caller never holds two pages.
///
/// Where a page rests while it is hidden follows the direction of the last change, as the QML's does: a page enters from the side
/// the pages went to last time, and leaves for the side of the change it leaves with.
pub fn kiosk_page_stack(
    key: impl Into<String>,
    forward: bool,
    page: impl Into<Element>,
) -> KioskPageStack {
    KioskPageStack {
        key: key.into(),
        forward,
        page: page.into(),
    }
}

/// See [`kiosk_page_stack`].
#[derive(PartialEq)]
pub struct KioskPageStack {
    key: String,
    forward: bool,
    page: Element,
}

/// The page that is leaving and the side the entering page came from.
#[derive(Clone)]
struct Change {
    leaving: (String, Element),
    from: f32,
    toward: f32,
}

impl Component for KioskPageStack {
    fn render(&self) -> impl IntoElement {
        let tokens = use_tokens();
        // The page of the previous render, and the side hidden pages rest on (the QML starts with `forward` true: the right).
        let last = use_hook(|| Rc::new(RefCell::new((self.key.clone(), self.page.clone()))));
        let rest = use_hook(|| Rc::new(Cell::new(PAGE_SLIDE)));
        let change = use_hook(|| Rc::new(RefCell::new(None::<Change>)));
        {
            let mut last = last.borrow_mut();
            if last.0 != self.key {
                let toward = if self.forward {
                    PAGE_SLIDE
                } else {
                    -PAGE_SLIDE
                };
                *change.borrow_mut() = Some(Change {
                    leaving: last.clone(),
                    from: rest.get(),
                    toward,
                });
                rest.set(toward);
            }
            *last = (self.key.clone(), self.page.clone());
        }
        let ms = DeskMotion::Quick.duration(&tokens);
        let change = change.borrow().clone();
        let leaving = change.as_ref().map(|change| {
            StackSlot {
                page: change.leaving.1.clone(),
                active: false,
                from: 0.0,
                entering: false,
                toward: change.toward,
                ms,
            }
            .into_element()
        });
        let leaving = leaving.map(|slot| {
            let key = change
                .as_ref()
                .map_or_else(String::new, |c| c.leaving.0.clone());
            rect().key(key).child(slot)
        });
        let current = StackSlot {
            page: self.page.clone(),
            active: true,
            from: change.as_ref().map_or(0.0, |change| change.from),
            entering: change.is_some(),
            toward: 0.0,
            ms,
        }
        .into_element();
        let current = rect().key(self.key.clone()).child(current);
        rect()
            .component("KioskPageStack")
            .width(Size::fill())
            .height(Size::fill())
            .maybe_child(leaving)
            .child(current)
    }
}

/// One page of the stack with its own fade and slide.
#[derive(PartialEq)]
struct StackSlot {
    page: Element,
    active: bool,
    /// Where an entering page starts, `x`.
    from: f32,
    /// The page mounts on its way in.
    entering: bool,
    /// Where a hidden page goes, `x`.
    toward: f32,
    ms: u64,
}

impl Component for StackSlot {
    fn render(&self) -> impl IntoElement {
        let (opacity_to, x_to) = if self.active {
            (1.0, 0.0)
        } else {
            (0.0, self.toward)
        };
        // A page that leaves starts from where it rests, a page that enters from the side it comes from.
        let (opacity_from, x_from) = if self.entering {
            (0.0, self.from)
        } else if self.active {
            (opacity_to, x_to)
        } else {
            (1.0, 0.0)
        };
        // Opacity along a straight line, the slide out cubic (`KioskPage.qml:14-33`).
        let opacity = use_tween_eased(
            opacity_from,
            opacity_to,
            self.ms,
            Function::Linear,
            Ease::InOut,
        );
        let x = use_tween_eased(x_from, x_to, self.ms, Function::Cubic, Ease::Out);
        let shown = self.active || opacity > 0.001;
        let slot = rect()
            .position(Position::new_absolute().top(0.0).left(0.0))
            .width(Size::fill())
            .height(Size::fill());
        if !shown {
            return slot.interactive(false);
        }
        slot.opacity(opacity)
            .offset_x(x)
            .interactive(self.active)
            .child(self.page.clone())
    }
}

// ---- The screen ----------------------------------------------------------------------------------------------------------

/// A kiosk screen (`KioskScreen.qml`): the picture behind, and the card on it. With [`ChromeDraw::Tree`] the screen draws the
/// tint under the picture (the accent darkened 1.7 times at the top and 3.6 times at the bottom), the picture blurred where there
/// is one, and a black scrim at 0.18 that keeps the card readable on a bright picture; with [`ChromeDraw::Host`] it draws none of
/// it and the host puts them behind. The card is at [`KioskMetrics::origin`].
pub fn kiosk_screen(metrics: KioskMetrics, card: KioskCard) -> KioskScreen {
    KioskScreen {
        metrics,
        card: Some(card.into_element()),
        picture: None,
        pre_blurred: false,
        draw: ChromeDraw::Tree,
    }
}

/// A kiosk screen that shows no card: an output that is not the one a person works on (`KioskScreen.qml:163`).
pub fn kiosk_backdrop(metrics: KioskMetrics) -> KioskScreen {
    KioskScreen {
        metrics,
        card: None,
        picture: None,
        pre_blurred: false,
        draw: ChromeDraw::Tree,
    }
}

/// See [`kiosk_screen`].
#[derive(PartialEq)]
pub struct KioskScreen {
    metrics: KioskMetrics,
    card: Option<Element>,
    picture: Option<PathBuf>,
    pre_blurred: bool,
    draw: ChromeDraw,
}

impl KioskScreen {
    /// The picture under the card; it is blurred where the screen draws it, unless it is [already blurred](Self::pre_blurred).
    pub fn picture(mut self, picture: Option<PathBuf>) -> Self {
        self.picture = picture;
        self
    }

    /// The picture is the blurred copy that sits beside a sharp one (`KioskScreen.qml:18, 81-89`): it is drawn as it is. The sharp
    /// picture is blurred in place, as the QML's fallback does while the copy is missing.
    pub fn pre_blurred(mut self, pre_blurred: bool) -> Self {
        self.pre_blurred = pre_blurred;
        self
    }

    /// Who draws the tint, the picture and the scrim: the tree (the default) or the host.
    pub fn draw(mut self, draw: ChromeDraw) -> Self {
        self.draw = draw;
        self
    }
}

impl Component for KioskScreen {
    fn render(&self) -> impl IntoElement {
        let tokens = use_tokens();
        let (width, height) = self.metrics.screen();
        let backdrop = (self.draw == ChromeDraw::Tree).then(|| {
            let accent = Paint::Accent.color(&tokens);
            let tint = gradient_fill(
                rect()
                    .position(Position::new_absolute().top(0.0).left(0.0))
                    .width(Size::px(width))
                    .height(Size::px(height)),
                LinearGradient::new()
                    .angle(0.0)
                    .stop(GradientStop::new(qt_darker(accent, 1.7), 0.0))
                    .stop(GradientStop::new(qt_darker(accent, 3.6), 100.0)),
            );
            let picture = self.picture.as_ref().map(|path| {
                // The viewer is the scrim's sibling, not inside a box of its own: the tree paints a layer at a time and a node one level
                // down is a layer above, so a picture one box deeper than the scrim would be drawn over it.
                let viewer = ImageViewer::new(path.clone())
                    .position(Position::new_absolute().top(0.0).left(0.0))
                    .width(Size::px(width))
                    .height(Size::px(height))
                    .aspect_ratio(AspectRatio::Max)
                    .image_cover(ImageCover::Center);
                if self.pre_blurred {
                    viewer
                } else {
                    viewer.blur(BACKDROP_BLUR)
                }
            });
            let scrim = filled_round(
                rect()
                    .position(Position::new_absolute().top(0.0).left(0.0))
                    .width(Size::px(width))
                    .height(Size::px(height)),
                0.0,
                // ui-lint: allow(the scrim's black at 0.18 is the QML's own value, over any picture)
                Color::from_af32rgb(0.18, 0, 0, 0),
            );
            clipped(rect().width(Size::px(width)).height(Size::px(height)))
                .child(tint)
                .maybe_child(picture)
                .child(scrim)
        });
        let (x, y) = self.metrics.origin();
        let card = self.card.clone().map(|card| {
            rect()
                .position(Position::new_absolute().top(y).left(x))
                .child(card)
        });
        rect()
            .component("KioskScreen")
            .width(Size::px(width))
            .height(Size::px(height))
            .maybe_child(backdrop)
            .maybe_child(card)
    }
}

/// The position of the bar of an indeterminate progress track, 0 to 1 along in-out quad as `phase` runs from 0 to 1 (a loop of
/// 1400 ms, `InstallerProgressPage.qml:48-60`); it starts again at 0 when the phase does.
pub fn kiosk_sweep(phase: f32) -> f32 {
    let t = phase.clamp(0.0, 1.0);
    if t < 0.5 {
        2.0 * t * t
    } else {
        1.0 - (-2.0 * t + 2.0).powi(2) / 2.0
    }
}
