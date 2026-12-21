//! The embed host against what it stands in for: a window's frame (`Snapshot`), a window's input,
//! and a compositor's popup surfaces.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;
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
    press_key(
        &mut root,
        &mut pixels,
        &mut popup,
        &mut popup_pixels,
        "Down",
    );
    assert_ne!(
        idle, popup_pixels,
        "Down highlights the first row of the card the popup root draws"
    );
    let first = popup_pixels.clone();
    press_key(
        &mut root,
        &mut pixels,
        &mut popup,
        &mut popup_pixels,
        "Down",
    );
    assert_ne!(first, popup_pixels, "Down again moves it to the next row");
    press_key(
        &mut root,
        &mut pixels,
        &mut popup,
        &mut popup_pixels,
        "Home",
    );
    assert_eq!(first, popup_pixels, "Home goes back to the first row");
}

#[test]
fn enter_chooses_the_highlighted_row_and_closes_the_menu() {
    let (mut root, mut pixels, mut popup, mut popup_pixels, host) = open_page_menu();
    press_key(
        &mut root,
        &mut pixels,
        &mut popup,
        &mut popup_pixels,
        "Down",
    );
    press_key(
        &mut root,
        &mut pixels,
        &mut popup,
        &mut popup_pixels,
        "Return",
    );
    let end = Instant::now() + Duration::from_secs(10);
    while root.wants_keyboard() && Instant::now() < end {
        frame(&mut root, &mut pixels);
        std::thread::sleep(FRAME);
    }
    assert!(!root.wants_keyboard(), "Enter closed the menu");
    assert_eq!(
        host.closed.borrow().len(),
        1,
        "and the host was asked to close its popup"
    );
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
    let mut root = EmbedRoot::new(
        || ButtonBar.into_element(),
        (400.0, 40.0),
        1.0,
        appearance(),
    );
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
    press_key(
        &mut root,
        &mut pixels,
        &mut popup,
        &mut popup_pixels,
        "Down",
    );
    assert_ne!(idle, popup_pixels, "Down highlights a row of the menu");
    press_key(
        &mut root,
        &mut pixels,
        &mut popup,
        &mut popup_pixels,
        "Return",
    );
    let end = Instant::now() + Duration::from_secs(10);
    while root.wants_keyboard() && Instant::now() < end {
        frame(&mut root, &mut pixels);
        std::thread::sleep(FRAME);
    }
    assert!(
        !root.wants_keyboard(),
        "Enter chose the row and closed the menu"
    );
}

#[test]
fn a_popup_root_that_was_kept_shows_the_next_open_of_its_menu_as_a_new_one_does() {
    let host = Rc::new(TestHost::default());
    let mut root = EmbedRoot::new(
        || ButtonBar.into_element(),
        (400.0, 40.0),
        1.0,
        appearance(),
    );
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
    let (token, request) = asked
        .get(1)
        .expect("the second click opened the menu again");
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

/// A bar with a spot at the left that adds one to a counter, and a menu button whose first row reads the counter.
#[derive(PartialEq, Clone)]
struct CountingBar;

impl Component for CountingBar {
    fn render(&self) -> impl IntoElement {
        let _ = use_tokens();
        let mut count = use_state(|| 0_u32);
        rect()
            .expanded()
            .horizontal()
            .child(
                rect()
                    .width(Size::px(60.0))
                    .height(Size::px(40.0))
                    .background(Color::from_rgb(200, 40, 40))
                    .on_pointer_down(move |_: Event<PointerEventData>| *count.write() += 1),
            )
            .child(crate::shell::menu::menu_button(
                "Hello",
                vec![
                    menu_item(format!("Row number {}", count.read()), |_| {}),
                    menu_item("Two", |_| {}),
                    menu_item("Three", |_| {}),
                ],
            ))
    }
}

fn click_at(root: &mut EmbedRoot, pixels: &mut Vec<u8>, x: f32, y: f32) {
    root.pointer_move(x, y);
    root.pointer_down(x, y, PointerButton::Left);
    root.pointer_up(x, y, PointerButton::Left);
    settle(root, pixels);
}

fn wait_until_closed(root: &mut EmbedRoot, pixels: &mut Vec<u8>) {
    let end = Instant::now() + Duration::from_secs(10);
    while root.wants_keyboard() && Instant::now() < end {
        frame(root, pixels);
        std::thread::sleep(FRAME);
    }
    assert!(!root.wants_keyboard(), "the menu closed");
}

/// The popup root of the `at`th popup `host` was asked for, as a host mounts it.
fn popup_root_of(host: &TestHost, at: usize) -> EmbedRoot {
    let asked = host.asked.borrow();
    let (token, request) = asked.get(at).expect("the popup was asked for");
    EmbedRoot::popup(request, *token, 1.0)
}

/// Shows the newest popup `host` was asked for in `kept`, the root of an earlier one, the way the host does: the saved
/// frame if the tree shows what it showed, a paint if it does not. Returns what a new root of the request settles to
/// and whether the saved frame was used; asserts the kept root ends in the same pixels.
fn reopen_and_compare(host: &TestHost, kept: &mut EmbedRoot, saved: &[u8]) -> (Vec<u8>, bool) {
    let asked = host.asked.borrow();
    let (token, request) = asked.last().expect("the menu was asked for again");
    assert!(
        kept.reopen_popup(request, *token),
        "the root can show the next open"
    );
    let mut fresh = EmbedRoot::popup(request, *token, 1.0);
    let mut fresh_pixels = Vec::new();
    settle(&mut fresh, &mut fresh_pixels);

    kept.tick(Instant::now());
    let mut shown = vec![0_u8; kept.pixel_buffer_len()];
    let restored = kept.restore_frame(&mut shown, saved).is_some();
    if restored {
        assert_eq!(
            shown, fresh_pixels,
            "the saved frame was put back, and it is not what a new root draws"
        );
    } else {
        kept.render(&mut shown);
    }
    settle(kept, &mut shown);
    assert_eq!(
        shown, fresh_pixels,
        "the kept root (saved frame used: {restored}) ends in other pixels than a new root"
    );
    (fresh_pixels, restored)
}

#[test]
fn a_kept_root_shows_a_menu_whose_rows_changed_between_opens_as_a_new_root_does() {
    let host = Rc::new(TestHost::default());
    let mut root = EmbedRoot::new(
        || CountingBar.into_element(),
        (400.0, 40.0),
        1.0,
        appearance(),
    );
    root.set_popup_backend(host.clone());
    let mut pixels = Vec::new();
    settle(&mut root, &mut pixels);
    click_at(&mut root, &mut pixels, 100.0, 20.0);
    let mut kept = popup_root_of(&host, 0);
    let mut kept_pixels = Vec::new();
    settle(&mut kept, &mut kept_pixels);
    let saved = kept_pixels.clone();

    host.asked.borrow()[0].1.notify(PopupEvent::Dismissed);
    wait_until_closed(&mut root, &mut pixels);
    // A state of the bar changes what its menu's first row says.
    click_at(&mut root, &mut pixels, 30.0, 20.0);
    click_at(&mut root, &mut pixels, 100.0, 20.0);
    assert_eq!(host.asked.borrow().len(), 2, "the menu opened again");

    let (fresh, _) = reopen_and_compare(&host, &mut kept, &saved);
    assert_ne!(
        saved, fresh,
        "the new menu is not the saved one: the test changed a row"
    );
}

#[test]
fn a_kept_root_whose_last_frame_had_a_lit_row_shows_no_lit_row_when_it_opens_again() {
    let host = Rc::new(TestHost::default());
    let mut root = EmbedRoot::new(
        || ButtonBar.into_element(),
        (400.0, 40.0),
        1.0,
        appearance(),
    );
    root.set_popup_backend(host.clone());
    let mut pixels = Vec::new();
    settle(&mut root, &mut pixels);
    click_at(&mut root, &mut pixels, 30.0, 20.0);
    let mut kept = popup_root_of(&host, 0);
    let mut kept_pixels = Vec::new();
    settle(&mut kept, &mut kept_pixels);
    let at_rest = kept_pixels.clone();

    press_key(&mut root, &mut pixels, &mut kept, &mut kept_pixels, "Down");
    assert_ne!(at_rest, kept_pixels, "Down lights a row");
    let saved = kept_pixels.clone();

    host.asked.borrow()[0].1.notify(PopupEvent::Dismissed);
    wait_until_closed(&mut root, &mut pixels);
    click_at(&mut root, &mut pixels, 30.0, 20.0);
    let (fresh, _) = reopen_and_compare(&host, &mut kept, &saved);
    assert_eq!(fresh, at_rest, "a new root of the menu has no row lit");
}

#[test]
fn a_kept_root_of_a_menu_closed_by_choosing_a_row_shows_it_at_rest_when_it_opens_again() {
    let host = Rc::new(TestHost::default());
    let mut root = EmbedRoot::new(
        || ButtonBar.into_element(),
        (400.0, 40.0),
        1.0,
        appearance(),
    );
    root.set_popup_backend(host.clone());
    let mut pixels = Vec::new();
    settle(&mut root, &mut pixels);
    click_at(&mut root, &mut pixels, 30.0, 20.0);
    let mut kept = popup_root_of(&host, 0);
    let mut kept_pixels = Vec::new();
    settle(&mut kept, &mut kept_pixels);
    let at_rest = kept_pixels.clone();

    // The press is in the card, the choice closes the menu, and the card is repainted on its way out.
    kept.pointer_move(60.0, 30.0);
    kept.pointer_down(60.0, 30.0, PointerButton::Left);
    settle(&mut root, &mut pixels);
    settle(&mut kept, &mut kept_pixels);
    kept.pointer_up(60.0, 30.0, PointerButton::Left);
    settle(&mut root, &mut pixels);
    settle(&mut kept, &mut kept_pixels);
    wait_until_closed(&mut root, &mut pixels);
    frame(&mut kept, &mut kept_pixels);
    let saved = kept_pixels.clone();

    click_at(&mut root, &mut pixels, 30.0, 20.0);
    assert_eq!(host.asked.borrow().len(), 2, "the menu opened again");
    let (fresh, _) = reopen_and_compare(&host, &mut kept, &saved);
    assert_eq!(fresh, at_rest, "a new root of the menu is at rest");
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

/// The tree reads a value the host owns: a write renders the root again, an equal write does not,
/// and a root that is gone is no longer written to.
#[test]
fn a_shared_value_the_host_writes_renders_the_root_again() {
    let shared = Shared::new(false);
    let reader = shared.clone();
    let mut root = EmbedRoot::new(
        move || {
            let on = reader.use_value();
            rect()
                .expanded()
                .background(if on { Color::WHITE } else { Color::BLACK })
        },
        (40.0, 40.0),
        1.0,
        appearance(),
    );
    let mut pixels = Vec::new();
    settle(&mut root, &mut pixels);
    let dark = pixels.clone();
    assert!(!shared.set(false), "an equal value changes nothing");
    root.tick(Instant::now());
    assert!(root.render(&mut pixels).is_empty(), "and renders nothing");
    assert!(shared.set(true));
    let damage = settle(&mut root, &mut pixels);
    assert!(!damage.is_empty(), "a new value renders");
    assert_ne!(dark, pixels);
    drop(root);
    assert!(
        shared.set(false),
        "a value is still settable with no reader"
    );
}

#[test]
fn preparing_the_thread_is_harmless_to_repeat_and_to_follow_with_a_root() {
    prepare_thread();
    prepare_thread();
}

// ----- a host that turns only when its root asks it to

/// A host that turns only when its root asked for a turn, as the shell does: when the root woke it
/// ([`EmbedRoot::set_waker`]), or when the root's next frame is due. A turn ticks the root and draws a frame. A host
/// that ticks every 16 ms whatever happens (`settle`, `frame`) hides a root that has stopped asking.
struct DemandHost {
    woken: Arc<std::sync::atomic::AtomicUsize>,
    seen: usize,
    pixels: Vec<u8>,
    /// Turns taken, and the frames among them that had something to send.
    turns: usize,
    frames: usize,
}

impl DemandHost {
    /// How long a root may ask for nothing before it counts as quiet: longer than three frames.
    const QUIET: Duration = Duration::from_millis(150);

    fn new(root: &mut EmbedRoot) -> Self {
        let woken = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        root.set_waker({
            let woken = woken.clone();
            move || {
                woken.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            }
        });
        Self {
            woken,
            seen: 0,
            pixels: vec![0; root.pixel_buffer_len()],
            turns: 0,
            frames: 0,
        }
    }

    /// How many times the root woke the host.
    fn wakes(&self) -> usize {
        self.woken.load(std::sync::atomic::Ordering::SeqCst)
    }

    /// Takes the turns the root asks for until it has asked for nothing for [`QUIET`](Self::QUIET). False when it was
    /// still asking after `limit`, which is a root that never settles.
    fn run(&mut self, root: &mut EmbedRoot, limit: Duration) -> bool {
        self.turns_until(root, limit, true)
    }

    /// Takes the turns the root asks for during `span`, quiet or not.
    fn run_for(&mut self, root: &mut EmbedRoot, span: Duration) {
        self.turns_until(root, span, false);
    }

    fn turns_until(&mut self, root: &mut EmbedRoot, limit: Duration, until_quiet: bool) -> bool {
        self.pixels.resize(root.pixel_buffer_len(), 0);
        let end = Instant::now() + limit;
        let mut last = Instant::now();
        while Instant::now() < end {
            let now = Instant::now();
            let wakes = self.wakes();
            let asked = wakes != self.seen;
            self.seen = wakes;
            if asked || root.next_frame_due().is_some_and(|due| due <= now) {
                root.tick(now);
                self.turns += 1;
                if !root.render(&mut self.pixels).is_empty() {
                    self.frames += 1;
                }
                last = now;
            } else if until_quiet && now.duration_since(last) >= Self::QUIET {
                return true;
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        false
    }
}

/// A card of an on-screen display's kind: a percentage that rolls to a new reading, and a bar that slides to it.
#[derive(Clone, PartialEq)]
struct Gauge(i64);

impl Component for Gauge {
    fn render(&self) -> impl IntoElement {
        let tokens = use_tokens();
        let width = crate::motion::use_tween(self.0 as f32, 180) * 2.0;
        rect()
            .horizontal()
            .spacing(8.0)
            .child(crate::desktop::animated_count(self.0).format(|count| format!("{count}%")))
            .child(
                rect()
                    .width(Size::px(width))
                    .height(Size::px(6.0))
                    .tw(&tokens, &[bg(Paint::Accent)]),
            )
    }
}

/// A [`Gauge`] in a root, which shows it once it has a reading, and the state a host writes the reading to. A reading
/// that is sent on `late` is shown too, whichever thread sends it.
struct Card {
    root: EmbedRoot,
    reading: Rc<Cell<Option<State<Option<i64>>>>>,
}

impl Card {
    fn new(late: Option<futures_channel::oneshot::Receiver<i64>>) -> Self {
        let reading: Rc<Cell<Option<State<Option<i64>>>>> = Rc::default();
        let late = Rc::new(RefCell::new(late));
        let root = EmbedRoot::new(
            {
                let reading = reading.clone();
                move || {
                    let state = use_state(|| None::<i64>);
                    reading.set(Some(state));
                    use_hook({
                        let late = late.clone();
                        move || {
                            let late = late.borrow_mut().take();
                            spawn(async move {
                                if let Some(late) = late
                                    && let Ok(percent) = late.await
                                {
                                    let mut state = state;
                                    state.set(Some(percent));
                                }
                            })
                        }
                    });
                    match state() {
                        None => rect().into_element(),
                        Some(percent) => {
                            crate::desktop::desktop_scope(Gauge(percent)).into_element()
                        }
                    }
                }
            },
            (240.0, 60.0),
            1.0,
            appearance(),
        );
        Self { root, reading }
    }

    /// What the host does when it has a new reading: writes it into the root's state.
    fn show(&mut self, percent: i64) {
        let reading = self.reading.clone();
        self.root.core.run_in(|| {
            let mut state = reading.get().expect("the root mounted its state");
            state.set(Some(percent));
        });
    }

    fn shows(&self, text: &str) -> bool {
        self.root.core.labels().iter().any(|label| label == text)
    }
}

/// What a plugin that keeps one card for every reading does: the host writes a reading into the root's state, and the
/// card, drawn on the host's frame clock, gets to the new count and the new bar once the motion is over. A change that
/// comes while the card is on show slides the bar and rolls the count, which is a motion that starts after the root's
/// first frame. The host takes the turns the root asks for and no others, so a root that stops asking in the middle of a
/// motion shows the old number for good (an on-screen display that keeps one card for every reading showed the first
/// reading for good and never slid its bar).
#[test]
fn a_card_that_is_given_a_new_reading_shows_it_when_its_motion_ends() {
    let mut card = Card::new(None);
    let mut host = DemandHost::new(&mut card.root);
    assert!(
        host.run(&mut card.root, Duration::from_secs(5)),
        "the blank root settles"
    );

    card.show(20);
    assert!(host.run(&mut card.root, Duration::from_secs(5)));
    assert!(
        card.shows("20%"),
        "the first reading: {:?}",
        card.root.core.labels()
    );

    // A change while the card is on show: the bar slides and the count rolls over several frames.
    let before = host.frames;
    card.show(90);
    let settled = host.run(&mut card.root, Duration::from_secs(5));
    assert!(
        card.shows("90%") && !card.shows("20%"),
        "the count shows the new reading once the motion is over: {:?}",
        card.root.core.labels()
    );
    let drawn = host.frames - before;
    assert!(
        drawn >= 4,
        "the bar and the count move over several frames, {drawn} were drawn"
    );
    assert!(settled, "and the root goes quiet when the motion has ended");
}

/// A task that finishes on another thread wakes the host of a root that is at rest, and the turn it asks for shows what
/// the task wrote.
#[test]
fn a_task_that_finishes_on_another_thread_wakes_the_host_of_a_root_at_rest() {
    let (sender, receiver) = futures_channel::oneshot::channel();
    let mut card = Card::new(Some(receiver));
    let mut host = DemandHost::new(&mut card.root);
    assert!(host.run(&mut card.root, Duration::from_secs(5)));
    card.show(20);
    assert!(host.run(&mut card.root, Duration::from_secs(5)));

    let before = host.wakes();
    std::thread::spawn(move || {
        let _ = sender.send(55);
    })
    .join()
    .expect("the thread ends");
    assert!(host.wakes() > before, "the thread's task woke the host");
    assert!(host.run(&mut card.root, Duration::from_secs(5)));
    assert!(card.shows("55%"), "{:?}", card.root.core.labels());
}

/// The same while the card is in the middle of a motion, when the root has queued work for its own frame clock and
/// holds no waker: the thread's result is shown once the motion that follows has ended.
#[test]
fn a_task_that_finishes_on_another_thread_in_the_middle_of_a_motion_is_shown_when_it_ends() {
    let (sender, receiver) = futures_channel::oneshot::channel();
    let mut card = Card::new(Some(receiver));
    let mut host = DemandHost::new(&mut card.root);
    assert!(host.run(&mut card.root, Duration::from_secs(5)));
    card.show(20);
    assert!(host.run(&mut card.root, Duration::from_secs(5)));

    card.show(90);
    host.run_for(&mut card.root, Duration::from_millis(40));
    std::thread::spawn(move || {
        let _ = sender.send(55);
    })
    .join()
    .expect("the thread ends");
    assert!(host.run(&mut card.root, Duration::from_secs(5)));
    assert!(
        card.shows("55%") && !card.shows("90%"),
        "{:?}",
        card.root.core.labels()
    );
}

/// A root with no motion and no input asks its host for nothing, so what the wake-ups above cost is nothing at rest: no
/// wake, no frame due, no turn. The window is `BINGUX_IDLE_SECS` (default 3 seconds).
#[test]
fn a_root_at_rest_never_wakes_its_host() {
    let idle = std::env::var("BINGUX_IDLE_SECS")
        .ok()
        .and_then(|secs| secs.parse().ok())
        .map_or(Duration::from_secs(3), Duration::from_secs);
    let mut card = Card::new(None);
    let mut host = DemandHost::new(&mut card.root);
    card.show(20);
    assert!(host.run(&mut card.root, Duration::from_secs(5)));
    card.show(90);
    assert!(host.run(&mut card.root, Duration::from_secs(5)));

    let (wakes, turns) = (host.wakes(), host.turns);
    assert!(card.root.next_frame_due().is_none(), "nothing is due");
    std::thread::sleep(idle);
    assert!(host.run(&mut card.root, Duration::from_secs(5)));
    assert_eq!(host.wakes(), wakes, "no wake in {idle:?} at rest");
    assert_eq!(host.turns, turns, "and no turn");
    assert!(card.root.next_frame_due().is_none());
}

/// A menu keeps which row is lit in state the opener's menu component reads, and a pointer over a row of the popup
/// writes it from the popup's root. The opener's host must hear of every such write, and not only the first: the
/// opener then ticks and publishes the row to the popup. Both roots have a host that turns only when asked.
#[test]
fn a_popup_that_writes_state_its_opener_reads_wakes_the_opener_each_time() {
    let host = Rc::new(TestHost::default());
    let mut root = EmbedRoot::new(|| Page.into_element(), (800.0, 600.0), 1.0, appearance());
    root.set_popup_backend(host.clone());
    let mut opener = DemandHost::new(&mut root);
    assert!(opener.run(&mut root, Duration::from_secs(5)));
    root.pointer_move(300.0, 200.0);
    root.pointer_down(300.0, 200.0, PointerButton::Right);
    root.pointer_up(300.0, 200.0, PointerButton::Right);
    assert!(opener.run(&mut root, Duration::from_secs(5)));

    let mut popup = {
        let asked = host.asked.borrow();
        let (token, request) = asked.first().expect("the menu asked for a popup");
        EmbedRoot::popup(request, *token, 1.0)
    };
    let mut menu = DemandHost::new(&mut popup);
    assert!(menu.run(&mut popup, Duration::from_secs(5)));

    // The centre of each row of the card: the gutter, the card's padding, and the rows above.
    let (first, second) = popup.core.run_in(|| {
        let top = 8.0 + S2.px();
        (
            top + Dim::MenuItem.px() / 2.0,
            top + Dim::MenuItem.px() * 1.5 + Dim::MenuSeparator.px(),
        )
    });
    let mut shown = menu.pixels.clone();
    for (round, y) in [first, second, first, second].into_iter().enumerate() {
        let before = opener.wakes();
        popup.pointer_move(60.0, y);
        assert!(menu.run(&mut popup, Duration::from_secs(5)));
        assert!(
            opener.wakes() > before,
            "round {round}: the popup's write to the opener's state wakes the opener's host"
        );
        assert!(opener.run(&mut root, Duration::from_secs(5)));
        assert!(menu.run(&mut popup, Duration::from_secs(5)));
        assert_ne!(
            shown, menu.pixels,
            "round {round}: the row under the pointer is lit"
        );
        shown = menu.pixels.clone();
    }
}
