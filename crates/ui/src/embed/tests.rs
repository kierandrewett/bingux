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
use crate::popup_windows::place::PopupRequest;
use crate::rows::row;
use crate::shell::menu::{menu_item, menu_separator};
use crate::shell::overlays::Overlays;
use crate::snapshot::Snapshot;
use crate::style::*;
use crate::surface::use_tokens;

const FRAME: Duration = Duration::from_millis(16);

/// The time a test hands a root: the test clock when the test installed one (`crate::clock::install()` before the root
/// is made), the wall clock otherwise. The tests that stay on the wall clock prove something about real time: a host
/// woken from another thread (`DemandHost`, a task that ends on a worker), typefaces made on another thread, and the
/// pictures a worker rasterises (`until_whole`), which are waited for by their own state, never by a sleep of a fixed length.
fn now() -> Instant {
    crate::clock::now()
}

/// A frame passes: on the test clock when the test installed one, as a sleep otherwise.
fn pass(by: Duration) {
    if crate::clock::active() {
        crate::clock::advance(by);
    } else {
        std::thread::sleep(by);
    }
}

/// On the test clock, gives the work a root has handed to another thread (the process's font warm-up, an icon rasterised
/// on a worker) the real time it needs, taking the turns that deliver what comes back without moving the clock: no step of
/// the clock gives a worker any CPU, so a frame that waited for one by letting time pass would be quiet on a loaded machine
/// and not on an idle one. The wait ends when the work does, or after 20 s of wall time for work that never will.
fn land(root: &mut EmbedRoot) {
    if !crate::clock::active() {
        return;
    }
    let end = crate::clock::real_now() + Duration::from_secs(20);
    while root.workers_busy() && crate::clock::real_now() < end {
        std::thread::sleep(Duration::from_micros(500));
        root.tick(now());
    }
}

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
        land(root);
        root.tick(now());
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
        pass(FRAME);
    }
    last
}

/// One tick and one frame, whatever is due.
fn frame(root: &mut EmbedRoot, pixels: &mut [u8]) -> Damage {
    land(root);
    root.tick(now());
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
    // A window narrower than `NARROW_BELOW` is a phone's and draws the fingertip sizes, where every root is the desktop's: the
    // window is as wide as a desktop one, so both draw the same density.
    let (width, height) = (crate::theme::NARROW_BELOW + 20.0, 160.0);
    let (columns, rows) = (width as usize, height as usize);
    // The snapshot first: it makes the thread's platform, which the root then shares.
    let mut shot = Snapshot::with_scale(|| WindowRoot(Swatch).into_element(), (width, height), 1.0);
    shot.settle(Duration::from_millis(400));
    let expected = decode(shot.runner().render(), width as i32, height as i32);

    let mut root = EmbedRoot::new(|| Swatch.into_element(), (width, height), 1.0, appearance());
    // The root runs on the wall clock, as a host's does: the snapshot's test clock goes with it.
    drop(shot);
    // An opaque capture clears to white; the page paints over all of it.
    root.set_clear_color([255, 255, 255, 255]);
    let mut pixels = Vec::new();
    settle(&mut root, &mut pixels);
    assert_eq!(root.pixel_size(), (columns as u32, rows as u32));
    assert_eq!(pixels.len(), columns * rows * 4);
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
        differing.first().map_or(0, |at| at % columns),
        differing.first().map_or(0, |at| at / columns),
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
    let _clock = crate::clock::install();
    let mut root = EmbedRoot::new(|| Rows.into_element(), (400.0, 300.0), 1.0, appearance());
    let mut pixels = vec![0; root.pixel_buffer_len()];
    // `settle` returns the damage of the last frame that had any, which is a later frame when something
    // finishes after the first (a font or an icon arriving): the first frame is the first one with damage.
    let first = std::iter::repeat_with(|| {
        pass(FRAME);
        frame(&mut root, &mut pixels)
    })
    .take(60)
    .find(|damage| !damage.is_empty())
    .expect("the root draws a first frame");
    assert_eq!(
        first.rects(),
        &[[0, 0, 400, 300]],
        "the first frame is the whole buffer"
    );
    settle(&mut root, &mut pixels);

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
            pass(FRAME);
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

/// A box that counts its presses.
#[derive(Clone, PartialEq)]
struct Tap(Rc<RefCell<u32>>);

impl Component for Tap {
    fn render(&self) -> impl IntoElement {
        let count = self.0.clone();
        rect()
            .expanded()
            .on_press(move |_| *count.borrow_mut() += 1)
    }
}

/// A press and a release that the host delivers in one turn, with no tick between, are one click: the
/// release is measured against what the press did to the tree's pressed nodes, so the press must have been delivered.
#[test]
fn a_press_and_a_release_with_no_tick_between_are_a_click() {
    let _clock = crate::clock::install();
    let count = Rc::new(RefCell::new(0));
    let page = Tap(count.clone());
    let mut root = EmbedRoot::new(
        move || page.clone().into_element(),
        (200.0, 100.0),
        1.0,
        appearance(),
    );
    let mut pixels = Vec::new();
    settle(&mut root, &mut pixels);
    root.pointer_move(50.0, 50.0);
    root.pointer_down(50.0, 50.0, PointerButton::Left);
    root.pointer_up(50.0, 50.0, PointerButton::Left);
    settle(&mut root, &mut pixels);
    assert_eq!(*count.borrow(), 1);
    // And the same with a frame between, as a slower click arrives.
    root.pointer_down(50.0, 50.0, PointerButton::Left);
    settle(&mut root, &mut pixels);
    root.pointer_up(50.0, 50.0, PointerButton::Left);
    settle(&mut root, &mut pixels);
    assert_eq!(*count.borrow(), 2);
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
    let _clock = crate::clock::install();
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
    root.tick(now());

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
    let _clock = crate::clock::install();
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
        let value = use_state(String::new);
        let held = self.0.clone();
        use_side_effect(move || *held.borrow_mut() = value.read().clone());
        Input::new(value).auto_focus(true).width(Size::fill())
    }
}

#[test]
fn typing_reaches_a_focused_text_field_and_asks_for_the_keyboard() {
    let _clock = crate::clock::install();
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
        root.tick(now());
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
    /// Each placement the card was asked to be placed again with, in order.
    replaced: RefCell<Vec<PopupRequest>>,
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

    fn resize(&self, token: Token, placement: &PopupRequest) {
        self.resized.borrow_mut().push((token, placement.size));
        self.replaced.borrow_mut().push(*placement);
    }

    fn close(&self, token: Token) {
        self.closed.borrow_mut().push(token);
    }
}

#[test]
fn a_menu_goes_to_the_hosts_popup_backend_and_is_drawn_in_a_second_root() {
    let _clock = crate::clock::install();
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
        pass(FRAME);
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
    let _clock = crate::clock::install();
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
    let _clock = crate::clock::install();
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
        pass(FRAME);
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
    let _clock = crate::clock::install();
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
    let _clock = crate::clock::install();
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
    root.tick(now());
    assert_eq!(
        root.take_requests(),
        vec![WindowRequest::Title("Bar".into())]
    );
    assert!(root.take_requests().is_empty());
}

#[test]
fn a_dropped_root_leaves_nothing_behind() {
    let _clock = crate::clock::install();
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

/// The first row of the page menu's card, in the card's own pixels (a card has a gutter of 8 px around it).
const FIRST_ROW: (f32, f32) = (60.0, 30.0);
/// A point lower in the card.
const LOWER_IN_THE_CARD: (f32, f32) = (60.0, 70.0);

#[test]
fn a_popup_root_whose_opener_is_gone_takes_no_input_runs_nothing_and_draws_nothing() {
    let _clock = crate::clock::install();
    let (root, _pixels, mut popup, mut popup_pixels, _host) = open_page_menu();
    let opener = root.id();
    assert!(!popup.orphaned());
    assert_eq!(popup.opener(), Some(opener));
    popup.pointer_move(FIRST_ROW.0, FIRST_ROW.1);
    popup.tick(now());

    drop(root);
    assert!(popup.orphaned() && !EmbedRoot::exists(opener));
    popup.pointer_move(LOWER_IN_THE_CARD.0, LOWER_IN_THE_CARD.1);
    popup.tick(now());
    assert_eq!(popup.next_frame_due(), None, "an orphan wants no frame");
    let drew = popup.render(&mut popup_pixels);
    assert!(drew.is_empty(), "an orphan draws nothing: {drew:?}");
    let mut shown = vec![0_u8; popup_pixels.len()];
    assert!(
        popup.restore_frame(&mut shown, &popup_pixels).is_none(),
        "and gives back nothing it saved"
    );
}

#[test]
fn what_a_backend_tells_an_opener_that_is_gone_is_not_delivered() {
    let _clock = crate::clock::install();
    let (root, _pixels, _popup, _popup_pixels, host) = open_page_menu();
    drop(root);
    let asked = host.asked.borrow();
    let (_, request) = &asked[0];
    // A dismissal writes the opener's state, which went with it.
    let told = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        request.notify(PopupEvent::Dismissed);
        request.notify(PopupEvent::Refused);
    }));
    assert!(told.is_ok(), "the notice reached a state that is gone");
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
    let _clock = crate::clock::install();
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
        pass(FRAME);
    }
    assert!(
        !root.wants_keyboard(),
        "Enter chose the row and closed the menu"
    );
}

#[test]
fn a_popup_root_that_was_kept_shows_the_next_open_of_its_menu_as_a_new_one_does() {
    let _clock = crate::clock::install();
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
        pass(FRAME);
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
                // ui-lint: allow(a bare box that counts the presses on it; the colour only marks it)
                rect()
                    // ui-lint: allow(a test fixture's box)
                    .width(Size::px(60.0))
                    // ui-lint: allow(a test fixture's box)
                    .height(Size::px(40.0))
                    // ui-lint: allow(a test fixture's box)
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

fn wait_until_closed(root: &mut EmbedRoot, pixels: &mut [u8]) {
    let end = Instant::now() + Duration::from_secs(10);
    while root.wants_keyboard() && Instant::now() < end {
        frame(root, pixels);
        pass(FRAME);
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

    kept.tick(now());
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
    let _clock = crate::clock::install();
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
    let _clock = crate::clock::install();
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
    let _clock = crate::clock::install();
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
    let _clock = crate::clock::install();
    let mut root = EmbedRoot::new(|| Rows.into_element(), (200.0, 100.0), 1.0, appearance());
    let mut pixels = Vec::new();
    settle(&mut root, &mut pixels);
    root.resize((300.0, 120.0));
    assert_eq!(root.pixel_size(), (300, 120));
    pixels.resize(root.pixel_buffer_len(), 0);
    root.tick(now());
    assert_eq!(root.render(&mut pixels).rects(), &[[0, 0, 300, 120]]);
    root.set_scale(2.0);
    assert_eq!(root.pixel_size(), (600, 240));
    pixels.resize(root.pixel_buffer_len(), 0);
    root.tick(now());
    assert_eq!(root.render(&mut pixels).rects(), &[[0, 0, 600, 240]]);
}

#[test]
fn a_new_accent_repaints_the_root() {
    let _clock = crate::clock::install();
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
    let _clock = crate::clock::install();
    let shared = Shared::new(false);
    let reader = shared.clone();
    let mut root = EmbedRoot::new(
        move || {
            let on = reader.use_value();
            let tokens = crate::surface::use_tokens();
            rect()
                .expanded()
                .tw(&tokens, &[bg(if on { Paint::Accent } else { Paint::Bg })])
        },
        (40.0, 40.0),
        1.0,
        appearance(),
    );
    let mut pixels = Vec::new();
    settle(&mut root, &mut pixels);
    let dark = pixels.clone();
    assert!(!shared.set(false), "an equal value changes nothing");
    root.tick(now());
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

/// A host gives a popup's root the new appearance as it gives its opener: the opener's tokens change,
/// and the card, drawn by a root of its own that reads them, is drawn again in the new scheme.
#[test]
fn a_new_scheme_repaints_the_popup_of_the_root_that_opened_it() {
    let _clock = crate::clock::install();
    let (mut root, mut pixels, mut popup, mut popup_pixels, _host) = open_page_menu();
    let before = popup_pixels.clone();
    let mut other = appearance();
    other.scheme = if other.scheme == Scheme::PreferLight {
        Scheme::PreferDark
    } else {
        Scheme::PreferLight
    };
    root.set_appearance(other.clone());
    popup.set_appearance(other);
    settle(&mut root, &mut pixels);
    let damage = settle(&mut popup, &mut popup_pixels);
    assert!(!damage.is_empty(), "the popup was drawn again");
    assert_ne!(before, popup_pixels, "the card changed colour");
}

// ---- The shell's menu (`desktop::desk_menu`) through the host's popups ----------------------

mod desk_menu {
    use super::*;
    use crate::desktop::{
        DeskMenuAt, desk_menu, desk_menu_item, desk_menu_separator, desk_submenu,
    };
    use crate::shell::overlays::use_overlays;
    use std::cell::RefCell;

    /// What the rows did, in order.
    type Log = Rc<RefCell<Vec<String>>>;

    /// A page that opens the shell's menu at the pointer on a right click.
    #[derive(Clone)]
    struct DeskPage {
        log: Log,
        passive: bool,
    }

    impl PartialEq for DeskPage {
        fn eq(&self, other: &Self) -> bool {
            Rc::ptr_eq(&self.log, &other.log)
        }
    }

    fn menu(log: &Log) -> crate::desktop::DeskMenu {
        let say = |name: &'static str| {
            let log = log.clone();
            move |_: ()| log.borrow_mut().push(name.to_string())
        };
        desk_menu(vec![
            desk_menu_item("Open Terminal", say("terminal")),
            desk_menu_item("Bingux Settings", say("settings")),
            desk_menu_separator(),
            desk_menu_item("Display Settings", say("display")).disabled(),
            desk_submenu(
                "More",
                vec![
                    desk_menu_item("Inner one", say("inner one")),
                    desk_menu_item("Inner two", say("inner two")),
                ],
            ),
        ])
        .compact()
    }

    impl Component for DeskPage {
        fn render(&self) -> impl IntoElement {
            let _ = use_tokens();
            let overlays = use_overlays();
            let log = self.log.clone();
            let passive = self.passive;
            rect()
                .expanded()
                .on_pointer_down(move |event: Event<PointerEventData>| {
                    let right = matches!(
                        event.data(),
                        PointerEventData::Mouse(mouse) if mouse.button == Some(MouseButton::Right)
                    );
                    if !right {
                        return;
                    }
                    let at = event.global_location();
                    overlays.show_desk_menu(
                        DeskMenuAt::Desktop((at.x as f32, at.y as f32)),
                        if passive {
                            menu(&log).passive()
                        } else {
                            menu(&log)
                        },
                    );
                })
        }
    }

    /// A card in the popup root starts at the host's gutter (8 px) and the rows 8 px inside it.
    const GUTTER: f32 = 8.0;
    const ROW0: f32 = GUTTER + 8.0;

    /// The middle of the disabled "Display Settings": after two rows and a 9 px separator, 2 apart.
    const DISABLED: f32 = ROW0 + 91.0 + 19.0;
    /// The middle of the submenu row "More" under it.
    const MORE: f32 = ROW0 + 131.0 + 19.0;

    /// The y of the middle of row `index` of a menu with no separator before it (38 px rows, 2 apart).
    fn row_y(index: usize) -> f32 {
        ROW0 + index as f32 * 40.0 + 19.0
    }

    struct Open {
        root: EmbedRoot,
        pixels: Vec<u8>,
        popup: EmbedRoot,
        popup_pixels: Vec<u8>,
        host: Rc<TestHost>,
        log: Log,
    }

    fn open() -> Open {
        open_in((800.0, 600.0), (300.0, 200.0), 1.0)
    }

    /// The opener is a root of `size` and the right click is at `at` in it.
    fn open_in(size: (f32, f32), at: (f32, f32), scale: f64) -> Open {
        open_with(size, at, scale, false)
    }

    /// As [`open_in`], the menu being [passive](crate::desktop::DeskMenu::passive) or not.
    fn open_with(size: (f32, f32), at: (f32, f32), scale: f64, passive: bool) -> Open {
        let host = Rc::new(TestHost::default());
        let log = Log::default();
        let page = DeskPage {
            log: log.clone(),
            passive,
        };
        let mut root = EmbedRoot::new(
            move || page.clone().into_element(),
            size,
            scale,
            appearance(),
        );
        root.set_popup_backend(host.clone());
        let mut pixels = Vec::new();
        settle(&mut root, &mut pixels);
        root.pointer_move(at.0, at.1);
        root.pointer_down(at.0, at.1, PointerButton::Right);
        root.pointer_up(at.0, at.1, PointerButton::Right);
        settle(&mut root, &mut pixels);
        let mut popup = {
            let asked = host.asked.borrow();
            let (token, request) = asked.first().expect("the right click opened the menu");
            EmbedRoot::popup(request, *token, scale)
        };
        let mut popup_pixels = Vec::new();
        settle(&mut popup, &mut popup_pixels);
        Open {
            root,
            pixels,
            popup,
            popup_pixels,
            host,
            log,
        }
    }

    impl Open {
        fn key(&mut self, keysym: &str) {
            let text = if keysym == "space" { " " } else { "" };
            self.root.key(&KeyEvent::down(keysym, text));
            self.root.key(&KeyEvent::up(keysym));
            settle(&mut self.root, &mut self.pixels);
            settle(&mut self.popup, &mut self.popup_pixels);
        }

        /// Both roots tick until neither has anything left: what a host's loop does when each has
        /// been woken.
        fn catch_up(&mut self) {
            for _ in 0..2 {
                settle(&mut self.root, &mut self.pixels);
                settle(&mut self.popup, &mut self.popup_pixels);
            }
        }

        fn pixel(&self, x: f32, y: f32) -> [u8; 4] {
            let (width, _) = self.popup.pixel_size();
            let at = (y.round() as usize * width as usize + x.round() as usize) * 4;
            self.popup_pixels[at..at + 4].try_into().unwrap()
        }

        fn labels(&self) -> Vec<String> {
            self.popup.core.labels()
        }

        fn closed(&mut self) -> bool {
            let end = Instant::now() + Duration::from_secs(10);
            while self.root.wants_keyboard() && Instant::now() < end {
                frame(&mut self.root, &mut self.pixels);
                pass(FRAME);
            }
            !self.root.wants_keyboard()
        }
    }

    /// The pixel a hovered row has over the card, as the sum of its channels.
    fn weight(pixel: [u8; 4]) -> u32 {
        pixel.iter().map(|channel| u32::from(*channel)).sum()
    }

    /// A right click that comes while a dismissed menu still fades out opens the next menu at once: a menu that has started to
    /// close takes no press (its shield goes passive), and `menus_open` says it is closed from the dismissal on, while
    /// `wants_keyboard` still counts the fading card.
    #[test]
    fn a_right_click_while_a_dismissed_menu_fades_out_opens_the_next_at_once() {
        let _clock = crate::clock::install();
        let mut open = open();
        assert!(open.root.menus_open(), "the first menu is up");
        open.host.asked.borrow()[0].1.notify(PopupEvent::Dismissed);
        frame(&mut open.root, &mut open.pixels);
        assert!(!open.root.menus_open(), "a dismissed menu is not up");
        assert!(
            open.root.wants_keyboard(),
            "its card still fades out: the overlay is there"
        );
        open.root.pointer_move(500.0, 100.0);
        open.root.pointer_down(500.0, 100.0, PointerButton::Right);
        open.root.pointer_up(500.0, 100.0, PointerButton::Right);
        // The press is delivered in one turn and the menu it asked for drawn in the next: still inside the 120 ms fade.
        frame(&mut open.root, &mut open.pixels);
        frame(&mut open.root, &mut open.pixels);
        assert_eq!(
            open.host.asked.borrow().len(),
            2,
            "the press reached the page under the fading menu and asked for the next one"
        );
        assert!(open.root.menus_open(), "the next menu is up");
    }

    /// A menu card is a root of its own, 220 px wide, far below the width at which bingux-ui reads a
    /// window as a phone's, and the root that opens it is as small (the wallpaper's is 8 px square,
    /// a click catcher). The card draws the desktop's 14 px body text all the same: the host gives
    /// every root the desktop's regular density, so no plugin has to wrap its card in a scope.
    #[test]
    fn a_narrow_menu_card_draws_the_desktops_14_px_text_at_1x_and_2x() {
        let _clock = crate::clock::install();
        for scale in [1.0, 2.0] {
            let open = open_in((8.0, 8.0), (4.0, 4.0), scale);
            assert_eq!(open.popup.size().0, 220.0 + 2.0 * GUTTER);
            let sizes = open.popup.core.text_sizes();
            for row in [
                "Open Terminal",
                "Bingux Settings",
                "Display Settings",
                "More",
            ] {
                let (_, size) = sizes
                    .iter()
                    .find(|(text, _)| text == row)
                    .unwrap_or_else(|| panic!("the card draws {row:?} at {scale}x: {sizes:?}"));
                assert_eq!(*size, 14, "{row:?} at {scale}x");
            }
        }
    }

    /// A menu that is only shown (`DeskMenu::passive`) takes no keyboard: its root does not ask for it, and the popup the host is
    /// asked for says so, where a menu that is not passive does both.
    #[test]
    fn a_passive_menu_takes_no_keyboard_where_another_menu_takes_it() {
        let taken = open();
        assert!(taken.root.wants_keyboard());
        assert!(taken.host.asked.borrow()[0].1.takes_keyboard());
        let shown = open_with((800.0, 600.0), (300.0, 200.0), 1.0, true);
        assert!(shown.root.menus_open(), "the menu is up");
        assert!(
            !shown.root.wants_keyboard(),
            "and the root does not want the keyboard for it"
        );
        assert!(!shown.host.asked.borrow()[0].1.takes_keyboard());
    }

    /// The same for a root the host makes as a surface: a 220 px wide one draws 14 px text.
    #[test]
    fn a_narrow_root_draws_the_desktops_14_px_text_at_1x_and_2x() {
        let _clock = crate::clock::install();
        for scale in [1.0, 2.0] {
            let root = EmbedRoot::new(
                || {
                    let tokens = crate::surface::use_tokens();
                    crate::style::desktop::DESK_TEXT
                        .label(&tokens, "Change Background…")
                        .into_element()
                },
                (220.0, 60.0),
                scale,
                appearance(),
            );
            let mut root = root;
            let mut pixels = Vec::new();
            settle(&mut root, &mut pixels);
            assert_eq!(
                root.core.text_sizes(),
                vec![("Change Background…".to_string(), 14)],
                "at {scale}x"
            );
        }
    }

    /// The body text of a component of the app: it renders below the window host, which keeps a density of its window and
    /// derives the class from the width of the buffer and the latest pointer, so what the pin holds is read there.
    #[derive(PartialEq, Clone)]
    struct Note;

    impl Component for Note {
        fn render(&self) -> impl IntoElement {
            let tokens = crate::surface::use_tokens();
            crate::style::desktop::DESK_TEXT.label(&tokens, "Change Background…")
        }
    }

    /// A component under the window host reads the host's pin too, in a root as narrow as a card and after a finger touched it:
    /// 14 px body text, not the phone's 15 px.
    #[test]
    fn a_component_of_a_narrow_root_reads_the_regular_density_at_1x_and_2x_and_after_a_touch() {
        let _clock = crate::clock::install();
        for scale in [1.0, 2.0] {
            let mut root =
                EmbedRoot::new(|| Note.into_element(), (220.0, 60.0), scale, appearance());
            let mut pixels = Vec::new();
            settle(&mut root, &mut pixels);
            let note = vec![("Change Background…".to_string(), 14)];
            assert_eq!(root.core.text_sizes(), note, "at {scale}x");
            root.touch_down(1, 10.0, 10.0);
            root.touch_up(1, 10.0, 10.0);
            settle(&mut root, &mut pixels);
            assert_eq!(root.core.text_sizes(), note, "after a touch at {scale}x");
        }
    }

    #[test]
    fn the_menu_is_asked_of_the_backend_where_the_pointer_was_and_drawn_in_a_second_root() {
        let _clock = crate::clock::install();
        let open = open();
        let asked = open.host.asked.borrow();
        assert_eq!(asked.len(), 1);
        let (_, request) = &asked[0];
        assert_eq!(request.parent(), Parent::Window(open.root.id()));
        let place = request.placement();
        assert_eq!(
            (place.anchor.x, place.anchor.y, place.edge, place.gravity),
            (300.0, 200.0, Edge::TopLeft, Edge::BottomRight),
            "the desktop's menu has its corner at the pointer"
        );
        assert_eq!(
            (
                place.adjust.flip_x,
                place.adjust.flip_y,
                place.adjust.slide_x
            ),
            (false, false, true),
            "and slides, never flips (`DesktopMenu.qml`)"
        );
        assert_eq!(
            place.keep_clear.top, 40.0,
            "the bar keeps it out of its room"
        );
        // Four rows, a 9 px separator and four gaps of 2, inside 8 px of card: 169 + 16.
        assert_eq!(place.size, (220.0, 185.0));
        assert!(open.root.wants_keyboard());
        assert!(
            !open
                .root
                .core
                .labels()
                .iter()
                .any(|text| text == "Open Terminal"),
            "the card is the popup's, not the root's"
        );
        assert!(open.labels().iter().any(|text| text == "Open Terminal"));
    }

    #[test]
    fn a_pointer_moving_over_a_row_lights_it_in_the_popups_root() {
        let _clock = crate::clock::install();
        let mut open = open();
        // The row's right end holds no text: the same x on two rows differs only by the fill.
        let x = GUTTER + 190.0;
        let idle = weight(open.pixel(x, row_y(1)));
        assert_eq!(
            idle,
            weight(open.pixel(x, row_y(0))),
            "no row is lit at rest"
        );
        open.popup.pointer_move(60.0, row_y(1));
        settle(&mut open.popup, &mut open.popup_pixels);
        let lit = weight(open.pixel(x, row_y(1)));
        assert!(
            lit > idle,
            "the row under the pointer is lit: {lit} over {idle}"
        );
        assert_eq!(idle, weight(open.pixel(x, row_y(0))), "and only that row");
        // The pointer going on to the disabled row lights nothing.
        open.popup.pointer_move(60.0, DISABLED);
        settle(&mut open.popup, &mut open.popup_pixels);
        assert_eq!(
            weight(open.pixel(x, row_y(1))),
            idle,
            "the first row went dark again"
        );
        assert_eq!(
            weight(open.pixel(x, DISABLED)),
            idle,
            "a disabled row does not light"
        );
        // And off the card altogether.
        open.popup.pointer_move(60.0, row_y(0));
        settle(&mut open.popup, &mut open.popup_pixels);
        assert!(weight(open.pixel(x, row_y(0))) > idle);
        open.popup.leave();
        settle(&mut open.popup, &mut open.popup_pixels);
        assert_eq!(weight(open.pixel(x, row_y(0))), idle, "the pointer left");
    }

    #[test]
    fn the_arrows_the_host_sends_to_the_opener_light_the_rows_of_the_popup_in_order() {
        let _clock = crate::clock::install();
        let mut open = open();
        let x = GUTTER + 190.0;
        let idle = weight(open.pixel(x, row_y(0)));
        open.key("Down");
        assert!(
            weight(open.pixel(x, row_y(0))) > idle,
            "the first Down lights the first row"
        );
        open.key("Down");
        assert_eq!(weight(open.pixel(x, row_y(0))), idle);
        assert!(weight(open.pixel(x, row_y(1))) > idle, "the next row");
        // The separator is 9 px, so row 3 and 4 are lower; the disabled "Display Settings" is
        // skipped and the third Down reaches "More".
        open.key("Down");
        assert_eq!(weight(open.pixel(x, row_y(1))), idle);
        assert!(
            weight(open.pixel(x, MORE)) > idle,
            "the disabled row was skipped"
        );
        open.key("Down");
        assert!(
            weight(open.pixel(x, row_y(0))) > idle,
            "wrapping to the first row"
        );
    }

    #[test]
    fn enter_runs_the_lit_row_and_closes_the_menu() {
        let _clock = crate::clock::install();
        let mut open = open();
        open.key("Down");
        open.key("Down");
        open.key("Return");
        assert!(open.closed(), "Enter closed the menu");
        assert_eq!(open.log.borrow().as_slice(), ["settings"]);
        assert_eq!(
            open.host.closed.borrow().len(),
            1,
            "and the host was asked to close its popup"
        );
    }

    #[test]
    fn right_opens_a_submenu_as_a_page_and_left_comes_back_then_closes() {
        let _clock = crate::clock::install();
        let mut open = open();
        open.key("Up");
        open.key("Right");
        let labels = open.labels();
        assert!(labels.iter().any(|text| text == "Back"), "{labels:?}");
        assert!(labels.iter().any(|text| text == "Inner one"), "{labels:?}");
        assert!(
            !labels.iter().any(|text| text == "Open Terminal"),
            "the page replaced the rows: {labels:?}"
        );
        assert!(
            !open.host.resized.borrow().is_empty(),
            "the card changed size with the page and the host was told"
        );
        open.key("Down");
        open.key("Down");
        open.key("Return");
        assert!(open.closed());
        assert_eq!(open.log.borrow().as_slice(), ["inner two"]);
    }

    #[test]
    fn left_on_a_page_goes_back_and_on_the_first_page_closes() {
        let _clock = crate::clock::install();
        let mut open = open();
        open.key("Up");
        open.key("Right");
        open.key("Left");
        let labels = open.labels();
        assert!(
            labels.iter().any(|text| text == "Open Terminal"),
            "{labels:?}"
        );
        assert!(!labels.iter().any(|text| text == "Back"));
        open.key("Left");
        assert!(open.closed(), "Left from the first page closes the menu");
        assert!(open.log.borrow().is_empty());
    }

    #[test]
    fn escape_closes_the_menu_from_a_page() {
        let _clock = crate::clock::install();
        let mut open = open();
        open.key("Up");
        open.key("Right");
        open.key("Escape");
        assert!(open.closed());
        assert!(open.log.borrow().is_empty());
    }

    /// The press and the release go in with no tick between, as a quick click is delivered in one turn of a host.
    #[test]
    fn a_click_on_a_row_in_the_popup_runs_it_and_a_click_on_a_submenu_row_opens_its_page() {
        let _clock = crate::clock::install();
        let mut open = open();
        open.popup.pointer_move(60.0, MORE);
        open.popup.pointer_down(60.0, MORE, PointerButton::Left);
        open.popup.pointer_up(60.0, MORE, PointerButton::Left);
        open.catch_up();
        assert!(open.labels().iter().any(|text| text == "Inner two"));
        // Back is the first thing of the page.
        let back = ROW0 + 18.0;
        open.popup.pointer_move(60.0, back);
        open.popup.pointer_down(60.0, back, PointerButton::Left);
        open.popup.pointer_up(60.0, back, PointerButton::Left);
        open.catch_up();
        assert!(open.labels().iter().any(|text| text == "Open Terminal"));
        open.popup.pointer_move(60.0, row_y(0));
        open.popup.pointer_down(60.0, row_y(0), PointerButton::Left);
        open.popup.pointer_up(60.0, row_y(0), PointerButton::Left);
        open.catch_up();
        assert!(open.closed());
        assert_eq!(open.log.borrow().as_slice(), ["terminal"]);
    }

    #[test]
    fn a_press_outside_the_card_closes_the_menu_and_runs_nothing() {
        let _clock = crate::clock::install();
        let mut open = open();
        open.root.pointer_move(700.0, 500.0);
        open.root.pointer_down(700.0, 500.0, PointerButton::Left);
        open.root.pointer_up(700.0, 500.0, PointerButton::Left);
        settle(&mut open.root, &mut open.pixels);
        assert!(open.closed());
        assert!(open.log.borrow().is_empty());
    }

    // ---- A stack menu follows its rows (`DockAppMenu.qml:55-67`) ----

    /// A page that keeps an app-menu-like stack of as many rows as its state says open over a tile, shown again when the number
    /// changes, as the dock does when a card or a player comes while the menu is open.
    #[derive(Clone, PartialEq)]
    struct StackPage {
        rows: State<usize>,
    }

    fn stack(rows: usize) -> crate::desktop::DeskMenu {
        desk_menu(
            (0..rows)
                .map(|row| desk_menu_item(format!("Row {row}"), |_: ()| {}))
                .collect(),
        )
        .stack()
        .fixed_width(280.0)
        .output(800.0, 600.0)
    }

    impl Component for StackPage {
        fn render(&self) -> impl IntoElement {
            let _ = use_tokens();
            let overlays = use_overlays();
            let rows = *self.rows.read();
            use_side_effect_with_deps(&rows, move |&rows: &usize| {
                let tile = crate::desktop::AnchorRect {
                    x: 360.0,
                    y: 520.0,
                    width: 80.0,
                    height: 64.0,
                };
                overlays.show_desk_menu(DeskMenuAt::Above(tile), stack(rows));
            });
            rect().expanded()
        }
    }

    #[test]
    fn a_stack_menu_shown_again_with_more_rows_grows_over_240_ms_keeping_the_edge_it_hangs_from() {
        // On the test clock: the motion's 240 ms are 15 frames of 16 ms, whatever the machine is doing.
        let _clock = crate::clock::install();
        let host = Rc::new(TestHost::default());
        let rows = State::create_global(2_usize);
        let page = StackPage { rows };
        let mut root = EmbedRoot::new(
            move || page.clone().into_element(),
            (800.0, 600.0),
            1.0,
            appearance(),
        );
        root.set_popup_backend(host.clone());
        let mut pixels = Vec::new();
        settle(&mut root, &mut pixels);
        let first = host.asked.borrow()[0].1.placement().size;
        assert_eq!(
            first,
            (280.0, 2.0 * 38.0 + 2.0 + 16.0),
            "two rows, opened at once"
        );
        assert!(host.resized.borrow().is_empty(), "opening is not a resize");
        // Three more rows while it is open.
        let mut rows = rows;
        rows.set(5);
        let started = now();
        // The opener draws nothing (its card is the popup's), so a quiet frame does not say the motion is over: run frames for
        // as long as the motion lasts and a little more.
        while crate::clock::elapsed(started) < Duration::from_millis(500) {
            frame(&mut root, &mut pixels);
            pass(FRAME);
        }
        let sizes: Vec<f32> = host
            .resized
            .borrow()
            .iter()
            .map(|(_, size)| size.1)
            .collect();
        let last = 5.0 * 38.0 + 4.0 * 2.0 + 16.0;
        assert!(
            (sizes.last().expect("resized") - last).abs() < 0.01,
            "it ends as tall as its rows: {sizes:?}"
        );
        assert!(
            sizes.windows(2).all(|pair| pair[0] <= pair[1]),
            "it only grows: {sizes:?}"
        );
        let between = sizes.iter().filter(|h| **h > first.1 && **h < last).count();
        assert!(between >= 4, "it grew in steps, not at once: {sizes:?}");
        assert!(
            crate::clock::elapsed(started) >= Duration::from_millis(200),
            "over 240 ms"
        );
        // The card hangs from the tile: its bottom edge is where it was for every step.
        let anchors: Vec<f32> = host
            .replaced
            .borrow()
            .iter()
            .map(|request| request.anchor.y)
            .collect();
        assert!(
            anchors.windows(2).all(|pair| pair[0] == pair[1]),
            "the same anchor every step: {anchors:?}"
        );
    }
}

#[test]
fn preparing_the_thread_is_harmless_to_repeat_and_to_follow_with_a_root() {
    warm_process_caches();
    assert!(
        prepare_thread(),
        "the typefaces exist once the warm-up has run"
    );
    assert!(prepare_thread());
}

/// A root that builds right after the hand-over measures text, and the families of that text include the monospace family. The
/// warm-up has made it by then: a thread that found it unmade would run `fc-list` itself, and on the plugin thread that is a wait.
#[test]
fn the_monospace_family_is_made_before_the_text_engine_is_handed_over() {
    let mut parts = Vec::new();
    warm_process_caches_with(|part| parts.push(part));
    let at = |name: &str| {
        parts
            .iter()
            .position(|part| *part == name)
            .unwrap_or_else(|| panic!("the warm-up has a part called {name}: {parts:?}"))
    };
    assert!(
        at("monospace family") < at("hand-over"),
        "the roots are woken after: {parts:?}"
    );
    assert!(
        at("interface font") < at("hand-over"),
        "and the interface font: {parts:?}"
    );
}

/// The interface font's typefaces are made on the warm-up thread and only registered by the thread that lays text out.
#[test]
fn typefaces_made_on_another_thread_lay_text_out_on_this_one() {
    std::thread::spawn(warm_process_caches)
        .join()
        .expect("the warm-up thread ends");
    assert!(prepare_thread());
    assert!(super::core::shared_text_width("Hello, world") > 20.0);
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
                // The quiet starts when the turn is over, not when it began: a render that a loaded machine takes long over
                // is not a stretch in which the root asked for nothing.
                last = Instant::now();
            } else if until_quiet
                && root.next_frame_due().is_none()
                && now.duration_since(last) >= Self::QUIET
            {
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
            // ui-lint: allow(a test row spaced by a fixed gap)
            .spacing(8.0)
            .child(crate::desktop::animated_count(self.0).format(|count| format!("{count}%")))
            .child(
                rect()
                    .width(Size::px(width))
                    // ui-lint: allow(a test bar whose width follows an animation)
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

/// The app's menu keeps which row is lit in the opener's state, and a pointer over a row of the popup
/// writes it from the popup's root. The opener's host is woken by the runner's own channel (the waker the
/// root gave its runner when it polled), as it is for a task that became ready: the popup adds nothing. The
/// host then ticks the opener, which publishes the lit row to the popup.
///
/// The opener is let go quiet first. While the menu opens (160 ms) the opener's frames have no damage, and it
/// is not quiet: it runs on the animation clock, which the host ticks for, and a write then needs no wake.
#[test]
fn a_pointer_over_a_row_of_an_app_menu_wakes_the_quiet_opener_which_then_lights_the_row() {
    let _clock = crate::clock::install();
    use std::sync::atomic::{AtomicUsize, Ordering};
    let host = Rc::new(TestHost::default());
    let mut root = EmbedRoot::new(|| Page.into_element(), (800.0, 600.0), 1.0, appearance());
    let woken = Arc::new(AtomicUsize::new(0));
    let counter = woken.clone();
    root.set_waker(move || {
        counter.fetch_add(1, Ordering::SeqCst);
    });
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
    for _ in 0..60 {
        frame(&mut root, &mut pixels);
        frame(&mut popup, &mut popup_pixels);
        pass(FRAME);
    }
    let idle = popup_pixels.clone();
    // A control: a pointer off the card writes nothing the opener hears.
    let before = woken.load(Ordering::SeqCst);
    popup.pointer_move(2.0, 2.0);
    settle(&mut popup, &mut popup_pixels);
    assert_eq!(
        woken.load(Ordering::SeqCst),
        before,
        "a pointer off the card wakes nothing"
    );
    assert_eq!(idle, popup_pixels, "and lights nothing");
    // The first row of the card: the gutter, the card's padding and half a row.
    popup.pointer_move(60.0, 8.0 + 8.0 + 16.0);
    settle(&mut popup, &mut popup_pixels);
    assert!(
        woken.load(Ordering::SeqCst) > before,
        "the popup's write to the opener's state wakes the opener's host"
    );
    settle(&mut root, &mut pixels);
    settle(&mut popup, &mut popup_pixels);
    assert_ne!(
        idle, popup_pixels,
        "the row under the pointer is lit once the opener ticked"
    );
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

/// A page of one icon drawn from pixels.
#[derive(PartialEq, Clone)]
struct PixmapPage;

impl Component for PixmapPage {
    fn render(&self) -> impl IntoElement {
        let pixels = [0xff, 0x7a, 0x00, 0xff].repeat(22 * 22);
        crate::app_icon::pixmap_icon(22, 22, &pixels, IconSize::Control)
    }
}

#[test]
fn an_icon_made_from_pixels_is_drawn_in_its_colours() {
    let _clock = crate::clock::install();
    let mut root = EmbedRoot::new(
        || PixmapPage.into_element(),
        (40.0, 40.0),
        1.0,
        appearance(),
    );
    let mut pixels = Vec::new();
    let mut orange = 0;
    for _ in 0..100 {
        settle(&mut root, &mut pixels);
        // The buffer is BGRA or RGBA: orange is 255, 122, 0 read either way round.
        orange = pixels
            .as_chunks::<4>()
            .0
            .iter()
            .filter(|p| p[1] == 0x7a && ((p[0], p[2]) == (0, 0xff) || (p[0], p[2]) == (0xff, 0)))
            .count();
        if orange > 0 {
            break;
        }
        pass(FRAME);
    }
    assert!(
        orange >= 100,
        "the 16 px icon has about 256 orange pixels, found {orange}"
    );
}

/// A pill that counts the buttons it hears.
#[derive(Clone)]
struct Buttons(Rc<Cell<[u32; 3]>>);

impl PartialEq for Buttons {
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.0, &other.0)
    }
}

impl Component for Buttons {
    fn render(&self) -> impl IntoElement {
        let (left, right, middle) = (self.0.clone(), self.0.clone(), self.0.clone());
        crate::desktop::desktop_scope(
            crate::desktop::pill([rect()
                .tw_layout(&[w(Dim::Box14), h(Dim::Box1)])
                .into_element()])
            .on_press("Pill", move |()| {
                let mut heard = left.get();
                heard[0] += 1;
                left.set(heard);
            })
            .on_secondary(move |()| {
                let mut heard = right.get();
                heard[1] += 1;
                right.set(heard);
            })
            .on_middle(move |()| {
                let mut heard = middle.get();
                heard[2] += 1;
                middle.set(heard);
            }),
        )
    }
}

#[test]
fn a_pill_answers_the_left_the_right_and_the_middle_button_once_each() {
    let _clock = crate::clock::install();
    let heard = Rc::new(Cell::new([0; 3]));
    let page = Buttons(heard.clone());
    let mut root = EmbedRoot::new(
        move || page.clone().into_element(),
        (120.0, 40.0),
        1.0,
        appearance(),
    );
    let mut pixels = Vec::new();
    settle(&mut root, &mut pixels);
    root.pointer_move(20.0, 16.0);
    settle(&mut root, &mut pixels);
    for button in [
        PointerButton::Left,
        PointerButton::Right,
        PointerButton::Middle,
    ] {
        root.pointer_down(20.0, 16.0, button);
        root.pointer_up(20.0, 16.0, button);
        settle(&mut root, &mut pixels);
    }
    assert_eq!(heard.get(), [1, 1, 1], "left, right and middle");
}

/// A page of one application icon, which also tells the test the text colour the page's tokens give.
#[derive(Clone)]
struct IconPage(&'static str, Rc<Cell<Option<(u8, u8, u8)>>>);

impl PartialEq for IconPage {
    fn eq(&self, other: &Self) -> bool {
        self.0 == other.0 && Rc::ptr_eq(&self.1, &other.1)
    }
}

impl Component for IconPage {
    fn render(&self) -> impl IntoElement {
        let tokens = use_tokens();
        let text = DeskPaint::Text.color(&tokens);
        self.1.set(Some((text.r(), text.g(), text.b())));
        crate::app_icon::app_icon(self.0, IconSize::App)
    }
}

/// The pixels of a 32 px page of the icon `name` that are in the text colour: the glyph's body, whatever order the buffer is in.
fn text_coloured(name: &'static str) -> usize {
    let text = Rc::new(Cell::new(None));
    let page = IconPage(name, Rc::clone(&text));
    let mut root = EmbedRoot::new(
        move || page.clone().into_element(),
        (32.0, 32.0),
        1.0,
        appearance(),
    );
    let mut pixels = Vec::new();
    let mut found = 0;
    for _ in 0..100 {
        settle(&mut root, &mut pixels);
        let (r, g, b) = text.get().expect("the page was rendered");
        let near = |a: u8, b: u8| a.abs_diff(b) <= 6;
        found = pixels
            .as_chunks::<4>()
            .0
            .iter()
            .filter(|p| {
                p[3] > 240
                    && ((near(p[0], r) && near(p[1], g) && near(p[2], b))
                        || (near(p[0], b) && near(p[1], g) && near(p[2], r)))
            })
            .count();
        if found > 0 {
            break;
        }
        pass(FRAME);
    }
    found
}

#[test]
fn an_app_icon_named_after_a_bundled_symbolic_glyph_is_drawn_from_the_set_in_the_text_colour() {
    let _clock = crate::clock::install();
    // A notification from the shell itself names `dialog-error-symbolic`; the icon theme's file for it is a fixed dark fill, or the
    // theme has none and the slot is blank, so the name is drawn from the bundled set before the theme is asked.
    let found = text_coloured("dialog-error-symbolic");
    assert!(
        found >= 300,
        "the 32 px error glyph has about 700 pixels in the text colour, found {found}"
    );
}

/// The cells of the box `left..right` by `top..bottom` that lie outside the rounded shape of a card of corner radius `radius`:
/// the corner cells whose middle is more than `radius` and a little from the corner's circle centre.
fn outside_the_corners(
    (left, top, right, bottom): (usize, usize, usize, usize),
    radius: f32,
) -> Vec<(usize, usize)> {
    let mut cells = Vec::new();
    for y in top..bottom {
        for x in left..right {
            let (cx, cy) = (x as f32 + 0.5, y as f32 + 0.5);
            let dx = (left as f32 + radius - cx).max(cx - (right as f32 - radius));
            let dy = (top as f32 + radius - cy).max(cy - (bottom as f32 - radius));
            if dx > 0.0 && dy > 0.0 && dx.hypot(dy) > radius + 0.75 {
                cells.push((x, y));
            }
        }
    }
    cells
}

/// The bubble of a tooltip, in a root as the shell's tooltip card makes it, painted into a buffer of its own: every pixel
/// outside the bubble's rounded corners is clear, as the card is laid over the desktop and the desktop must show through.
#[test]
fn a_tooltip_buffer_is_clear_outside_the_rounded_corners_of_its_bubble() {
    let _clock = crate::clock::install();
    for scale in [1.0_f64, 2.0] {
        let mut root = EmbedRoot::new(
            || {
                crate::desktop::desktop_scope(
                    rect().child(crate::desktop::tooltip_bubble("Notifications")),
                )
                .into_element()
            },
            (320.0, 96.0),
            scale,
            appearance(),
        );
        let mut pixels = Vec::new();
        settle(&mut root, &mut pixels);
        let (width, height) = root.pixel_size();
        let (width, height) = (width as usize, height as usize);
        let alpha = |x: usize, y: usize| pixels[(y * width + x) * 4 + 3];
        let (mut left, mut top, mut right, mut bottom) = (width, height, 0, 0);
        for y in 0..height {
            for x in 0..width {
                if alpha(x, y) != 0 {
                    left = left.min(x);
                    top = top.min(y);
                    right = right.max(x + 1);
                    bottom = bottom.max(y + 1);
                }
            }
        }
        assert!(
            right > left && bottom > top,
            "the bubble drew something at scale {scale}"
        );
        let cells = outside_the_corners((left, top, right, bottom), 12.0 * scale as f32);
        assert!(!cells.is_empty());
        let opaque: Vec<_> = cells
            .iter()
            .filter(|&&(x, y)| alpha(x, y) > 2)
            .map(|&(x, y)| {
                let at = (y * width + x) * 4;
                (x, y, pixels[at..at + 4].to_vec())
            })
            .collect();
        assert!(
            opaque.is_empty(),
            "at scale {scale} the bubble is {left},{top} to {right},{bottom}, and {} of {} pixels outside its rounded corners are not clear: {:?}",
            opaque.len(),
            cells.len(),
            &opaque[..opaque.len().min(6)]
        );
    }
}

/// A root laid over the desktop paints nothing but what its page draws: a page that draws nothing leaves a clear buffer, and
/// the window's own backdrop (black, behind a window's page) is not in it.
#[test]
fn an_embed_root_with_an_empty_page_is_clear() {
    let _clock = crate::clock::install();
    let mut root = EmbedRoot::new(|| rect().into_element(), (64.0, 32.0), 1.0, appearance());
    let mut pixels = Vec::new();
    settle(&mut root, &mut pixels);
    let painted = pixels
        .chunks(4)
        .filter(|pixel| pixel != &[0, 0, 0, 0])
        .count();
    assert_eq!(
        painted,
        0,
        "{painted} of {} pixels are not clear",
        pixels.len() / 4
    );
}

/// A root that shows an on-screen display card once `shown` is set, and until then the idle face: nothing, or `osd_idle`.
fn osd_root(warm: bool) -> (EmbedRoot, Shared<bool>) {
    use crate::desktop::{ChromeDraw, OsdReading, desktop_scope, osd_card, osd_idle};
    let shown = Shared::new(false);
    let reader = shown.clone();
    let root = EmbedRoot::new(
        move || {
            if reader.use_value() {
                desktop_scope(
                    osd_card(OsdReading::new(
                        "audio-volume-high-symbolic",
                        "Speakers",
                        0.8,
                        1.0,
                    ))
                    .draw(ChromeDraw::Host),
                )
                .into_element()
            } else if warm {
                desktop_scope(osd_idle()).into_element()
            } else {
                rect().into_element()
            }
        },
        (360.0, 100.0),
        1.0,
        appearance(),
    );
    (root, shown)
}

/// Ticks until the root is whole (its tree built and its pictures in it), for at most five seconds.
fn until_whole(root: &mut EmbedRoot) -> bool {
    let end = Instant::now() + Duration::from_secs(5);
    while Instant::now() < end {
        root.tick(now());
        if root.is_whole() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(4));
    }
    false
}

/// The frame of a root that is whole.
fn whole_frame(root: &mut EmbedRoot) -> Vec<u8> {
    assert!(until_whole(root), "the root becomes whole");
    let mut pixels = vec![0u8; root.pixel_buffer_len()];
    root.tick(now());
    root.render(&mut pixels);
    pixels
}

/// A root that says it is whole draws its picture: whatever the worker's speed, the first frame after `is_whole` is the frame with the
/// icon in it, the one a root whose icons were rasterised ahead draws.
#[test]
fn a_card_that_is_whole_has_its_icon_in_the_frame() {
    let (mut warm, warm_shown) = osd_root(true);
    assert!(until_whole(&mut warm), "the idle root's icons land");
    assert!(warm_shown.set(true));
    let expected = whole_frame(&mut warm);

    let (mut cold, shown) = osd_root(false);
    assert!(until_whole(&mut cold), "an idle root is whole");
    assert!(shown.set(true));
    let mut pixels = vec![0u8; cold.pixel_buffer_len()];
    let end = Instant::now() + Duration::from_secs(5);
    loop {
        cold.tick(now());
        if cold.is_whole() {
            break;
        }
        assert!(Instant::now() < end, "the card becomes whole");
        std::thread::sleep(Duration::from_millis(2));
    }
    cold.render(&mut pixels);
    assert_eq!(
        pixels, expected,
        "the frame of a card that says it is whole has the icon the warm card has"
    );
}

#[test]
fn a_card_whose_icons_were_rasterised_while_it_was_idle_is_whole_at_once() {
    let (mut root, shown) = osd_root(true);
    assert!(until_whole(&mut root), "the idle root's icons land");
    assert!(shown.set(true));
    root.tick(now());
    assert!(
        root.is_whole(),
        "the card's icon was in the cache before the card was built"
    );
}

/// A root showing a metric graph of the points up to `end`, a value the host writes.
fn graph_root() -> (EmbedRoot, Shared<f64>) {
    graph_root_of(true, true)
}

/// [`graph_root`], with the graph's width fixed or left to the room it is given (what the bar's sparkline and the popup's charts
/// have), and the popup's detailed form or the bar's plain one.
fn graph_root_of(fixed_width: bool, detailed: bool) -> (EmbedRoot, Shared<f64>) {
    use crate::desktop::{GraphSeries, metric_graph};
    let end = Shared::new(40_000.0);
    let reader = end.clone();
    let points: Rc<Vec<(f64, Option<f64>)>> = Rc::new(
        (0..60)
            .map(|second| {
                (
                    f64::from(second) * 1000.0,
                    Some(50.0 + 40.0 * (f64::from(second) / 4.0).sin()),
                )
            })
            .collect(),
    );
    let root = EmbedRoot::new(
        move || {
            let tokens = use_tokens();
            let graph = metric_graph([GraphSeries::new(points.clone()).filled()])
                .end(reader.use_value())
                // ui-lint: allow(a test graph of a fixed size)
                .height(40.0)
                .detailed(detailed);
            let graph = if fixed_width {
                // ui-lint: allow(a test graph of a fixed size)
                graph.width(200.0)
            } else {
                graph
            };
            rect().expanded().tw(&tokens, &[bg(Paint::Bg)]).child(graph)
        },
        (200.0, 40.0),
        1.0,
        appearance(),
    );
    (root, end)
}

/// The frame of the page `graph_root` draws its graph on, with no graph on it. It comes from a root of its own so that it holds the
/// page and nothing else however quickly the graph's worker lands its first picture; a frame of the graph's own root taken before
/// that picture lands holds the picture whenever the worker is quick.
fn graph_ground() -> Vec<u8> {
    let mut page = EmbedRoot::new(
        || {
            let tokens = use_tokens();
            rect()
                .expanded()
                .tw(&tokens, &[bg(Paint::Bg)])
                .into_element()
        },
        (200.0, 40.0),
        1.0,
        appearance(),
    );
    whole_frame(&mut page)
}

/// How many pixels of a frame differ from the page's ground, which is what the graph is drawn on.
fn inked(pixels: &[u8], ground: &[u8]) -> usize {
    pixels
        .as_chunks::<4>()
        .0
        .iter()
        .zip(ground.as_chunks::<4>().0)
        .filter(|(pixel, ground)| pixel != ground)
        .count()
}

/// A graph is a new picture at every reading. It is rasterised on a worker (the turn that gets a reading costs the plugin thread a
/// string and not the milliseconds of a rasteriser: a popup of sixteen was 183 ms), and the picture that was up stays up until the
/// new one lands, so the graph does not blink once a second: no frame after the first picture is an empty box.
#[test]
fn a_graph_keeps_its_last_picture_up_until_the_next_lands() {
    let ground = graph_ground();
    let (mut root, end) = graph_root();
    let mut pixels = vec![0u8; root.pixel_buffer_len()];
    assert!(until_whole(&mut root), "the picture lands");
    root.tick(now());
    root.render(&mut pixels);
    let first = inked(&pixels, &ground);
    assert!(first > 200, "the graph is drawn: {first} pixels differ");

    for step in 1..=5 {
        assert!(
            end.set(40_000.0 + f64::from(step) * 1000.0),
            "a new reading shifts the window"
        );
        let until = Instant::now() + Duration::from_secs(5);
        loop {
            root.tick(now());
            root.render(&mut pixels);
            assert!(
                inked(&pixels, &ground) > first / 2,
                "step {step}: the graph is never an empty box while the next picture is made"
            );
            if root.is_whole() {
                break;
            }
            assert!(Instant::now() < until, "the picture lands");
            std::thread::sleep(Duration::from_millis(2));
        }
    }
}

/// A graph's first picture is rasterised once, whatever the graph's form. A graph whose viewer was given no colour made the picture
/// again once its first layout had told the viewer the text colour it inherits (part of the picture's key, though the scene has no
/// `currentColor`): one picture made twice at start, on a worker each time.
#[test]
fn a_graphs_first_picture_is_rasterised_once() {
    for (fixed_width, detailed) in [(true, true), (true, false), (false, true), (false, false)] {
        let before = rasterizations_begun();
        let (mut root, _end) = graph_root_of(fixed_width, detailed);
        assert!(until_whole(&mut root), "the picture lands");
        // A late second raster would begin on one of the turns after the first picture: tick past them.
        root.settle(Duration::from_millis(400));
        assert_eq!(
            rasterizations_begun() - before,
            1,
            "one picture is made for one target (fixed width {fixed_width}, detailed {detailed})"
        );
    }
}

/// A picture whose source is a Shared choice of an SVG that draws and bytes that are not an SVG, kept through a failed raster.
fn svg_root(keep_previous: bool) -> (EmbedRoot, Shared<bool>) {
    const DRAWS: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="40" height="40" viewBox="0 0 40 40"><rect width="40" height="40" fill="#ff0000"/></svg>"##;
    let valid = Shared::new(true);
    let reader = valid.clone();
    let root = EmbedRoot::new(
        move || {
            let tokens = use_tokens();
            let text = if reader.use_value() {
                DRAWS
            } else {
                "this is not an svg"
            };
            rect().expanded().tw(&tokens, &[bg(Paint::Bg)]).child(
                SvgViewer::new((text.to_owned(), bytes::Bytes::from(text)))
                    .async_rasterization(true)
                    .show_loader(false)
                    .keep_previous(keep_previous)
                    // Given, so the picture is made once: a viewer without a colour makes it again when it has read the inherited one.
                    // ui-lint: allow(the raster's fixed fill colour, part of the picture's key)
                    .color(Color::BLACK)
                    .asset_age(AssetAge::zero())
                    // ui-lint: allow(a test fixture's box)
                    .width(Size::px(40.0))
                    // ui-lint: allow(a test fixture's box)
                    .height(Size::px(40.0)),
            )
        },
        (40.0, 40.0),
        1.0,
        appearance(),
    );
    (root, valid)
}

/// A picture that is kept goes on showing the last one when the next raster fails, as it does while the next is being made, and does
/// not show the error: a graph whose scene failed to raster once is not an error message in the popup.
#[test]
fn a_picture_that_is_kept_survives_a_failed_raster() {
    let (mut root, valid) = svg_root(true);
    let mut pixels = vec![0u8; root.pixel_buffer_len()];
    assert!(until_whole(&mut root), "the picture lands");
    root.tick(now());
    root.render(&mut pixels);
    let picture = pixels.clone();

    let before = rasterizations_begun();
    assert!(valid.set(false), "the source changes to one that fails");
    let end = Instant::now() + Duration::from_secs(5);
    while rasterizations_begun() == before && Instant::now() < end {
        root.tick(now());
        std::thread::sleep(Duration::from_millis(2));
    }
    assert_eq!(
        rasterizations_begun() - before,
        1,
        "the failing raster began"
    );
    // The worker fails fast; give it and the turns after it the time to land the error.
    root.settle(Duration::from_millis(600));
    root.tick(now());
    root.render(&mut pixels);
    assert_eq!(
        pixels, picture,
        "the last picture is still up after a raster failed"
    );
}

/// A picture that is not kept shows the error when its raster fails (the test above has an effect only if this is so).
#[test]
fn a_picture_that_is_not_kept_shows_the_error_of_a_failed_raster() {
    let (mut root, valid) = svg_root(false);
    let mut pixels = vec![0u8; root.pixel_buffer_len()];
    assert!(until_whole(&mut root), "the picture lands");
    root.tick(now());
    root.render(&mut pixels);
    let picture = pixels.clone();
    assert!(valid.set(false));
    root.settle(Duration::from_millis(800));
    root.tick(now());
    root.render(&mut pixels);
    assert_ne!(pixels, picture, "the picture is gone and the error is up");
}

// ---- An icon's effects, baked into its picture --------------------------------------------------------------------------

use freya_components::baked::{bakes_landed, set_live_only};

/// An icon of the shape most icons have: a rounded square with a clear margin round it, and a mark in it.
const FILE_ICON: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="56" height="56" viewBox="0 0 56 56"><defs><linearGradient id="g" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="#4f8cf7"/><stop offset="1" stop-color="#2556c7"/></linearGradient></defs><rect x="4" y="4" width="48" height="48" rx="11" fill="url(#g)"/><circle cx="28" cy="28" r="10" fill="#ffffff"/></svg>"##;

/// The icon as a file, written once for the run: an icon given by its path is read from it.
static FILE_ICON_PATH: std::sync::LazyLock<String> = std::sync::LazyLock::new(|| {
    let dir = std::env::temp_dir().join(format!("bingux-ui-file-icon-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("a directory for the icon");
    let path = dir.join("icon.svg");
    std::fs::write(&path, FILE_ICON).expect("the icon is written");
    path.to_string_lossy().into_owned()
});

fn file_icon() -> &'static str {
    &FILE_ICON_PATH
}

/// A 56 px icon from a file on a plain ground, with or without the effects the dock gives its icons: the shadow, the clear ring of a
/// badge cut out of its corner, and a grey part way to full.
fn file_icon_root(effects: bool, scheme: Scheme, scale: f64) -> EmbedRoot {
    icon_root(file_icon(), effects, scheme, scale)
}

/// [`file_icon_root`] for the icon called `name`.
fn icon_root(name: &'static str, effects: bool, scheme: Scheme, scale: f64) -> EmbedRoot {
    EmbedRoot::new(
        move || {
            let tokens = use_tokens();
            let mut icon = crate::app_icon::app_icon(name, IconSize::App).edge(56.0);
            if effects {
                icon = icon
                    .silhouette_shadow(crate::desktop::ICON_SHADOW)
                    .cut_outs(vec![CutOut {
                        x: 34.0,
                        y: -6.0,
                        width: 28.0,
                        height: 28.0,
                        radius: 14.0,
                        strength: 1.0,
                    }])
                    .desaturate(0.6);
            }
            rect()
                .expanded()
                .tw(&tokens, &[bg(Paint::Bg), p(S4)])
                .child(icon)
                .into_element()
        },
        (88.0, 88.0),
        scale,
        Appearance {
            scheme,
            ..appearance()
        },
    )
}

/// The frame of `root` once every picture in it is in, however long a loaded machine takes to make them. Every frame is drawn into
/// the one buffer, which is what [`EmbedRoot::render`] keeps its damage against.
fn frame_when_whole(root: &mut EmbedRoot) -> Vec<u8> {
    let mut pixels = vec![0u8; root.pixel_buffer_len()];
    let end = Instant::now() + Duration::from_secs(120);
    loop {
        root.tick(Instant::now());
        root.render(&mut pixels);
        if root.is_whole() || Instant::now() >= end {
            break;
        }
        std::thread::sleep(Duration::from_millis(4));
    }
    assert!(root.is_whole(), "the root becomes whole");
    // The turns after the last picture landed draw it.
    for _ in 0..20 {
        std::thread::sleep(Duration::from_millis(16));
        root.tick(Instant::now());
        root.render(&mut pixels);
    }
    pixels
}

/// The largest difference in any channel between two frames, and how many pixels differ by more than `by` in some channel.
fn difference(a: &[u8], b: &[u8], by: u8) -> (u8, usize) {
    assert_eq!(a.len(), b.len(), "the frames are the same size");
    let (mut worst, mut differing) = (0, 0);
    for (x, y) in a.chunks(4).zip(b.chunks(4)) {
        let most = x
            .iter()
            .zip(y)
            .map(|(p, q)| p.abs_diff(*q))
            .max()
            .unwrap_or(0);
        worst = worst.max(most);
        if most > by {
            differing += 1;
        }
    }
    (worst, differing)
}

/// The box, as `(left, top, right, bottom)` in device pixels, of the pixels that are not the ground (the frame's first pixel).
fn ink(frame: &[u8], width: usize) -> Option<(usize, usize, usize, usize)> {
    let ground = &frame[..4];
    let mut found: Option<(usize, usize, usize, usize)> = None;
    for (index, pixel) in frame.chunks(4).enumerate() {
        if pixel.iter().zip(ground).any(|(p, q)| p.abs_diff(*q) > 2) {
            let (x, y) = (index % width, index / width);
            found = Some(match found {
                None => (x, y, x + 1, y + 1),
                Some((x0, y0, x1, y1)) => (x0.min(x), y0.min(y), x1.max(x + 1), y1.max(y + 1)),
            });
        }
    }
    found
}

/// Writes the frames as PPM files in a folder of the temporary directory, to look at when two of them differ; returns the folder.
fn dump_frames(scheme: Scheme, scale: f64, width: usize, frames: [(&str, &[u8]); 3]) -> String {
    let dir = std::env::temp_dir().join(format!("bingux-ui-baked-frames-{scheme:?}-{scale}x"));
    std::fs::create_dir_all(&dir).expect("a folder for the frames");
    for (name, frame) in frames {
        let mut file = format!("P6\n{width} {}\n255\n", frame.len() / 4 / width).into_bytes();
        for pixel in frame.chunks(4) {
            file.extend_from_slice(&pixel[..3]);
        }
        std::fs::write(dir.join(format!("{name}.ppm")), file).expect("a frame is written");
    }
    dir.display().to_string()
}

/// Draws the effects live on this thread's windows until dropped.
struct LiveOnly;

impl LiveOnly {
    fn on() -> Self {
        set_live_only(true);
        Self
    }
}

impl Drop for LiveOnly {
    fn drop(&mut self) {
        set_live_only(false);
    }
}

/// An icon from a file has its effects drawn into its picture once, on a worker, and the picture is what each frame draws. It is
/// the live effect, to within a level or two of rounding in the shadow's blur: the baked and the live frame are compared over the
/// whole icon and the room round it, at 1x and 2x in both schemes, and the effects are seen to be in the frame at all.
#[test]
fn an_icon_with_its_effects_baked_into_its_picture_is_the_live_effect_drawn_once() {
    // The lookup of the icon is cached before the roots mount, so none of them is drawn as a slot still looking it up.
    crate::app_icon::resolve(file_icon(), 112);
    for scheme in [Scheme::PreferDark, Scheme::PreferLight] {
        for scale in [1.0, 2.0] {
            let landed = bakes_landed();
            let live = {
                let _live = LiveOnly::on();
                frame_when_whole(&mut file_icon_root(true, scheme, scale))
            };
            assert_eq!(
                bakes_landed(),
                landed,
                "{scheme:?} x{scale}: the live frame has no baked picture in it"
            );
            let baked = frame_when_whole(&mut file_icon_root(true, scheme, scale));
            assert!(
                bakes_landed() > landed,
                "{scheme:?} x{scale}: the effects were baked into a picture"
            );
            let plain = frame_when_whole(&mut file_icon_root(false, scheme, scale));

            let (worst, differing) = difference(&live, &baked, 2);
            let width = (88.0 * scale) as usize;
            // Evaluated only when an assertion below fails: it writes the frames out to be looked at.
            let seen = || {
                format!(
                    "ink live {:?}, baked {:?}, plain {:?}; frames in {}",
                    ink(&live, width),
                    ink(&baked, width),
                    ink(&plain, width),
                    dump_frames(
                        scheme,
                        scale,
                        width,
                        [("live", &live), ("baked", &baked), ("plain", &plain)]
                    ),
                )
            };
            assert!(
                worst <= 6,
                "{scheme:?} x{scale}: the baked frame is within 6 levels of the live one, and is up to {worst} from it \
                 ({differing} pixels are more than 2 from it); {}",
                seen()
            );
            let (_, shown) = difference(&plain, &baked, 10);
            assert!(
                shown > 300,
                "{scheme:?} x{scale}: the effects show in the baked frame: {shown} pixels are more than 10 levels from the plain icon's; {}",
                seen()
            );
        }
    }
}

/// The icon's file as the `file://` URI a Steam game's cached icon is named by.
static FILE_ICON_URI: std::sync::LazyLock<String> =
    std::sync::LazyLock::new(|| crate::platform::apps::file_uri(std::path::Path::new(file_icon())));

/// An icon named by a `file://` URI draws the file (`AppIcon.qml` takes such a source as a file): its frame is the one the file's
/// path gives, at 1x and 2x in both schemes, and not the generic tile an unknown name is drawn as.
#[test]
fn an_icon_named_by_a_file_uri_draws_the_file_its_path_names() {
    let uri: &'static str = &FILE_ICON_URI;
    assert!(uri.starts_with("file:///"), "{uri}");
    crate::app_icon::resolve(file_icon(), 112);
    crate::app_icon::resolve(uri, 112);
    crate::app_icon::resolve("no-such-icon-for-the-uri-test", 112);
    for scheme in [Scheme::PreferDark, Scheme::PreferLight] {
        for scale in [1.0, 2.0] {
            let by_path = frame_when_whole(&mut icon_root(file_icon(), false, scheme, scale));
            let by_uri = frame_when_whole(&mut icon_root(uri, false, scheme, scale));
            let generic = frame_when_whole(&mut icon_root(
                "no-such-icon-for-the-uri-test",
                false,
                scheme,
                scale,
            ));
            let (worst, _) = difference(&by_path, &by_uri, 0);
            assert_eq!(
                worst, 0,
                "{scheme:?} x{scale}: the URI draws what the path draws"
            );
            let (_, apart) = difference(&by_uri, &generic, 10);
            assert!(
                apart > 300,
                "{scheme:?} x{scale}: the URI draws the file and not the generic tile: {apart} pixels are apart"
            );
        }
    }
}

/// The tile of an icon the theme has not got is drawn from one picture of the tile and its glyph when it has effects, so they are
/// baked into it like a file icon's and not drawn live in every frame: a bake lands, the shadow and the cut-out show in the frame,
/// and the frame stays within a few levels of the live one (the picture's tile and glyph are anti-aliased by another rasteriser).
#[test]
fn the_tile_of_an_icon_the_theme_has_not_got_has_its_effects_baked_into_its_picture() {
    const NAME: &str = "no-such-icon-for-the-baked-tile";
    crate::app_icon::resolve(NAME, 112);
    for scheme in [Scheme::PreferDark, Scheme::PreferLight] {
        for scale in [1.0, 2.0] {
            let landed = bakes_landed();
            let live = {
                let _live = LiveOnly::on();
                frame_when_whole(&mut icon_root(NAME, true, scheme, scale))
            };
            assert_eq!(
                bakes_landed(),
                landed,
                "{scheme:?} x{scale}: the live frame has no baked picture in it"
            );
            let baked = frame_when_whole(&mut icon_root(NAME, true, scheme, scale));
            assert!(
                bakes_landed() > landed,
                "{scheme:?} x{scale}: the effects of the generic tile were baked into a picture"
            );
            let plain = frame_when_whole(&mut icon_root(NAME, false, scheme, scale));
            let (worst, differing) = difference(&live, &baked, 8);
            assert!(
                worst <= 40 && differing < 400,
                "{scheme:?} x{scale}: the baked tile is the live one to within the rasterisers' edges: up to {worst} levels from it, \
                 {differing} pixels more than 8 from it"
            );
            let (_, shown) = difference(&plain, &baked, 10);
            assert!(
                shown > 300,
                "{scheme:?} x{scale}: the effects show in the baked frame: {shown} pixels are more than 10 levels from the plain tile's"
            );
        }
    }
}

/// A plugin that measures text in its own turn (a list that cuts each path to the room it has) does it outside any root. It measures
/// with the engine its roots draw with, which the warm-up has made ready, and remembers the widths: with the system's own collection,
/// cold, and nothing remembered, each turn that rebuilt the list measured every string again (45 ms of a search turn). The style is
/// one whose size does not depend on the window's size class, as the search list's captions are: such a size needs no root to read.
#[test]
fn text_measured_outside_a_root_uses_the_roots_engine_and_is_remembered() {
    let _root = EmbedRoot::new(|| rect().into_element(), (10.0, 10.0), 1.0, appearance());
    let text = "/home/user/a path no other test has measured 0123456789";
    assert!(!crate::controls::path_label::remembered(text, DESK_CAPTION));
    let width = crate::controls::text_width(text, DESK_CAPTION);
    assert!(width > 100.0, "the text has a width: {width}");
    assert!(
        crate::controls::path_label::remembered(text, DESK_CAPTION),
        "the width is remembered, so the next turn that measures it costs a lookup"
    );
}

/// A dialog the way a plugin's card makes it: two switch rows, Deny and Allow, in the root of an embedded card.
mod dialog_keys {
    use super::*;
    use crate::desktop::{desk_dialog, desk_dialog_switch_row, desktop_scope};

    fn card() -> EmbedRoot {
        EmbedRoot::new(
            || {
                desktop_scope(
                    desk_dialog("Allow shortcuts for Recorder", "Body")
                        .switch_rows([
                            desk_dialog_switch_row(
                                "Start recording",
                                "CTRL+F9",
                                true,
                                |_: bool| {},
                            ),
                            desk_dialog_switch_row(
                                "Stop recording",
                                "CTRL+F10",
                                true,
                                |_: bool| {},
                            ),
                        ])
                        .secondary("Deny", |()| {})
                        .primary("Allow", |()| {}),
                )
                .into_element()
            },
            (520.0, 420.0),
            1.0,
            appearance(),
        )
    }

    /// One press of `keysym` the way a compositor delivers it: with `shift` the Shift key's own event comes first and the key
    /// carries the modifier. Without it the key carries none, which is how a host that heard no Shift event (the compositor
    /// sends a node no modifier state, and a chord from a virtual keyboard has no Shift key event) hands over Shift+Tab.
    fn press(root: &mut EmbedRoot, pixels: &mut Vec<u8>, keysym: &str, shift: bool) {
        let held = Modifiers {
            shift,
            ..Modifiers::default()
        };
        if shift {
            root.key(&KeyEvent::down("Shift_L", "").with_modifiers(held));
        }
        root.key(&KeyEvent::down(keysym, "").with_modifiers(held));
        root.key(&KeyEvent::up(keysym).with_modifiers(held));
        if shift {
            root.key(&KeyEvent::up("Shift_L"));
        }
        settle(root, pixels);
    }

    fn focused(root: &EmbedRoot) -> String {
        root.core.focused_label()
    }

    /// Shift+Tab from Allow over Deny and the two switches, then off the first control to Allow again.
    fn walk_back(shift_event: bool) {
        let mut root = card();
        let mut pixels = Vec::new();
        settle(&mut root, &mut pixels);
        assert_eq!(
            focused(&root),
            "Allow",
            "the primary button has the keyboard when the card opens"
        );
        let mut seen = vec![focused(&root)];
        for _ in 0..4 {
            press(&mut root, &mut pixels, "ISO_Left_Tab", shift_event);
            seen.push(focused(&root));
        }
        assert_eq!(seen[0], "Allow", "the card opens on Allow: {seen:?}");
        assert_eq!(
            seen[1], "Deny",
            "Shift+Tab goes one control back from Allow: {seen:?}"
        );
        assert!(
            seen[2] != seen[3]
                && ![&"Allow".to_owned(), &"Deny".to_owned()].contains(&&seen[2])
                && ![&"Allow".to_owned(), &"Deny".to_owned()].contains(&&seen[3]),
            "the next two presses land on the two switches, one each: {seen:?}"
        );
        assert_eq!(
            seen[4], "Allow",
            "Shift+Tab off the first control wraps to the last: {seen:?}"
        );
    }

    #[test]
    fn shift_tab_walks_the_controls_of_a_card_backwards_and_wraps_at_the_first() {
        let _clock = crate::clock::install();
        walk_back(true);
    }

    #[test]
    fn shift_tab_moves_back_when_the_host_heard_no_shift_key() {
        let _clock = crate::clock::install();
        walk_back(false);
    }

    /// A host with another surface to give the keyboard to hears the wrap: Tab off the last control of a trap, Shift+Tab off its
    /// first (`EmbedRoot::take_focus_left`), and nothing on the presses between.
    #[test]
    fn a_trap_that_sends_the_focus_round_reports_the_wrap_to_the_host() {
        let mut root = card();
        let mut pixels = Vec::new();
        settle(&mut root, &mut pixels);
        let mut forward = Vec::new();
        for _ in 0..4 {
            press(&mut root, &mut pixels, "Tab", false);
            forward.push(root.take_focus_left());
        }
        assert_eq!(
            forward.iter().filter(|wrap| **wrap == Some(true)).count(),
            1,
            "one Tab of a lap goes past the last control: {forward:?}"
        );
        let mut back = Vec::new();
        for _ in 0..4 {
            press(&mut root, &mut pixels, "ISO_Left_Tab", true);
            back.push(root.take_focus_left());
        }
        assert_eq!(
            back.iter().filter(|wrap| **wrap == Some(false)).count(),
            1,
            "one Shift+Tab of a lap goes past the first: {back:?}"
        );
    }

    #[test]
    fn tab_and_shift_tab_are_each_others_undo_and_tab_wraps_at_the_last() {
        let _clock = crate::clock::install();
        let mut root = card();
        let mut pixels = Vec::new();
        settle(&mut root, &mut pixels);
        let mut forward = vec![focused(&root)];
        for _ in 0..4 {
            press(&mut root, &mut pixels, "Tab", false);
            forward.push(focused(&root));
        }
        assert_eq!(
            forward[0], forward[4],
            "Tab wraps after a lap of the four controls: {forward:?}"
        );
        let mut back = vec![focused(&root)];
        for _ in 0..4 {
            press(&mut root, &mut pixels, "ISO_Left_Tab", true);
            back.push(focused(&root));
        }
        let mut reversed = forward.clone();
        reversed.reverse();
        assert_eq!(
            back, reversed,
            "a lap back visits the controls in the order a lap forward did, reversed"
        );
    }
}

/// A plain row of two controls with no trap reports the wrap too: Freya's own wrap.
#[test]
fn tab_past_the_last_of_two_plain_controls_reports_the_wrap() {
    use crate::desktop::{desk_icon_button, desktop_scope};
    let mut root = EmbedRoot::new(
        || {
            desktop_scope(
                rect()
                    .horizontal()
                    .child(desk_icon_button("document-open-symbolic", "Open", |()| {}))
                    .child(desk_icon_button("edit-copy-symbolic", "Copy", |()| {})),
            )
            .into_element()
        },
        (200.0, 80.0),
        1.0,
        appearance(),
    );
    let mut pixels = Vec::new();
    settle(&mut root, &mut pixels);
    let mut seen = Vec::new();
    for _ in 0..5 {
        root.key(&KeyEvent::down("Tab", ""));
        root.key(&KeyEvent::up("Tab"));
        settle(&mut root, &mut pixels);
        seen.push(root.take_focus_left());
    }
    assert!(
        seen.contains(&Some(true)),
        "five Tabs over two controls go past the last at least once: {seen:?}"
    );
}
