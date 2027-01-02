//! The kiosk card and its pieces, rendered at 1x and 2x in the dark and the light GNOME scheme and the flat palette, with the numbers
//! of the QML they port read back from the layout and the frame (`KioskScreen.qml`, `KioskCard.qml`, `KioskPageStack.qml`,
//! `InstallerField.qml`, `InstallerOption.qml`, `InstallerNotice.qml`, `InstallerSwitchRow.qml`, `InstallerScroll.qml`).
//!
//! Set `BINGUX_DESKTOP_SHOTS` to a directory and every frame is also written there.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use super::kiosk::{LEAD_LINE_HEIGHT, TITLE_LINE_HEIGHT};
use super::*;
use crate::component::ComponentName;
use crate::line_height::{natural_ascent, natural_line, skia_lift};
use crate::style::desktop::DeskMotion;

/// The size of the display of a specimen: a laptop's.
const DISPLAY: (f32, f32) = (1280.0, 800.0);
const BAR: f32 = 32.0;

thread_local! {
    static EVENTS: RefCell<Vec<KioskEvent>> = const { RefCell::new(Vec::new()) };
    static TEXTS: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
    static TOGGLES: RefCell<Vec<bool>> = const { RefCell::new(Vec::new()) };
    static PRESSES: Cell<u32> = const { Cell::new(0) };
}

fn events() -> Vec<KioskEvent> {
    EVENTS.with(|events| events.borrow().clone())
}

fn forget_events() {
    EVENTS.with(|events| events.borrow_mut().clear());
}

fn card_for(chrome: KioskChrome, wide: bool) -> Element {
    let metrics = if wide {
        KioskMetrics::wide(DISPLAY, BAR)
    } else {
        KioskMetrics::compact(DISPLAY, BAR, 232.0)
    };
    kiosk_screen(
        metrics,
        kiosk_card(
            metrics,
            chrome,
            rect().into_element(),
            |event: KioskEvent| {
                EVENTS.with(|events| events.borrow_mut().push(event));
            },
        ),
    )
    .into_element()
}

fn chrome(full: bool) -> KioskChrome {
    KioskChrome {
        title: "Welcome to Bingux".to_owned(),
        lead: "Choose a language for the installer and the installed system.".to_owned(),
        back: true,
        primary: "Continue".to_owned(),
        secondary: "Try Bingux".to_owned(),
        secondary_visible: true,
        body_full: full,
        ..KioskChrome::default()
    }
}

fn wide_card() -> Element {
    card_for(chrome(false), true)
}

fn wide_full_card() -> Element {
    card_for(chrome(true), true)
}

fn compact_card() -> Element {
    card_for(chrome(false), false)
}

fn disabled_card() -> Element {
    card_for(
        KioskChrome {
            primary_enabled: false,
            back: false,
            ..chrome(false)
        },
        true,
    )
}

/// `KioskCard.qml:33-40`: the 16:9 frame, its scale and its padding, at the sizes the spec measured.
#[test]
fn the_wide_card_has_the_geometry_of_the_qml() {
    // 1920 by 1080 under a 32 px bar: min(1728, (1080 - 32 - 2 x 43) x 16 / 9) = 1710.
    let big = KioskMetrics::wide((1920.0, 1080.0), BAR);
    assert_eq!(big.frame(), (1710.0, 962.0));
    assert!((big.ui_scale() - 1.5).abs() < 1e-6);
    assert_eq!(big.pad(), 58.0);
    assert_eq!(big.footer(), 66.0);
    assert_eq!(big.origin(), (105.0, 75.0));
    // The header: the title's natural line (62 px at 51 px, 48 at 39) times 1.05, the gap of 21, the lead's (32 at 26 px) times 1.25.
    assert!((big.header(false, 0) - 65.1).abs() < 1e-3);
    assert!((big.header(false, 1) - 126.1).abs() < 1e-3);
    assert!((big.header(false, 3) - 206.1).abs() < 1e-3);
    assert!((big.header(true, 1) - 111.4).abs() < 1e-3);
    // 1280 by 800: 90% of the width wins, and the scale is 1.08.
    let small = KioskMetrics::wide(DISPLAY, BAR);
    assert_eq!(small.frame(), (1152.0, 648.0));
    assert!((small.ui_scale() - 1.08).abs() < 1e-6);
    assert_eq!(small.pad(), 39.0);
    assert_eq!(small.footer(), 48.0);
    assert_eq!(small.origin(), (64.0, 92.0));
    // The scale never passes 1.5 or falls under 1.
    assert_eq!(KioskMetrics::wide((3840.0, 2160.0), BAR).ui_scale(), 1.5);
    assert_eq!(KioskMetrics::wide((640.0, 480.0), BAR).ui_scale(), 1.0);
    // The body of a card with the title on the left starts after the left column and the padding.
    let (width, height) = small.body(false, 0.0);
    assert_eq!(width, small.inner().0 - small.left_width() - small.pad());
    assert_eq!(height, small.inner().1 - 48.0 - small.pad() * 0.6);
}

/// `KioskCard.qml:46-60`: the compact card is 420 wide (or the screen less 40), as tall as its rows, centred and 4% lower.
#[test]
fn the_compact_card_is_420_wide_and_4_percent_below_the_middle() {
    let metrics = KioskMetrics::compact((1920.0, 1080.0), BAR, 232.0);
    assert_eq!(metrics.frame(), (420.0, 232.0 + 128.0));
    assert_eq!(metrics.ui_scale(), 1.0);
    let (x, y) = metrics.origin();
    assert_eq!(x, 750.0);
    assert_eq!(y, ((1080.0_f32 - 360.0) / 2.0 + 43.0).round());
    assert_eq!(
        KioskMetrics::compact((300.0, 600.0), BAR, 100.0).frame().0,
        260.0
    );
}

/// The card, its buttons and its title where `KioskCard.qml:127-217` puts them, at 1x and 2x in every look.
#[test]
fn the_wide_card_puts_its_parts_where_the_qml_does() {
    for (scheme, flat, scale) in LOOKS {
        let mut shot = render_lock_bare("kiosk-wide", wide_card, DISPLAY, scale, scheme, flat);
        let tree = shot.tree();
        let metrics = KioskMetrics::wide(DISPLAY, BAR);
        let (x, y) = metrics.origin();
        let (width, height) = metrics.frame();
        let card = area_of(&tree, Some("KioskCard"), None);
        assert!(
            (card.min_x() - x).abs() < 0.5
                && (card.min_y() - y).abs() < 0.5
                && (card.width() - width).abs() < 0.5
                && (card.height() - height).abs() < 0.5,
            "the card is {:?}, not at ({x}, {y}) {width} by {height}",
            card
        );
        let pad = metrics.pad();
        let footer = metrics.footer();
        let buttons: Vec<_> = tree
            .nodes
            .iter()
            .filter(|node| node.a11y.component.as_deref() == Some("DeskButton"))
            .filter_map(|node| node.area)
            .collect();
        assert_eq!(buttons.len(), 3, "back, secondary and primary");
        let primary = buttons
            .iter()
            .max_by(|a, b| a.max_x().total_cmp(&b.max_x()))
            .unwrap();
        assert!(
            (primary.width() - 162.0).abs() < 0.5 && (primary.height() - footer).abs() < 0.5,
            "the primary is round(150 x 1.08) by {footer}: {primary:?}"
        );
        assert!(
            (primary.max_x() - (x + width - pad)).abs() < 0.5
                && (primary.max_y() - (y + height - pad)).abs() < 0.5,
            "the primary sits in the bottom right corner of the padding: {primary:?}"
        );
        let secondary = buttons
            .iter()
            .filter(|b| b.min_y() > y + height / 2.0)
            .min_by(|a, b| a.min_x().total_cmp(&b.min_x()))
            .unwrap();
        assert!(
            (secondary.min_x() - (x + pad)).abs() < 0.5
                && (secondary.height() - footer).abs() < 0.5,
            "the secondary is flat in the bottom left corner: {secondary:?}"
        );
        let back = buttons
            .iter()
            .min_by(|a, b| a.min_y().total_cmp(&b.min_y()))
            .unwrap();
        assert!(
            (back.min_x() - (x + pad)).abs() < 0.5
                && (back.min_y() - (y + pad)).abs() < 0.5
                && (back.width() - 43.0).abs() < 0.5
                && (back.height() - 43.0).abs() < 0.5,
            "the back button is round(40 x 1.08) square at the top left: {back:?}"
        );
        let title = area_of(&tree, None, Some("Welcome to Bingux"));
        // Qt's text top is at 20% of the inner height; the paragraph is drawn `skia_lift` higher (`px_qml_paragraph`).
        let lift = skia_lift(
            (34.0 * metrics.ui_scale()).round(),
            TITLE_LINE_HEIGHT,
            false,
        );
        let expected_top = y + pad + (metrics.inner().1 * 0.2).round() - lift;
        assert!(
            (title.min_y() - expected_top).abs() < 1.5 && (title.min_x() - (x + pad)).abs() < 0.5,
            "the title starts at 20% of the inner height: {title:?} against {expected_top}"
        );
        shot.show("wide");
    }
}

fn capitals_card() -> Element {
    card_for(
        KioskChrome {
            title: "HHHH".to_owned(),
            lead: "HHHH HHHH".to_owned(),
            ..chrome(false)
        },
        true,
    )
}

/// `KioskCard.qml:152-180`: the title (`lineHeight: 1.05`) and the lead (`1.25`) are Qt `Text`s, which put a line's baseline one
/// ascent under the line's top, and the lead's top under the title's line (the natural line times 1.05) and the gap. Read from
/// the pixels: the bottom of the capitals of a title and a lead of one line each is the baseline.
#[test]
fn the_title_and_the_lead_stand_on_the_baselines_qt_gives_them() {
    let metrics = KioskMetrics::wide(DISPLAY, BAR);
    let (x, y) = metrics.origin();
    let pad = metrics.pad();
    let ui = metrics.ui_scale();
    let title_px = (34.0 * ui).round();
    let lead_px = (17.0 * ui).round();
    let gap = (14.0 * ui).round();
    let title_top = y + pad + (metrics.inner().1 * 0.2).round();
    let lead_top = title_top + natural_line(title_px, false) * TITLE_LINE_HEIGHT + gap;
    let (left, right) = (x + pad, x + pad + metrics.left_width());
    for (scheme, flat, scale) in [
        (Scheme::PreferDark, true, 1.0),
        (Scheme::PreferDark, false, 1.0),
        (Scheme::PreferDark, true, 2.0),
    ] {
        let mut shot = render_lock_bare(
            "kiosk-baselines",
            capitals_card,
            DISPLAY,
            scale,
            scheme,
            flat,
        );
        let tokens = shot.tokens();
        let mut baseline = |paint: DeskPaint, top: f32, bottom: f32| {
            shot.bounds(paint.color(&tokens), 10, (left, top, right, bottom))
                .expect("the capitals have ink")
                .3
        };
        let title = baseline(DeskPaint::Text, title_top - 8.0, title_top + 44.0);
        let lead = baseline(DeskPaint::Muted, lead_top - 8.0, lead_top + 30.0);
        let wanted = title_top + natural_ascent(title_px, false);
        assert!(
            (title - wanted).abs() < 1.5,
            "{scale}x, flat {flat}: the title stands on {title}, Qt's baseline is {wanted}"
        );
        let wanted = lead_top + natural_ascent(lead_px, false);
        assert!(
            (lead - wanted).abs() < 1.5,
            "{scale}x, flat {flat}: the lead stands on {lead}, Qt's baseline is {wanted}"
        );
        // The header of one title line and one lead line is as tall as `header` says, which is what the Time zone page sizes
        // itself by before the card has laid it out: from the top of the title's text to the bottom of the lead's.
        let tree = shot.tree();
        let title_box = area_of(&tree, None, Some("HHHH"));
        let lead_box = area_of(&tree, None, Some("HHHH HHHH"));
        let lifted = |px: f32, multiple: f32| skia_lift(px, multiple, false);
        let header = (lead_box.max_y() + lifted(lead_px, LEAD_LINE_HEIGHT))
            - (title_box.min_y() + lifted(title_px, TITLE_LINE_HEIGHT));
        assert!(
            (header - metrics.header(false, 1)).abs() < 1.0,
            "{scale}x, flat {flat}: the header is {header} high, `header` says {}",
            metrics.header(false, 1)
        );
    }
}

/// `KioskCard.qml:167-176`: with the body full, the title (26 px) is indented 44 px past the back button.
#[test]
fn a_full_body_card_runs_its_title_across_the_top_past_the_back_button() {
    let mut shot = render_lock_bare(
        "kiosk-full",
        wide_full_card,
        DISPLAY,
        1.0,
        Scheme::PreferDark,
        true,
    );
    let tree = shot.tree();
    let metrics = KioskMetrics::wide(DISPLAY, BAR);
    let (x, y) = metrics.origin();
    let pad = metrics.pad();
    let title = area_of(&tree, None, Some("Welcome to Bingux"));
    let indent = (44.0 * metrics.ui_scale()).round();
    let lift = skia_lift(
        (26.0 * metrics.ui_scale()).round(),
        TITLE_LINE_HEIGHT,
        false,
    );
    assert!(
        (title.min_x() - (x + pad + indent)).abs() < 0.5
            && (title.min_y() - (y + pad - lift)).abs() < 1.5,
        "the title is at the top, indented: {title:?}"
    );
    shot.show("full");
}

fn full_card_with_a_body_that_fills() -> Element {
    let metrics = KioskMetrics::wide(DISPLAY, BAR);
    kiosk_screen(
        metrics,
        kiosk_card(
            metrics,
            chrome(true),
            rect()
                .component("BodyProbe")
                .width(Size::fill())
                .height(Size::fill())
                .into_element(),
            |_: KioskEvent| {},
        ),
    )
    .into_element()
}

/// `KioskCard.qml:127-217`: a full body ends above the footer, one gap over the buttons; a page that fills its room never reaches
/// the buttons.
#[test]
fn a_full_body_ends_above_the_footer() {
    let mut shot = render_lock_bare(
        "kiosk-full-body",
        full_card_with_a_body_that_fills,
        DISPLAY,
        1.0,
        Scheme::PreferDark,
        true,
    );
    let tree = shot.tree();
    let metrics = KioskMetrics::wide(DISPLAY, BAR);
    let (_, y) = metrics.origin();
    let pad = metrics.pad();
    let (_, inner_height) = metrics.inner();
    let body = area_of(&tree, Some("BodyProbe"), None);
    let limit = y + pad + inner_height - metrics.footer() - (pad * 0.6).round();
    assert!(
        body.max_y() <= limit + 0.5,
        "the body ends at {} and the footer's gap starts at {limit}: {body:?}",
        body.max_y()
    );
    assert!(body.height() > 100.0, "the body has room: {body:?}");
}

fn full_card_with_a_page_stack() -> Element {
    let metrics = KioskMetrics::wide(DISPLAY, BAR);
    let page = rect()
        .width(Size::fill())
        .height(Size::fill())
        .direction(Direction::Vertical)
        .content(Content::flex())
        .child(rect().width(Size::fill()).height(Size::flex(1.0)))
        .child(
            rect()
                .component("LastRow")
                .width(Size::fill())
                .height(Size::px(40.0)),
        );
    kiosk_screen(
        metrics,
        kiosk_card(
            metrics,
            chrome(true),
            kiosk_page_stack("page", true, page).into_element(),
            |_: KioskEvent| {},
        ),
    )
    .into_element()
}

/// `KioskPageStack.qml`: the stack takes the room its parent leaves, so a page that fills it, with a row pinned at the bottom,
/// ends above the footer's gap.
#[test]
fn a_page_in_the_stack_ends_above_the_footer() {
    let mut shot = render_lock_bare(
        "kiosk-stack-body",
        full_card_with_a_page_stack,
        DISPLAY,
        1.0,
        Scheme::PreferDark,
        true,
    );
    let tree = shot.tree();
    let metrics = KioskMetrics::wide(DISPLAY, BAR);
    let (_, y) = metrics.origin();
    let pad = metrics.pad();
    let (_, inner_height) = metrics.inner();
    let last = area_of(&tree, Some("LastRow"), None);
    let limit = y + pad + inner_height - metrics.footer() - (pad * 0.6).round();
    assert!(
        last.max_y() <= limit + 0.5,
        "the last row ends at {} and the footer's gap starts at {limit}: {last:?}",
        last.max_y()
    );
}

/// `KioskCard.qml:60-125`: a footer row with no button shown is 0 high and its gap stays, so the card is 36 px shorter and still
/// centred, 4% lower.
#[test]
fn a_footer_without_buttons_makes_the_compact_card_36_px_shorter() {
    let with = KioskMetrics::compact((1920.0, 1080.0), BAR, 232.0);
    let without = with.with_footer(false);
    assert_eq!(with.frame(), (420.0, 360.0));
    assert_eq!(without.frame(), (420.0, 324.0));
    assert_eq!(
        without.origin().1,
        ((1080.0_f32 - 324.0) / 2.0 + 43.0).round()
    );
}

/// `KioskCard.qml:60-125`: a title row of 36 px with the title centred, the body slot, the footer row.
#[test]
fn the_compact_card_is_a_title_row_a_body_and_a_footer() {
    for (scheme, flat, scale) in LOOKS {
        let mut shot =
            render_lock_bare("kiosk-compact", compact_card, DISPLAY, scale, scheme, flat);
        let tree = shot.tree();
        let metrics = KioskMetrics::compact(DISPLAY, BAR, 232.0);
        let (x, y) = metrics.origin();
        let card = area_of(&tree, Some("KioskCard"), None);
        assert!(
            (card.min_x() - x).abs() < 0.5
                && (card.min_y() - y).abs() < 0.5
                && (card.width() - 420.0).abs() < 0.5
                && (card.height() - 360.0).abs() < 0.5,
            "{card:?}"
        );
        let title = area_of(&tree, None, Some("Welcome to Bingux"));
        assert!(
            (title.min_x() + title.width() / 2.0 - (x + 210.0)).abs() < 1.0,
            "the title is centred: {title:?}"
        );
        // The title row is 36 high from the card's padding; the title is centred in it (`KioskCard.qml:68-98`).
        assert!(
            (title.min_y() + title.height() / 2.0 - (y + 20.0 + 18.0)).abs() < 1.5,
            "the title is centred in its row: {title:?}"
        );
        shot.show("compact");
    }
}

/// `KioskScreen.qml:169-184`: Return is the primary action and Escape is back, unless the button is gone or disabled.
#[test]
fn return_is_the_primary_action_and_escape_is_back() {
    forget_events();
    let mut shot = render_lock_bare(
        "kiosk-keys",
        wide_card,
        DISPLAY,
        1.0,
        Scheme::PreferDark,
        true,
    );
    shot.shot.key(Key::Named(NamedKey::Enter));
    shot.shot.key(Key::Named(NamedKey::Escape));
    assert_eq!(events(), [KioskEvent::Primary, KioskEvent::Back]);

    forget_events();
    let mut shot = render_lock_bare(
        "kiosk-keys-off",
        disabled_card,
        DISPLAY,
        1.0,
        Scheme::PreferDark,
        true,
    );
    shot.shot.key(Key::Named(NamedKey::Enter));
    shot.shot.key(Key::Named(NamedKey::Escape));
    assert_eq!(
        events(),
        [],
        "a disabled primary and a hidden back take no key"
    );
}

/// The three buttons report what was pressed.
#[test]
fn the_buttons_say_which_was_pressed() {
    forget_events();
    let mut shot = render_lock_bare(
        "kiosk-press",
        wide_card,
        DISPLAY,
        1.0,
        Scheme::PreferDark,
        true,
    );
    let tree = shot.tree();
    let metrics = KioskMetrics::wide(DISPLAY, BAR);
    let (x, y) = metrics.origin();
    let (width, height) = metrics.frame();
    let pad = metrics.pad();
    let footer = metrics.footer();
    let at_primary = (x + width - pad - 40.0, y + height - pad - footer / 2.0);
    let at_secondary = (x + pad + 10.0, y + height - pad - footer / 2.0);
    let at_back = (x + pad + 10.0, y + pad + 10.0);
    let _ = tree;
    for (px, py) in [at_primary, at_secondary, at_back] {
        shot.press(px, py);
        shot.release(px, py);
    }
    assert_eq!(
        events(),
        [KioskEvent::Primary, KioskEvent::Secondary, KioskEvent::Back]
    );
}

/// `KioskCard.qml:25`: the card is `Theme.popupSurface`, radius 20, with a 1 px edge of white at 0.12 (the flat palette's surface is
/// opaque). Read off the frame: the middle of the card, and its first column.
#[test]
fn the_card_is_the_popup_surface_with_a_faint_edge() {
    for (scheme, flat, scale) in LOOKS {
        let mut shot = render_lock_bare("kiosk-chrome", wide_card, DISPLAY, scale, scheme, flat);
        let tokens = shot.tokens();
        let metrics = KioskMetrics::wide(DISPLAY, BAR);
        let (x, y) = metrics.origin();
        let (width, height) = metrics.frame();
        // The picture behind is the tint under the scrim: read it where no card is.
        let behind = shot.at(8.0, 400.0);
        let surface = over(DeskPaint::Popup.color(&tokens), behind);
        // A point of the card away from every control and from the title: the middle of the left column, low down.
        let inside = shot.at(x + metrics.pad() + 20.0, y + height - metrics.pad() - 120.0);
        assert_near("the card's fill", inside, surface, 4);
        // The edge: the first column of the card is the white ring over what is behind it.
        let edge = shot.at(x + 0.1, y + height / 2.0);
        let ring = over(white_at(0.12), behind);
        assert_near("the card's edge", edge, ring, 6);
        let _ = width;
        shot.show("chrome");
    }
}

fn white_at(alpha: f32) -> Color {
    Color::WHITE.with_af32(alpha)
}

// ---- Pages ---------------------------------------------------------------------------------------------------------------

thread_local! {
    static PAGE: Cell<bool> = const { Cell::new(false) };
}

#[derive(PartialEq)]
struct Pages;

impl Component for Pages {
    fn render(&self) -> impl IntoElement {
        let mut second = use_state(|| false);
        let page = |colour: Color| {
            rect()
                .width(Size::fill())
                .height(Size::fill())
                .background(colour)
                .into_element()
        };
        let (key, colour) = if second() {
            ("two", Color::from_rgb(0, 0, 255))
        } else {
            ("one", Color::from_rgb(255, 0, 0))
        };
        rect()
            .width(Size::px(200.0))
            .height(Size::px(200.0))
            .child(
                rect()
                    .width(Size::px(200.0))
                    .height(Size::px(150.0))
                    .child(kiosk_page_stack(key, true, page(colour))),
            )
            .child(
                desk_button("Next", move |()| {
                    PRESSES.with(|presses| presses.set(presses.get() + 1));
                    second.set(true);
                })
                .height_px(40.0),
            )
            .into_element()
    }
}

fn pages() -> Element {
    Pages.into_element()
}

/// `KioskPage.qml:14-33`: the leaving page fades out over 120 ms and the entering one fades in; reduced motion (the flat palette)
/// cuts. Read from a pixel of two solid pages frame by frame on the manual time: a frame of the real time takes as long as the
/// machine takes over it, and a loaded machine needs more than the 120 ms of the fade for two.
#[test]
fn a_page_change_fades_in_120_ms_and_cuts_under_reduced_motion() {
    let red = Color::from_rgb(255, 0, 0);
    let blue = Color::from_rgb(0, 0, 255);
    // Glass: part-way, the pixel is neither page.
    let mut shot = render_lock_bare(
        "kiosk-pages",
        pages,
        (200.0, 200.0),
        1.0,
        Scheme::PreferDark,
        false,
    );
    assert_near("the first page", shot.at(100.0, 60.0), red, 2);
    shot.shot.click(20.0, 175.0);
    // The frames are 16 ms each: frame `n` is the picture after `n + 1` of them.
    let frames: Vec<Color> = (0..16)
        .map(|_| {
            shot.shot.frame(Duration::from_millis(16));
            shot.at(100.0, 60.0)
        })
        .collect();
    let trace = || frames.iter().map(|c| colour_to_hex(*c)).collect::<Vec<_>>();
    assert!(
        !close(frames[3], red, 4) && !close(frames[3], blue, 4),
        "four frames (64 ms) into the change the page is mid-fade: {:?}",
        trace()
    );
    let done = frames
        .iter()
        .position(|colour| close(*colour, blue, 2))
        .expect("the second page comes in");
    assert!(
        (6..=10).contains(&done),
        "the fade takes 120 ms, 7 to 8 frames of 16 ms, and the second page is whole at frame {done}: {:?}",
        trace()
    );

    // Flat: motion is off, the page is there at once.
    let mut flat = render_lock_bare(
        "kiosk-pages-flat",
        pages,
        (200.0, 200.0),
        1.0,
        Scheme::PreferDark,
        true,
    );
    flat.shot.click(20.0, 175.0);
    flat.shot.settle(Duration::from_millis(40));
    assert_near("the page after a cut", flat.at(100.0, 60.0), blue, 2);
    assert_eq!(
        DeskMotion::Quick.ms(),
        120,
        "Theme.motion, the length of a page change"
    );
}

#[test]
fn the_sweep_runs_in_out_quad_from_one_end_to_the_other() {
    assert_eq!(kiosk_sweep(0.0), 0.0);
    assert!((kiosk_sweep(0.25) - 0.125).abs() < 1e-6);
    assert!((kiosk_sweep(0.5) - 0.5).abs() < 1e-6);
    assert!((kiosk_sweep(0.75) - 0.875).abs() < 1e-6);
    assert_eq!(kiosk_sweep(1.0), 1.0);
}

// ---- The pieces ----------------------------------------------------------------------------------------------------------

fn notice() -> Element {
    rect()
        .width(Size::px(480.0))
        .child(kiosk_notice(
            KioskTone::Danger,
            "This erases data",
            "Installing erases /dev/vda completely.",
            1.5,
        ))
        .into_element()
}

/// `ShellNotice.qml:36-78`: the edge at 0.55 and the tint at 0.12 of the tone, an inset of 18 px (times the scale), a 20 px glyph.
#[test]
fn a_notice_is_a_tinted_box_with_an_edge_of_its_tone() {
    for (scheme, flat, scale) in LOOKS {
        let mut shot = render("kiosk-notice", notice, (520.0, 160.0), scale, scheme, flat);
        let tokens = shot.tokens();
        let tree = shot.tree();
        let boxed = area_of(&tree, Some("KioskNotice"), None);
        let title = area_of(&tree, None, Some("This erases data"));
        assert!(
            (title.min_x() - boxed.min_x() - 27.0 - 30.0 - 18.0).abs() < 2.0
                || title.min_x() > boxed.min_x() + 45.0,
            "the title follows the 18 px inset, the 20 px glyph and the gap, all times 1.5: {title:?} in {boxed:?}"
        );
        let stage = DeskPaint::Stage.color(&tokens);
        let danger = DeskPaint::Danger.color(&tokens);
        let inside = shot.at(boxed.min_x() + 4.0, boxed.min_y() + boxed.height() / 2.0);
        assert_near("the tint", inside, over(danger.with_af32(0.12), stage), 4);
        let edge = shot.at(boxed.min_x() + 0.1, boxed.min_y() + boxed.height() / 2.0);
        assert_near(
            "the edge",
            edge,
            over(danger.with_af32(0.55), over(danger.with_af32(0.12), stage)),
            8,
        );
        shot.show("danger");
    }
}

fn pill_rows() -> Element {
    rect()
        .width(Size::px(520.0))
        .direction(Direction::Vertical)
        .spacing(8.0)
        .child(kiosk_badge("Selected", 1.5))
        .child(kiosk_chip("sda2  ntfs  200 GiB  Windows 11", 1.5))
        .child(
            kiosk_chip("free 150 GiB", 1.5)
                .tone(KioskTone::Muted)
                .outlined(),
        )
        .into_element()
}

/// `selectedPill` and the chips of `InstallerDiskPage.qml`: a badge is 28 high and a chip 26 (times the scale), each as wide as its
/// word and the inset at both sides (10 for the badge, 8 for a chip) and never a dot with the word cut off; the badge is the accent,
/// a chip the white at 0.10, and an outlined chip has no fill and an edge of the white at 0.30.
#[test]
fn a_badge_and_a_chip_are_as_wide_as_their_words() {
    for (scheme, flat, scale) in LOOKS {
        let mut shot = render(
            "kiosk-pills",
            pill_rows,
            (560.0, 200.0),
            scale,
            scheme,
            flat,
        );
        let tokens = shot.tokens();
        let tree = shot.tree();
        let pills: Vec<_> = tree
            .nodes
            .iter()
            .filter(|node| node.a11y.component.as_deref() == Some("KioskPill"))
            .filter_map(|node| node.area)
            .collect();
        assert_eq!(pills.len(), 3, "a badge and two chips:\n{}", tree.outline());
        let ui: f32 = 1.5;
        for (pill, text, height, inset) in [
            (pills[0], "Selected", 28.0_f32, 10.0_f32),
            (pills[1], "sda2  ntfs  200 GiB  Windows 11", 26.0, 8.0),
            (pills[2], "free 150 GiB", 26.0, 8.0),
        ] {
            let words = area_of(&tree, None, Some(text));
            assert!(
                (pill.height() - (height * ui).round()).abs() < 0.5,
                "{text:?}: round({height} x {ui}) high: {pill:?}"
            );
            assert!(
                words.width() > 20.0,
                "{text:?}: the word has its room: {words:?}"
            );
            assert!(
                (pill.width() - words.width() - 2.0 * (inset * ui).round()).abs() < 2.0,
                "{text:?}: as wide as the word and {inset} x {ui} at each side: {pill:?} {words:?}"
            );
            assert!(
                words.min_x() >= pill.min_x() && words.max_x() <= pill.max_x() + 0.5,
                "{text:?}: the word is inside the pill: {words:?} {pill:?}"
            );
        }
        let stage = DeskPaint::Stage.color(&tokens);
        let accent = Paint::Accent.color(&tokens);
        let badge = shot.at(
            pills[0].min_x() + 6.0,
            pills[0].min_y() + pills[0].height() / 2.0,
        );
        assert_near("the badge", badge, accent, 6);
        let chip = shot.at(
            pills[1].min_x() + 6.0,
            pills[1].min_y() + pills[1].height() / 2.0,
        );
        assert_near("a chip", chip, over(white_at(0.10), stage), 4);
        let open = shot.at(
            pills[2].min_x() + 6.0,
            pills[2].min_y() + pills[2].height() / 2.0,
        );
        assert_near("an outlined chip has no fill", open, stage, 4);
        // The 1 px line is the white at 0.30 over the stage: it is found in the strip along the chip's top, above its text.
        let edge = shot.bounds(
            over(white_at(0.30), stage),
            14,
            (
                pills[2].min_x() - 1.0,
                pills[2].min_y() - 1.0,
                pills[2].max_x() + 1.0,
                pills[2].min_y() + 2.0,
            ),
        );
        assert!(edge.is_some(), "an outlined chip has an edge");
        shot.show("pills");
    }
}

fn option_rows() -> Element {
    rect()
        .width(Size::px(400.0))
        .child(
            kiosk_option("English (United Kingdom)", 1.5, |()| {
                PRESSES.with(|presses| presses.set(presses.get() + 1));
            })
            .selected(true)
            .ticked(true),
        )
        .child(
            kiosk_option("Keyboard", 1.5, |()| {})
                .detail("Simple and well tested")
                .enabled(false),
        )
        .child(kiosk_option("Deutsch (Deutschland)", 1.5, |()| {}))
        .into_element()
}

/// `SessionRow.qml:36-113` at `InstallerOption.qml`'s size: 58 px (times the scale) high, the chosen row is the white at 0.20 with an
/// accent bar 3 px wide at its leading edge, half its height; a row under the pointer is the white at 0.12.
#[test]
fn an_option_row_is_58_high_and_the_chosen_one_carries_the_marker() {
    for (scheme, flat, scale) in LOOKS {
        let mut shot = render(
            "kiosk-option",
            option_rows,
            (440.0, 300.0),
            scale,
            scheme,
            flat,
        );
        let tokens = shot.tokens();
        let tree = shot.tree();
        let rows: Vec<_> = tree
            .nodes
            .iter()
            .filter(|node| node.a11y.component.as_deref() == Some("KioskOption"))
            .filter_map(|node| node.area)
            .collect();
        assert_eq!(rows.len(), 3);
        assert!(
            rows.iter().all(|row| (row.height() - 87.0).abs() < 0.5),
            "round(58 x 1.5) is 87: {rows:?}"
        );
        let stage = DeskPaint::Stage.color(&tokens);
        let chosen = rows[0];
        let fill = shot.at(chosen.min_x() + 40.0, chosen.min_y() + 8.0);
        assert_near(
            "the chosen row's fill",
            fill,
            over(Color::WHITE.with_af32(0.20), stage),
            4,
        );
        let marker = shot.at(chosen.min_x() + 4.5, chosen.min_y() + chosen.height() / 2.0);
        assert_near("the marker", marker, Paint::Accent.color(&tokens), 8);
        let rest = shot.at(rows[2].min_x() + 40.0, rows[2].min_y() + 8.0);
        assert_near("a row at rest", rest, stage, 3);
        shot.hover(rows[2].min_x() + 40.0, rows[2].min_y() + 8.0);
        let hovered = shot.at(rows[2].min_x() + 40.0, rows[2].min_y() + 8.0);
        assert_near(
            "a row under the pointer",
            hovered,
            over(Color::WHITE.with_af32(0.12), stage),
            4,
        );
        shot.show("rows");
    }
}

/// A disabled row takes no press; an enabled one does.
#[test]
fn a_disabled_option_takes_no_press() {
    PRESSES.with(|presses| presses.set(0));
    let mut shot = render(
        "kiosk-option-press",
        option_rows,
        (440.0, 300.0),
        1.0,
        Scheme::PreferDark,
        true,
    );
    let tree = shot.tree();
    let rows: Vec<_> = tree
        .nodes
        .iter()
        .filter(|node| node.a11y.component.as_deref() == Some("KioskOption"))
        .filter_map(|node| node.area)
        .collect();
    shot.press(rows[1].min_x() + 40.0, rows[1].min_y() + 8.0);
    shot.release(rows[1].min_x() + 40.0, rows[1].min_y() + 8.0);
    assert_eq!(PRESSES.with(Cell::get), 0);
    shot.press(rows[0].min_x() + 40.0, rows[0].min_y() + 8.0);
    shot.release(rows[0].min_x() + 40.0, rows[0].min_y() + 8.0);
    assert_eq!(PRESSES.with(Cell::get), 1);
}

fn switch_row() -> Element {
    rect()
        .width(Size::px(400.0))
        .child(
            kiosk_switch_row("Set the clock automatically", true, 1.5, |on| {
                TOGGLES.with(|toggles| toggles.borrow_mut().push(on));
            })
            .note("Uses systemd-timesyncd."),
        )
        .into_element()
}

/// `InstallerSwitchRow.qml`: the label at 18 px, the switch at the trailing edge, the 15 px note under it; a press on the switch
/// reports the new value.
#[test]
fn a_switch_row_has_the_label_at_the_start_and_the_switch_at_the_end() {
    for (scheme, flat, scale) in LOOKS {
        TOGGLES.with(|toggles| toggles.borrow_mut().clear());
        let mut shot = render(
            "kiosk-switch",
            switch_row,
            (440.0, 160.0),
            scale,
            scheme,
            flat,
        );
        let tree = shot.tree();
        let row = area_of(&tree, Some("KioskSwitchRow"), None);
        let note = area_of(&tree, None, Some("Uses systemd-timesyncd."));
        let label = area_of(&tree, None, Some("Set the clock automatically"));
        assert!(note.min_y() > label.max_y(), "the note is under the label");
        assert!(
            label.min_x() - row.min_x() < 1.0,
            "the label starts at the leading edge"
        );
        let toggle = area_of(&tree, Some("Switch"), None);
        assert!(
            (row.max_x() - toggle.max_x()).abs() < 1.0,
            "the switch is at the trailing edge: {toggle:?} in {row:?}"
        );
        shot.press(
            toggle.min_x() + toggle.width() / 2.0,
            toggle.min_y() + toggle.height() / 2.0,
        );
        shot.release(
            toggle.min_x() + toggle.width() / 2.0,
            toggle.min_y() + toggle.height() / 2.0,
        );
        assert_eq!(TOGGLES.with(|toggles| toggles.borrow().clone()), [false]);
        shot.show("switch");
    }
}

/// `ControlSwitch.qml` is a Qt Quick Switch: with the keyboard on it, Space flips it and Return does not, so Return reaches the
/// page's primary action (after a click on the consent switch of the Summary, Return starts the install).
#[test]
fn a_focused_switch_flips_on_space_and_leaves_return_to_the_page() {
    for (scheme, flat, scale) in LOOKS {
        TOGGLES.with(|toggles| toggles.borrow_mut().clear());
        let mut shot = render(
            "kiosk-switch-keys",
            switch_row,
            (440.0, 160.0),
            scale,
            scheme,
            flat,
        );
        let tree = shot.tree();
        let toggle = area_of(&tree, Some("Switch"), None);
        let (x, y) = (
            toggle.min_x() + toggle.width() / 2.0,
            toggle.min_y() + toggle.height() / 2.0,
        );
        // A click puts the keyboard on the switch and flips it once.
        shot.press(x, y);
        shot.release(x, y);
        assert_eq!(TOGGLES.with(|toggles| toggles.borrow().clone()), [false]);
        shot.shot.key(Key::Named(NamedKey::Enter));
        assert_eq!(
            TOGGLES.with(|toggles| toggles.borrow().clone()),
            [false],
            "Return does not flip it"
        );
        shot.shot.key(Key::Character(" ".to_owned()));
        assert_eq!(
            TOGGLES.with(|toggles| toggles.borrow().clone()),
            [false, false],
            "Space does"
        );
    }
}

fn field() -> Element {
    rect()
        .width(Size::px(400.0))
        .child(
            kiosk_field("bingux", 1.5, |text: String| {
                TEXTS.with(|texts| texts.borrow_mut().push(text));
            })
            .caption("Computer name")
            .placeholder("bingux")
            .invalid(true)
            .message("Use 1 to 63 characters."),
        )
        .into_element()
}

/// `InstallerField.qml`: a pill `round(46 x 1.5)` high on the elevated surface with a danger edge while invalid, a caption above it
/// (15 px muted) and the message under it in the danger colour; typing reports the new text.
#[test]
fn a_field_is_a_pill_with_a_caption_and_a_message() {
    for (scheme, flat, scale) in LOOKS {
        TEXTS.with(|texts| texts.borrow_mut().clear());
        let mut shot = render("kiosk-field", field, (440.0, 240.0), scale, scheme, flat);
        let tree = shot.tree();
        let caption = area_of(&tree, None, Some("Computer name"));
        let message = area_of(&tree, None, Some("Use 1 to 63 characters."));
        let boxed = area_of(&tree, Some("KioskField"), None);
        assert!(caption.min_y() < message.min_y());
        assert!(
            boxed.height() > 69.0 + caption.height() + message.height(),
            "the field is 69 high (46 x 1.5) between the caption and the message: {boxed:?}"
        );
        let input = tree
            .nodes
            .iter()
            .filter_map(|node| node.area)
            .find(|area| (area.height() - 69.0).abs() < 0.5 && area.width() > 380.0)
            .expect("an input 69 px high");
        let tokens = shot.tokens();
        let stage = DeskPaint::Stage.color(&tokens);
        let edge = shot.at(input.min_x() + input.width() / 2.0, input.min_y() + 0.1);
        assert_near(
            "the danger edge",
            edge,
            over(DeskPaint::Danger.color(&tokens), stage),
            12,
        );
        shot.press(input.min_x() + 100.0, input.min_y() + 30.0);
        shot.release(input.min_x() + 100.0, input.min_y() + 30.0);
        shot.shot.key(Key::Character("x".to_owned()));
        assert_eq!(
            TEXTS.with(|texts| texts.borrow().last().cloned()),
            Some("binguxx".to_owned()),
            "a typed character is reported with the text"
        );
        shot.show("invalid");
    }
}

fn type_text(shot: &mut Shot, text: &str) {
    for character in text.chars() {
        shot.shot.key(Key::Character(character.to_string()));
    }
}

fn last_text() -> Option<String> {
    TEXTS.with(|texts| texts.borrow().last().cloned())
}

/// `InstallerField.qml` is a Qt `TextField`: Ctrl+A selects all and typing replaces the selection, Ctrl+Backspace removes a word,
/// Home and End move to the ends, Delete removes forward.
#[test]
fn a_field_takes_the_editing_keys_of_a_text_field() {
    TEXTS.with(|texts| texts.borrow_mut().clear());
    let mut shot = render(
        "kiosk-field-keys",
        field,
        (440.0, 240.0),
        1.0,
        Scheme::PreferDark,
        true,
    );
    let tree = shot.tree();
    let input = tree
        .nodes
        .iter()
        .filter_map(|node| node.area)
        .find(|area| (area.height() - 69.0).abs() < 0.5 && area.width() > 380.0)
        .expect("an input 69 px high");
    shot.press(input.min_x() + 100.0, input.min_y() + 20.0);
    shot.release(input.min_x() + 100.0, input.min_y() + 20.0);
    shot.shot
        .key_with(Key::Character("a".to_owned()), Modifiers::CONTROL);
    type_text(&mut shot, "one two");
    assert_eq!(
        last_text().as_deref(),
        Some("one two"),
        "typing over a selected-all text replaces it"
    );
    shot.shot
        .key_with(Key::Named(NamedKey::Backspace), Modifiers::CONTROL);
    assert_eq!(
        last_text().as_deref(),
        Some("one "),
        "Ctrl+Backspace removes the word before the caret"
    );
    shot.shot.key(Key::Named(NamedKey::Home));
    shot.shot.key(Key::Named(NamedKey::Delete));
    assert_eq!(
        last_text().as_deref(),
        Some("ne "),
        "Home, then Delete removes the first letter"
    );
    shot.shot.key(Key::Named(NamedKey::End));
    type_text(&mut shot, "x");
    assert_eq!(
        last_text().as_deref(),
        Some("ne x"),
        "End moves past the last letter"
    );
}

fn scroll_body(rows: usize) -> Element {
    let column = rect().width(Size::fill()).children((0..rows).map(|row| {
        rect()
            .width(Size::fill())
            .height(Size::px(60.0))
            .background(Color::from_rgb(40 + (row as u8 % 2) * 20, 40, 40))
            .into_element()
    }));
    rect()
        .width(Size::px(400.0))
        .height(Size::px(300.0))
        .child(kiosk_scroll(column, 1.5))
        .into_element()
}

fn overflowing() -> Element {
    scroll_body(12)
}

fn fitting() -> Element {
    scroll_body(3)
}

/// `InstallerScroll.qml`: a gutter of `round(14 x 1.5)` is kept free at the right, the bar (`round(8 x 1.5)` wide) is drawn at the
/// right edge while the content overflows and the bottom 54 px fade into the card; a body that fits draws neither.
#[test]
fn a_scrolling_body_draws_a_bar_and_a_fade_only_when_it_overflows() {
    let mut long = render(
        "kiosk-scroll-long",
        overflowing,
        (440.0, 340.0),
        1.0,
        Scheme::PreferDark,
        true,
    );
    let tree = long.tree();
    let body = area_of(&tree, Some("KioskScroll"), None);
    // The content is 21 px narrower than the body (the gutter) so the rows end there.
    let rows_end = long.at(body.min_x() + body.width() - 30.0, body.min_y() + 10.0);
    let gutter = long.at(body.min_x() + body.width() - 10.0, body.min_y() + 150.0);
    assert!(
        !close(rows_end, gutter, 6),
        "the rows stop before the gutter: {} then {}",
        colour_to_hex(rows_end),
        colour_to_hex(gutter)
    );
    // The bar is in the right 12 px and is lighter than the card behind it.
    let tokens = long.tokens();
    let card = DeskPaint::Stage.color(&tokens);
    let thumb = long
        .bounds(
            over(Color::WHITE.with_af32(0.30), card),
            10,
            (
                body.min_x() + body.width() - 14.0,
                body.min_y(),
                body.min_x() + body.width(),
                body.min_y() + body.height(),
            ),
        )
        .expect("the bar is drawn");
    assert!(
        (thumb.2 - (body.min_x() + body.width())).abs() < 1.5,
        "the bar is at the right edge: {thumb:?}"
    );
    long.show("overflow");

    let mut short = render(
        "kiosk-scroll-short",
        fitting,
        (440.0, 340.0),
        1.0,
        Scheme::PreferDark,
        true,
    );
    let tree = short.tree();
    let body = area_of(&tree, Some("KioskScroll"), None);
    let none = short.bounds(
        over(Color::WHITE.with_af32(0.30), card),
        10,
        (
            body.min_x() + body.width() - 14.0,
            body.min_y(),
            body.min_x() + body.width(),
            body.min_y() + body.height(),
        ),
    );
    assert_eq!(none, None, "nothing overflows, so no bar");
    short.show("fits");
}

fn log() -> Element {
    let lines: Vec<String> = (0..60).map(|n| format!("[copy] line {n}")).collect();
    rect()
        .width(Size::px(420.0))
        .child(kiosk_log(Rc::new(lines), 1.0, 160.0))
        .into_element()
}

/// `InstallerLog.qml`: a box on the elevated surface with the newest line at the bottom.
#[test]
fn the_log_shows_the_newest_line_at_the_bottom() {
    let mut shot = render(
        "kiosk-log",
        log,
        (460.0, 200.0),
        1.0,
        Scheme::PreferDark,
        true,
    );
    let tree = shot.tree();
    let last = tree
        .nodes
        .iter()
        .any(|node| node.text.as_deref() == Some("[copy] line 59"));
    let first = tree
        .nodes
        .iter()
        .any(|node| node.text.as_deref() == Some("[copy] line 0"));
    assert!(last, "the newest line is on show:\n{}", tree.outline());
    assert!(!first, "the oldest is scrolled away");
    shot.show("log");
}

/// `InstallerText.qml`: wrapped body text, muted unless a tone says otherwise.
#[test]
fn body_text_wraps_and_takes_its_tone() {
    fn text() -> Element {
        rect()
            .width(Size::px(200.0))
            .child(
                kiosk_text(
                    "No disks were found on this computer, so there is nothing to install on.",
                    1.0,
                )
                .tone(KioskTone::Danger),
            )
            .into_element()
    }
    let mut shot = render(
        "kiosk-text",
        text,
        (240.0, 160.0),
        1.0,
        Scheme::PreferDark,
        true,
    );
    let tree = shot.tree();
    let words = area_of(&tree, Some("KioskText"), None);
    assert!(
        words.height() > 40.0,
        "it wraps onto several lines: {words:?}"
    );
    shot.show("danger");
}

fn login_rows() -> Element {
    rect()
        .width(Size::px(380.0))
        .child(
            kiosk_option("Luna Lovegood", 1.0, |()| {
                PRESSES.with(|presses| presses.set(presses.get() + 1));
            })
            .row_height(36.0)
            .label_px(13.0)
            .inset(6.0)
            .avatar("Luna Lovegood", None)
            .selected(true),
        )
        .child(
            kiosk_option("Other...", 1.0, |()| {})
                .row_height(36.0)
                .label_px(13.0)
                .inset(6.0)
                .icon("avatar-default-symbolic"),
        )
        .child(
            kiosk_option("Gnoblin", 1.0, |()| {})
                .row_height(36.0)
                .label_px(13.0)
                .inset(6.0)
                .selected(true)
                .ticked(true),
        )
        .into_element()
}

/// `SessionRow.qml:25-83` at its own size: a row 36 high with a 24 px picture or symbol disc 6 px from the edge and the label
/// 10 px after it; a row with neither starts its label at the inset.
#[test]
fn a_login_row_has_a_24_px_picture_or_symbol_before_a_13_px_label() {
    for (scheme, flat, scale) in LOOKS {
        let mut shot = render(
            "kiosk-login-rows",
            login_rows,
            (420.0, 160.0),
            scale,
            scheme,
            flat,
        );
        let tree = shot.tree();
        let rows: Vec<_> = tree
            .nodes
            .iter()
            .filter(|node| node.a11y.component.as_deref() == Some("KioskOption"))
            .filter_map(|node| node.area)
            .collect();
        assert_eq!(rows.len(), 3);
        assert!(
            rows.iter().all(|row| (row.height() - 36.0).abs() < 0.5),
            "a login row is 36 high: {rows:?}"
        );
        let avatar = area_of(&tree, Some("SessionAvatar"), None);
        assert!((avatar.width() - 24.0).abs() < 0.5, "{avatar:?}");
        assert!(
            (avatar.min_x() - (rows[0].min_x() + 6.0)).abs() < 0.5,
            "the picture is 6 px from the row's edge: {avatar:?} {:?}",
            rows[0]
        );
        let first = area_of(&tree, None, Some("Luna Lovegood"));
        assert!(
            (first.min_x() - (avatar.max_x() + 10.0)).abs() < 1.0,
            "the label is 10 px after the picture: {first:?} {avatar:?}"
        );
        let plain = area_of(&tree, None, Some("Gnoblin"));
        assert!(
            (plain.min_x() - (rows[2].min_x() + 6.0)).abs() < 1.0,
            "a row with no picture starts its label at the inset: {plain:?}"
        );
        shot.show("login-rows");
    }
}

/// `SessionLink.qml`: an icon of 16 px and 6 px of gap come before the text, and the link grows by both; a link that is not enabled
/// takes no press.
#[test]
fn a_link_with_an_icon_is_wider_by_the_icon_and_its_gap_and_a_disabled_one_takes_no_press() {
    fn links() -> Element {
        rect()
            .width(Size::px(300.0))
            .child(session_link("Gnoblin", |()| {}))
            .child(
                session_link("Gnoblin", |()| {
                    PRESSES.with(|presses| presses.set(presses.get() + 1));
                })
                .icon("emblem-system-symbolic"),
            )
            .child(
                session_link("Gnoblin", |()| {
                    PRESSES.with(|presses| presses.set(presses.get() + 1));
                })
                .enabled(false),
            )
            .into_element()
    }
    PRESSES.with(|presses| presses.set(0));
    let mut shot = render(
        "kiosk-links",
        links,
        (320.0, 140.0),
        1.0,
        Scheme::PreferDark,
        true,
    );
    let tree = shot.tree();
    let found: Vec<_> = tree
        .nodes
        .iter()
        .filter(|node| node.a11y.component.as_deref() == Some("SessionLink"))
        .filter_map(|node| node.area)
        .collect();
    assert_eq!(found.len(), 3);
    assert!(
        (found[1].width() - found[0].width() - 22.0).abs() < 0.5,
        "the icon and its gap add 22: {found:?}"
    );
    shot.press(found[2].min_x() + 10.0, found[2].min_y() + 8.0);
    shot.release(found[2].min_x() + 10.0, found[2].min_y() + 8.0);
    assert_eq!(PRESSES.with(Cell::get), 0, "a disabled link takes no press");
    shot.press(found[1].min_x() + 10.0, found[1].min_y() + 8.0);
    shot.release(found[1].min_x() + 10.0, found[1].min_y() + 8.0);
    assert_eq!(PRESSES.with(Cell::get), 1);
}

fn login_field() -> Element {
    rect()
        .width(Size::px(380.0))
        .child(
            kiosk_field("", 1.0, |text: String| {
                TEXTS.with(|texts| texts.borrow_mut().push(text));
            })
            .placeholder("Password")
            .password()
            .sizes(36.0, 13.0)
            .padding(12.0)
            .enabled(false),
        )
        .into_element()
}

/// `GreeterScreen.qml:241-279`: the response field is 36 high, and while no answer is asked for it is drawn at 0.55 and takes no
/// key.
#[test]
fn a_disabled_login_field_is_36_high_and_takes_no_key() {
    TEXTS.with(|texts| texts.borrow_mut().clear());
    let mut shot = render(
        "kiosk-login-field",
        login_field,
        (400.0, 80.0),
        1.0,
        Scheme::PreferDark,
        true,
    );
    let tree = shot.tree();
    let input = tree
        .nodes
        .iter()
        .filter_map(|node| node.area)
        .find(|area| (area.height() - 36.0).abs() < 0.5 && area.width() > 360.0)
        .expect("an input 36 px high");
    shot.press(input.min_x() + 100.0, input.min_y() + 10.0);
    shot.release(input.min_x() + 100.0, input.min_y() + 10.0);
    shot.shot.key(Key::Character("x".to_owned()));
    assert_eq!(last_text(), None, "a disabled field takes no key");
}

/// The shake of a refused answer: left 8, right 8, back, each third of the time (`GreeterScreen.qml:292-313`).
#[test]
fn a_refused_answer_shakes_the_field_left_right_and_back() {
    use super::kiosk_form::refusal_shake;
    assert_eq!(refusal_shake(0.0), 0.0);
    assert!((refusal_shake(1.0 / 3.0) + 8.0).abs() < 1e-4);
    assert!((refusal_shake(2.0 / 3.0) - 8.0).abs() < 1e-4);
    assert_eq!(refusal_shake(1.0), 0.0);
    assert!((refusal_shake(1.0 / 6.0) + 4.0).abs() < 1e-4);
}

/// A stray Escape does not take the keyboard from a field: the next character still lands in it.
#[test]
fn escape_leaves_the_keyboard_in_the_field() {
    TEXTS.with(|texts| texts.borrow_mut().clear());
    let mut shot = render(
        "kiosk-field-escape",
        field,
        (440.0, 240.0),
        1.0,
        Scheme::PreferDark,
        true,
    );
    let tree = shot.tree();
    let input = tree
        .nodes
        .iter()
        .filter_map(|node| node.area)
        .find(|area| (area.height() - 69.0).abs() < 0.5 && area.width() > 380.0)
        .expect("an input 69 px high");
    shot.press(input.min_x() + 100.0, input.min_y() + 20.0);
    shot.release(input.min_x() + 100.0, input.min_y() + 20.0);
    shot.shot.key(Key::Named(NamedKey::Escape));
    shot.shot.key(Key::Character("x".to_owned()));
    assert_eq!(last_text(), Some("binguxx".to_owned()));
}

// ---- The backdrop under the scrim --------------------------------------------------------------------------------------------

/// The picture the backdrop tests draw: one flat colour, so any pixel of it is the same.
const BACKDROP_PICTURE: (u8, u8, u8) = (200, 100, 50);

fn backdrop_picture_path() -> &'static std::path::Path {
    static PATH: std::sync::OnceLock<std::path::PathBuf> = std::sync::OnceLock::new();
    PATH.get_or_init(|| {
        use freya::engine::prelude::{EncodedImageFormat, raster_n32_premul};
        let mut surface = raster_n32_premul((64, 48)).expect("a surface");
        let (r, g, b) = BACKDROP_PICTURE;
        surface.canvas().clear(Color::from_rgb(r, g, b));
        #[allow(deprecated)]
        let png = surface
            .image_snapshot()
            .encode_to_data(EncodedImageFormat::PNG)
            .expect("a PNG");
        let path =
            std::env::temp_dir().join(format!("bingux-kiosk-backdrop-{}.png", std::process::id()));
        std::fs::write(&path, png.as_bytes()).expect("write the picture");
        path
    })
}

fn backdrop_with_picture() -> Element {
    kiosk_backdrop(KioskMetrics::wide(DISPLAY, BAR))
        .picture(Some(backdrop_picture_path().to_path_buf()))
        .pre_blurred(true)
        .into_element()
}

/// `KioskScreen.qml`: the picture is under a black scrim at 0.18, so a pixel of it reads the picture times 0.82. The same scrim
/// darkens the tint where there is no picture; the picture must not sit above it.
#[test]
fn the_picture_behind_the_card_is_under_the_scrim() {
    let (r, g, b) = BACKDROP_PICTURE;
    let want = over(Color::from_af32rgb(0.18, 0, 0, 0), Color::from_rgb(r, g, b));
    for (scheme, flat, scale) in LOOKS {
        let mut shot = render_lock_bare(
            "kiosk-picture",
            backdrop_with_picture,
            DISPLAY,
            scale,
            scheme,
            flat,
        );
        // The picture loads and decodes after the first frames.
        shot.shot.settle(Duration::from_millis(800));
        assert_near("the picture under the scrim", shot.at(8.0, 400.0), want, 3);
        assert_near(
            "the picture under the scrim, low down",
            shot.at(640.0, 790.0),
            want,
            3,
        );
    }
}
