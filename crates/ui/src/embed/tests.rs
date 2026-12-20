//! The embed host against what it stands in for: a window's frame (`Snapshot`), a window's input,
//! and a compositor's popup surfaces.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use freya::engine::prelude::{AlphaType, ColorType, Data, Image, ImageInfo};
use freya::prelude::*;

use super::Modifiers;
use super::*;
use crate::group::Group;
use crate::popup_windows::OpenRequest;
use crate::rows::row;
use crate::shell::menu::{menu_item, menu_separator};
use crate::shell::overlays::Overlays;
use crate::snapshot::Snapshot;
use crate::style::*;
use crate::surface::use_tokens;

const FRAME: Duration = Duration::from_millis(16);

fn appearance() -> Appearance {
    Appearance::default()
}

/// Ticks and draws until three frames in a row have nothing to show, or 60 have passed. Returns
/// the damage of the last frame that had some.
fn settle(root: &mut EmbedRoot, pixels: &mut Vec<u8>) -> Damage {
    pixels.resize(root.pixel_buffer_len(), 0);
    let mut last = Damage::default();
    let mut quiet = 0;
    for _ in 0..60 {
        root.tick(Instant::now());
        let damage = root.render(pixels);
        if damage.is_empty() {
            quiet += 1;
            if quiet == 3 {
                break;
            }
        } else {
            quiet = 0;
            last = damage;
        }
        std::thread::sleep(FRAME);
    }
    last
}

/// One tick and one frame, whatever is due.
fn frame(root: &mut EmbedRoot, pixels: &mut [u8]) -> Damage {
    root.tick(Instant::now());
    root.render(pixels)
}

/// A card on the page: boxes of three paints, one rounded.
#[derive(PartialEq, Clone)]
struct Swatch;

impl Component for Swatch {
    fn render(&self) -> impl IntoElement {
        let tokens = use_tokens();
        rect()
            .expanded()
            .tw(&tokens, &[bg(Paint::Bg), p(S4), gap(S2)])
            .child(rect().tw(&tokens, &[w(Dim::Hairline), h_full()]))
            .child(rect().tw(
                &tokens,
                &[
                    w_full(),
                    h(Dim::Button),
                    bg(Paint::Accent),
                    rounded(Radius::Control),
                ],
            ))
            .child(rect().tw(&tokens, &[w_full(), h(Dim::Button), bg(Paint::Card)]))
    }
}

/// What a window root is: tokens, the overlay host, then the page.
#[derive(PartialEq)]
struct WindowRoot<T: PartialEq + 'static>(T);

impl<T: Component + Clone + PartialEq + 'static> Component for WindowRoot<T> {
    fn render(&self) -> impl IntoElement {
        let _ = crate::theme::provide_tokens();
        rect()
            .expanded()
            .font_family(crate::theme::font_family())
            .child(crate::shell::OverlayHost::new(
                self.0.clone().into_element(),
            ))
    }
}

/// A snapshot's PNG drawn into a buffer of premultiplied RGBA8.
fn decode(png: Data, width: i32, height: i32) -> Vec<u8> {
    use freya::engine::prelude::wrap_pixels;
    let image = Image::from_encoded(png).expect("the capture decodes");
    let info = ImageInfo::new(
        (width, height),
        ColorType::RGBA8888,
        AlphaType::Premul,
        None,
    );
    let mut pixels = vec![0u8; width as usize * height as usize * 4];
    let mut surface = wrap_pixels(&info, &mut pixels, Some(width as usize * 4), None)
        .expect("the buffer is a surface");
    surface.canvas().draw_image(&image, (0, 0), None);
    drop(surface);
    pixels
}

#[test]
fn a_root_draws_the_pixels_a_window_draws() {
    // The snapshot first: it makes the thread's platform, which the root then shares.
    let mut shot = Snapshot::with_scale(|| WindowRoot(Swatch).into_element(), (240.0, 160.0), 1.0);
    shot.settle(Duration::from_millis(400));
    let expected = decode(shot.runner().render(), 240, 160);

    let mut root = EmbedRoot::new(|| Swatch.into_element(), (240.0, 160.0), 1.0, appearance());
    // An opaque capture clears to white; the page paints over all of it.
    root.set_clear_color([255, 255, 255, 255]);
    let mut pixels = Vec::new();
    settle(&mut root, &mut pixels);
    assert_eq!(root.pixel_size(), (240, 160));
    assert_eq!(pixels.len(), 240 * 160 * 4);
    let differing: Vec<usize> = (0..pixels.len() / 4)
        .filter(|&at| {
            // The window's surface and the buffer's differ by a level in the blend of an
            // antialiased edge; a flat area is identical.
            pixels[at * 4..at * 4 + 4]
                .iter()
                .zip(&expected[at * 4..at * 4 + 4])
                .any(|(a, b)| a.abs_diff(*b) > 2)
        })
        .collect();
    assert!(
        differing.is_empty(),
        "{} pixels differ from the window's frame by more than 2 levels, the first at ({}, {}): root {:?}, window {:?}",
        differing.len(),
        differing.first().map_or(0, |at| at % 240),
        differing.first().map_or(0, |at| at / 240),
        differing.first().map(|at| &pixels[at * 4..at * 4 + 4]),
        differing.first().map(|at| &expected[at * 4..at * 4 + 4]),
    );
}

/// Rows with a hover.
#[derive(PartialEq, Clone)]
struct Rows;

impl Component for Rows {
    fn render(&self) -> impl IntoElement {
        Group::new(None::<String>).rows((0..4).map(|index| {
            row(format!("Row {index}"))
                .navigates()
                .on_press(|_| {})
                .into_element()
        }))
    }
}

#[test]
fn nothing_changed_is_no_damage_and_a_hover_damages_the_control_under_the_pointer() {
    let mut root = EmbedRoot::new(|| Rows.into_element(), (400.0, 300.0), 1.0, appearance());
    let mut pixels = Vec::new();
    let first = settle(&mut root, &mut pixels);
    assert_eq!(
        first.rects(),
        &[[0, 0, 400, 300]],
        "the first frame is the whole buffer"
    );

    let held = pixels.clone();
    for _ in 0..3 {
        assert!(
            frame(&mut root, &mut pixels).is_empty(),
            "a still root has no damage"
        );
    }
    assert_eq!(pixels, held, "an empty frame leaves the buffer as it was");
    assert!(root.next_frame_due().is_none(), "and asks for no frame");

    // Move down the page until a row answers; its highlight is damage that holds the pointer.
    let mut hit = None;
    'rows: for y in (8..290).step_by(10) {
        root.pointer_move(120.0, y as f32);
        for _ in 0..12 {
            let damage = frame(&mut root, &mut pixels);
            if !damage.is_empty() {
                hit = Some((y as u32, damage));
                break 'rows;
            }
            std::thread::sleep(FRAME);
        }
    }
    let (y, damage) = hit.expect("a hovered row repaints");
    assert!(
        damage
            .rects()
            .iter()
            .any(|[rx, ry, rw, rh]| (*rx..rx + rw).contains(&120) && (*ry..ry + rh).contains(&y)),
        "the damage {:?} covers the pointer at (120, {y})",
        damage.rects()
    );
    assert!(
        damage
            .bounds()
            .is_some_and(|[_, _, w, h]| w * h < 400 * 300),
        "and not the whole root: {:?}",
        damage.rects()
    );
    assert!(root.cursor().visible, "the cursor is shown over a row");
}

/// A focused box that records every key it is given.
#[derive(Clone, PartialEq)]
struct Recorder(Rc<RefCell<Vec<(Key, freya::prelude::Modifiers, bool)>>>);

impl Component for Recorder {
    fn render(&self) -> impl IntoElement {
        let log = self.0.clone();
        let release = self.0.clone();
        rect()
            .expanded()
            .a11y_focusable(true)
            .a11y_auto_focus(true)
            .on_key_down(move |event: Event<KeyboardEventData>| {
                log.borrow_mut()
                    .push((event.key.clone(), event.modifiers, true));
            })
            .on_key_up(move |event: Event<KeyboardEventData>| {
                release
                    .borrow_mut()
                    .push((event.key.clone(), event.modifiers, false));
            })
    }
}

#[test]
fn keys_reach_the_focused_control_with_their_modifiers() {
    let log = Rc::new(RefCell::new(Vec::new()));
    let page = Recorder(log.clone());
    let mut root = EmbedRoot::new(
        move || page.clone().into_element(),
        (100.0, 100.0),
        1.0,
        appearance(),
    );
    let mut pixels = Vec::new();
    settle(&mut root, &mut pixels);

    let ctrl = Modifiers {
        ctrl: true,
        ..Modifiers::default()
    };
    let both = Modifiers {
        ctrl: true,
        shift: true,
        ..Modifiers::default()
    };
    // Ctrl+Z: the keymap's text is a control character; the key is the letter.
    root.key(
        &KeyEvent::down("z", "\u{1a}")
            .with_modifiers(ctrl)
            .with_code("KeyZ"),
    );
    root.key(&KeyEvent::up("z").with_modifiers(ctrl).with_code("KeyZ"));
    root.key(&KeyEvent::down("Left", "").with_modifiers(both));
    root.key(&KeyEvent::down("Return", "\r"));
    root.key(
        &KeyEvent::down("ISO_Left_Tab", "").with_modifiers(Modifiers {
            shift: true,
            ..Modifiers::default()
        }),
    );
    root.tick(Instant::now());

    let log = log.borrow();
    assert_eq!(
        log.as_slice(),
        &[
            (
                Key::Character("z".into()),
                freya::prelude::Modifiers::CONTROL,
                true
            ),
            (
                Key::Character("z".into()),
                freya::prelude::Modifiers::CONTROL,
                false
            ),
            (
                Key::Named(NamedKey::ArrowLeft),
                freya::prelude::Modifiers::CONTROL | freya::prelude::Modifiers::SHIFT,
                true
            ),
            (
                Key::Named(NamedKey::Enter),
                freya::prelude::Modifiers::empty(),
                true
            ),
            (
                Key::Named(NamedKey::Tab),
                freya::prelude::Modifiers::SHIFT,
                true
            ),
        ],
        "the focused box hears each key, with the modifiers held"
    );
}

#[test]
fn the_modifiers_of_a_key_event_are_the_ones_a_pointer_handler_sees_held() {
    let root_mods = Modifiers {
        alt: true,
        ..Modifiers::default()
    };
    let mut root = EmbedRoot::new(|| Rows.into_element(), (100.0, 100.0), 1.0, appearance());
    root.key(&KeyEvent::down("Alt_L", "").with_modifiers(root_mods));
    assert!(crate::input::alt_held() && !crate::input::ctrl_held());
    root.key(&KeyEvent::up("Alt_L"));
    assert!(!crate::input::alt_held());
}

/// A text field and what it holds.
#[derive(Clone)]
struct Field(Rc<RefCell<String>>);

impl PartialEq for Field {
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.0, &other.0)
    }
}

impl Component for Field {
    fn render(&self) -> impl IntoElement {
        let mut value = use_state(String::new);
        let held = self.0.clone();
        use_side_effect(move || *held.borrow_mut() = value.read().clone());
        Input::new(value).auto_focus(true).width(Size::fill())
    }
}

#[test]
fn typing_reaches_a_focused_text_field_and_asks_for_the_keyboard() {
    let held = Rc::new(RefCell::new(String::new()));
    let page = Field(held.clone());
    let mut root = EmbedRoot::new(
        move || page.clone().into_element(),
        (300.0, 60.0),
        1.0,
        appearance(),
    );
    let mut pixels = Vec::new();
    settle(&mut root, &mut pixels);
    assert!(
        root.wants_keyboard(),
        "a focused text field wants the keyboard"
    );
    for letter in ["h", "i"] {
        root.key(&KeyEvent::down(letter, letter));
        root.key(&KeyEvent::up(letter));
        root.tick(Instant::now());
    }
    root.key(&KeyEvent::down("a", "\u{1}").with_modifiers(Modifiers {
        ctrl: true,
        ..Modifiers::default()
    }));
    root.key(&KeyEvent::down("x", "x"));
    settle(&mut root, &mut pixels);
    assert_eq!(
        *held.borrow(),
        "x",
        "Ctrl+A selected what was typed and the next letter replaced it"
    );
}

/// A page that opens a context menu on a right click.
#[derive(PartialEq, Clone)]
struct Page;

impl Component for Page {
    fn render(&self) -> impl IntoElement {
        let _ = use_tokens();
        let overlays = try_consume_context::<Overlays>();
        rect()
            .expanded()
            .on_pointer_down(move |event: Event<PointerEventData>| {
                let right = matches!(
                    event.data(),
                    PointerEventData::Mouse(mouse) if mouse.button == Some(MouseButton::Right)
                );
                let (Some(overlays), true) = (overlays, right) else {
                    return;
                };
                let at = event.global_location();
                overlays.show_menu(
                    (at.x as f32, at.y as f32),
                    vec![
                        menu_item("Copy the whole element", |_| {}),
                        menu_separator(),
                        menu_item("Properties", |_| {}),
                    ],
                );
            })
    }
}

/// A popup backend that holds what it was asked for, as a compositor would hold its surfaces.
#[derive(Default)]
struct TestHost {
    asked: RefCell<Vec<(Token, OpenRequest)>>,
    closed: RefCell<Vec<Token>>,
    resized: RefCell<Vec<(Token, (f32, f32))>>,
    next: std::cell::Cell<Token>,
}

impl PopupBackend for TestHost {
    fn available(&self) -> bool {
        true
    }

    fn gutter(&self) -> f32 {
        8.0
    }

    fn open(&self, request: OpenRequest) -> Token {
        let token = self.next.get() + 1;
        self.next.set(token);
        // The surface is made later, from the host's loop, not from inside the render that asked.
        self.asked.borrow_mut().push((token, request));
        token
    }

    fn resize(&self, token: Token, size: (f32, f32)) {
        self.resized.borrow_mut().push((token, size));
    }

    fn close(&self, token: Token) {
        self.closed.borrow_mut().push(token);
    }
}

#[test]
fn a_menu_goes_to_the_hosts_popup_backend_and_is_drawn_in_a_second_root() {
    let host = Rc::new(TestHost::default());
    let mut root = EmbedRoot::new(|| Page.into_element(), (800.0, 600.0), 1.0, appearance());
    root.set_popup_backend(host.clone());
    let mut pixels = Vec::new();
    settle(&mut root, &mut pixels);
    assert!(
        host.asked.borrow().is_empty(),
        "nothing opens before someone asks"
    );
    assert!(!root.wants_keyboard());

    root.pointer_move(300.0, 200.0);
    root.pointer_down(300.0, 200.0, PointerButton::Right);
    root.pointer_up(300.0, 200.0, PointerButton::Right);
    settle(&mut root, &mut pixels);

    let asked = host.asked.borrow();
    assert_eq!(asked.len(), 1, "one popup was asked for");
    let (token, request) = &asked[0];
    assert_eq!(
        request.parent(),
        Parent::Window(root.id()),
        "a menu is a popup of its root"
    );
    let place = request.placement();
    assert_eq!(
        (
            place.anchor.x,
            place.anchor.y,
            place.anchor.width,
            place.anchor.height
        ),
        (300.0, 200.0, 1.0, 1.0),
        "the anchor is the pointer"
    );
    assert_eq!(
        (place.edge, place.gravity),
        (Edge::TopLeft, Edge::BottomRight)
    );
    assert_eq!(
        place.adjust,
        Adjust::ALL,
        "a menu at a point may flip and slide"
    );
    assert!(
        place.size.0 > 100.0 && place.size.1 > 50.0,
        "the card's size: {:?}",
        place.size
    );
    assert_eq!(request.gutter(), 8.0);
    assert!(root.wants_keyboard(), "an open popup wants the keyboard");
    assert!(
        !root.core.labels().iter().any(|text| text == "Properties"),
        "the card is the popup's: it is not drawn in the root"
    );

    // The host makes the surface, and draws the card in a root of its own.
    let mut popup = EmbedRoot::popup(request, *token, 1.0);
    let (width, height) = popup.pixel_size();
    assert_eq!(
        (width, height),
        (
            (place.size.0 + 16.0).round() as u32,
            (place.size.1 + 16.0).round() as u32
        ),
        "the surface is the card and a gutter each side"
    );
    let mut popup_pixels = Vec::new();
    let damage = settle(&mut popup, &mut popup_pixels);
    assert!(!damage.is_empty());
    assert!(
        popup.core.labels().iter().any(|text| text == "Properties"),
        "the popup root draws the menu: {:?}",
        popup.core.labels()
    );
    assert!(
        popup_pixels.chunks(4).any(|pixel| pixel[3] == 255),
        "and its card is opaque somewhere"
    );
    assert!(
        popup_pixels[3] < 16,
        "while the gutter around the card is clear but for the faint edge of its shadow: {}",
        popup_pixels[3]
    );

    // The opener hears the host: a dismissal closes the menu, and the next one asks again.
    request.notify(PopupEvent::Dismissed);
    drop(asked);
    // The menu fades out before it is gone: wait for it, as long as a loaded machine needs.
    let end = Instant::now() + Duration::from_secs(10);
    while root.wants_keyboard() && Instant::now() < end {
        frame(&mut root, &mut pixels);
        std::thread::sleep(FRAME);
    }
    assert!(!root.wants_keyboard(), "a dismissed popup is not open");
}

/// Opens `Page`'s menu through a [`TestHost`] and mounts the card in a root of its own, as a host does.
fn open_page_menu() -> (EmbedRoot, Vec<u8>, EmbedRoot, Vec<u8>, Rc<TestHost>) {
    let host = Rc::new(TestHost::default());
    let mut root = EmbedRoot::new(|| Page.into_element(), (800.0, 600.0), 1.0, appearance());
    root.set_popup_backend(host.clone());
    let mut pixels = Vec::new();
    settle(&mut root, &mut pixels);
    root.pointer_move(300.0, 200.0);
    root.pointer_down(300.0, 200.0, PointerButton::Right);
    root.pointer_up(300.0, 200.0, PointerButton::Right);
    settle(&mut root, &mut pixels);
    let mut popup = {
        let asked = host.asked.borrow();
        let (token, request) = asked.first().expect("the menu asked for a popup");
        EmbedRoot::popup(request, *token, 1.0)
    };
    let mut popup_pixels = Vec::new();
    settle(&mut popup, &mut popup_pixels);
    (root, pixels, popup, popup_pixels, host)
}

/// Presses and releases `keysym` in `root`, then lets both roots catch up.
fn press_key(
    root: &mut EmbedRoot,
    pixels: &mut Vec<u8>,
    popup: &mut EmbedRoot,
    popup_pixels: &mut Vec<u8>,
    keysym: &str,
) {
    root.key(&KeyEvent::down(keysym, ""));
    root.key(&KeyEvent::up(keysym));
    settle(root, pixels);
    settle(popup, popup_pixels);
}

#[test]
fn the_keys_a_host_sends_to_the_opener_move_the_highlight_in_the_menus_popup_root() {
    let (mut root, mut pixels, mut popup, mut popup_pixels, _host) = open_page_menu();
    let idle = popup_pixels.clone();
    press_key(&mut root, &mut pixels, &mut popup, &mut popup_pixels, "Down");
    assert_ne!(
        idle, popup_pixels,
        "Down highlights the first row of the card the popup root draws"
    );
    let first = popup_pixels.clone();
    press_key(&mut root, &mut pixels, &mut popup, &mut popup_pixels, "Down");
    assert_ne!(first, popup_pixels, "Down again moves it to the next row");
    press_key(&mut root, &mut pixels, &mut popup, &mut popup_pixels, "Home");
    assert_eq!(first, popup_pixels, "Home goes back to the first row");
}

#[test]
fn enter_chooses_the_highlighted_row_and_closes_the_menu() {
    let (mut root, mut pixels, mut popup, mut popup_pixels, host) = open_page_menu();
    press_key(&mut root, &mut pixels, &mut popup, &mut popup_pixels, "Down");
    press_key(&mut root, &mut pixels, &mut popup, &mut popup_pixels, "Return");
    let end = Instant::now() + Duration::from_secs(10);
    while root.wants_keyboard() && Instant::now() < end {
        frame(&mut root, &mut pixels);
        std::thread::sleep(FRAME);
    }
    assert!(!root.wants_keyboard(), "Enter closed the menu");
    assert_eq!(host.closed.borrow().len(), 1, "and the host was asked to close its popup");
}

#[test]
fn a_root_with_no_popup_backend_draws_its_menu_inside_itself() {
    let mut root = EmbedRoot::new(|| Page.into_element(), (800.0, 600.0), 1.0, appearance());
    let mut pixels = Vec::new();
    settle(&mut root, &mut pixels);
    root.pointer_down(300.0, 200.0, PointerButton::Right);
    root.pointer_up(300.0, 200.0, PointerButton::Right);
    settle(&mut root, &mut pixels);
    assert!(root.core.labels().iter().any(|text| text == "Properties"));
    assert!(root.wants_keyboard(), "an open menu wants the keyboard");
}

#[test]
fn what_a_tree_asks_of_its_window_goes_to_the_host() {
    #[derive(PartialEq, Clone)]
    struct Titled;
    impl Component for Titled {
        fn render(&self) -> impl IntoElement {
            use_hook(|| crate::host::request(WindowRequest::Title("Bar".into())));
            rect()
                .expanded()
                .on_press(|_| crate::host::request(WindowRequest::DragMove))
        }
    }
    let mut root = EmbedRoot::new(|| Titled.into_element(), (50.0, 50.0), 1.0, appearance());
    root.tick(Instant::now());
    assert_eq!(
        root.take_requests(),
        vec![WindowRequest::Title("Bar".into())]
    );
    assert!(root.take_requests().is_empty());
}

#[test]
fn a_dropped_root_leaves_nothing_behind() {
    let mut ids = Vec::new();
    for _ in 0..3 {
        let mut root = EmbedRoot::new(|| Rows.into_element(), (200.0, 100.0), 1.0, appearance());
        let mut pixels = Vec::new();
        settle(&mut root, &mut pixels);
        ids.push(root.id());
        let link = core::link_of(root.id()).expect("a live root is registered");
        let weak = Rc::downgrade(&link);
        drop(link);
        drop(root);
        assert!(
            weak.upgrade().is_none(),
            "something still holds the link of the dropped root {}",
            ids[ids.len() - 1]
        );
    }
}

fn resident_kib() -> u64 {
    std::fs::read_to_string("/proc/self/statm")
        .ok()
        .and_then(|text| text.split_whitespace().nth(1)?.parse::<u64>().ok())
        .map_or(0, |pages| pages * 4)
}

#[test]
fn making_and_dropping_roots_does_not_grow_the_process() {
    let make = || {
        let mut root = EmbedRoot::new(|| Rows.into_element(), (220.0, 310.0), 1.0, appearance());
        let mut pixels = Vec::new();
        settle(&mut root, &mut pixels);
    };
    for _ in 0..10 {
        make();
    }
    let before = resident_kib();
    for _ in 0..40 {
        make();
    }
    let grown = resident_kib().saturating_sub(before);
    eprintln!("resident growth over 40 roots: {grown} KiB");
    assert!(
        grown < 4096,
        "40 roots made and dropped left {grown} KiB behind"
    );
}

/// A bar with one menu button, as a shell draws it.
#[derive(PartialEq, Clone)]
struct ButtonBar;

impl Component for ButtonBar {
    fn render(&self) -> impl IntoElement {
        let _ = use_tokens();
        rect().expanded().child(crate::shell::menu::menu_button(
            "Hello",
            vec![
                menu_item("One", |_| {}),
                menu_item("Two", |_| {}),
                menu_item("Three", |_| {}),
            ],
        ))
    }
}

#[test]
fn a_menu_opened_by_a_click_on_its_button_takes_the_arrow_keys() {
    let host = Rc::new(TestHost::default());
    let mut root = EmbedRoot::new(|| ButtonBar.into_element(), (400.0, 40.0), 1.0, appearance());
    root.set_popup_backend(host.clone());
    let mut pixels = Vec::new();
    settle(&mut root, &mut pixels);
    root.pointer_move(30.0, 20.0);
    root.pointer_down(30.0, 20.0, PointerButton::Left);
    root.pointer_up(30.0, 20.0, PointerButton::Left);
    settle(&mut root, &mut pixels);
    let mut popup = {
        let asked = host.asked.borrow();
        let (token, request) = asked.first().expect("the click opened the menu");
        EmbedRoot::popup(request, *token, 1.0)
    };
    let mut popup_pixels = Vec::new();
    settle(&mut popup, &mut popup_pixels);
    let idle = popup_pixels.clone();
    press_key(&mut root, &mut pixels, &mut popup, &mut popup_pixels, "Down");
    assert_ne!(idle, popup_pixels, "Down highlights a row of the menu");
    press_key(&mut root, &mut pixels, &mut popup, &mut popup_pixels, "Return");
    let end = Instant::now() + Duration::from_secs(10);
    while root.wants_keyboard() && Instant::now() < end {
        frame(&mut root, &mut pixels);
        std::thread::sleep(FRAME);
    }
    assert!(!root.wants_keyboard(), "Enter chose the row and closed the menu");
}

#[test]
fn a_popup_root_that_was_kept_shows_the_next_open_of_its_menu_as_a_new_one_does() {
    let host = Rc::new(TestHost::default());
    let mut root = EmbedRoot::new(|| ButtonBar.into_element(), (400.0, 40.0), 1.0, appearance());
    root.set_popup_backend(host.clone());
    let mut pixels = Vec::new();
    settle(&mut root, &mut pixels);
    let click = |root: &mut EmbedRoot, pixels: &mut Vec<u8>| {
        root.pointer_move(30.0, 20.0);
        root.pointer_down(30.0, 20.0, PointerButton::Left);
        root.pointer_up(30.0, 20.0, PointerButton::Left);
        settle(root, pixels);
    };
    click(&mut root, &mut pixels);
    let mut kept = {
        let asked = host.asked.borrow();
        let (token, request) = asked.first().expect("the click opened the menu");
        EmbedRoot::popup(request, *token, 1.0)
    };
    let mut kept_pixels = Vec::new();
    settle(&mut kept, &mut kept_pixels);

    // The menu closes: the host is told it was dismissed, and the root is kept instead of dropped.
    host.asked.borrow()[0].1.notify(PopupEvent::Dismissed);
    let end = Instant::now() + Duration::from_secs(10);
    while root.wants_keyboard() && Instant::now() < end {
        frame(&mut root, &mut pixels);
        std::thread::sleep(FRAME);
    }
    assert!(!root.wants_keyboard());

    click(&mut root, &mut pixels);
    let asked = host.asked.borrow();
    let (token, request) = asked.get(1).expect("the second click opened the menu again");
    assert!(
        kept.reopen_popup(request, *token),
        "the root of the same menu, opened at the same place, can show it"
    );
    settle(&mut kept, &mut kept_pixels);
    let mut fresh = EmbedRoot::popup(request, *token, 1.0);
    let mut fresh_pixels = Vec::new();
    settle(&mut fresh, &mut fresh_pixels);
    assert_eq!(
        kept_pixels, fresh_pixels,
        "the kept root draws what a new root of the request draws"
    );
    assert_eq!(
        kept.render(&mut kept_pixels).rects(),
        &[] as &[[u32; 4]],
        "and has nothing more to draw"
    );
}

#[test]
fn a_resize_and_a_new_scale_are_a_whole_new_frame() {
    let mut root = EmbedRoot::new(|| Rows.into_element(), (200.0, 100.0), 1.0, appearance());
    let mut pixels = Vec::new();
    settle(&mut root, &mut pixels);
    root.resize((300.0, 120.0));
    assert_eq!(root.pixel_size(), (300, 120));
    pixels.resize(root.pixel_buffer_len(), 0);
    root.tick(Instant::now());
    assert_eq!(root.render(&mut pixels).rects(), &[[0, 0, 300, 120]]);
    root.set_scale(2.0);
    assert_eq!(root.pixel_size(), (600, 240));
    pixels.resize(root.pixel_buffer_len(), 0);
    root.tick(Instant::now());
    assert_eq!(root.render(&mut pixels).rects(), &[[0, 0, 600, 240]]);
}

#[test]
fn a_new_accent_repaints_the_root() {
    let mut root = EmbedRoot::new(|| Swatch.into_element(), (120.0, 80.0), 1.0, appearance());
    let mut pixels = Vec::new();
    settle(&mut root, &mut pixels);
    let before = pixels.clone();
    let mut other = appearance();
    other.accent = if other.accent == "red" {
        "green".into()
    } else {
        "red".into()
    };
    root.set_appearance(other);
    let damage = settle(&mut root, &mut pixels);
    assert!(!damage.is_empty());
    assert_ne!(before, pixels, "the accent box changed colour");
}
