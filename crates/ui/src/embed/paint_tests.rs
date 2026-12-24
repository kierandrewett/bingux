//! A frame repaints what changed over the last picture, and the picture is the one a repaint of everything gives.
//!
//! A root made by a test paints every frame twice, in parts and whole, and fails when the two differ
//! ([`EmbedRoot::set_paint_check`]), so each test here is a scripted sequence the check is run along: what the pointer, the
//! wheel, the keys, a motion, a new scale or scheme or size do to a page that has what a shell surface has (rows that light under
//! the pointer, a scrolling list, a text field, a bar that slides, shadows, borders, opacity, an overlay over the page). What a
//! test asserts besides is that a frame did repaint a part, so the check is not passing for lack of anything to compare.

use std::time::{Duration, Instant};

use freya::prelude::Rect;
use freya::prelude::*;

use super::*;
use crate::group::Group;
use crate::rows::row;
use crate::style::*;
use crate::surface::use_tokens;
use crate::theme::Tokens;
use freya_core::paint_record::{PaintBox, PaintDamage, PaintRecord};

const FRAME: Duration = Duration::from_millis(16);

/// The page: a clock, rows, a bar that follows a level, a scrolling list, a text field, and a card with a shadow, a border and
/// half its opacity over a corner of them that moves with `lift`.
#[derive(Clone)]
struct Page {
    clock: Shared<u32>,
    level: Shared<i64>,
    lift: Shared<bool>,
    /// The width of the bar, in pixels, each time the page drew it.
    widths: Shared<Vec<u32>>,
}

impl PartialEq for Page {
    fn eq(&self, other: &Self) -> bool {
        self.clock.get() == other.clock.get()
            && self.level.get() == other.level.get()
            && self.lift.get() == other.lift.get()
    }
}

impl Component for Page {
    fn render(&self) -> impl IntoElement {
        let tokens = use_tokens();
        let clock = self.clock.use_value();
        let level = self.level.use_value();
        let lift = self.lift.use_value();
        let width = crate::motion::use_tween(level as f32, 180) * 2.0;
        let mut drawn = self.widths.get();
        drawn.push(width.round() as u32);
        self.widths.set(drawn);
        let text = use_state(String::new);
        let card = rect()
            // ui-lint: allow(a test card of a fixed size, to give the page a box with a shadow)
            .width(Size::px(120.0))
            // ui-lint: allow(a test card of a fixed size, to give the page a box with a shadow)
            .height(Size::px(60.0))
            .tw(&tokens, &[bg(Paint::Accent), rounded(Radius::Control)])
            .opacity(0.5)
            // ui-lint: allow(a test card's shadow: the box under test draws one)
            .shadow(
                Shadow::new()
                    .y(6.0)
                    .blur(12.0)
                    // ui-lint: allow(a test card's shadow: the box under test draws one)
                    .color(Paint::Outline.color(&tokens)),
            )
            // ui-lint: allow(a test card's outer border: the box under test draws one)
            .border(
                Border::new()
                    // ui-lint: allow(a test card's outer border: the box under test draws one)
                    .width(3.0)
                    .fill(Paint::Outline.color(&tokens))
                    .alignment(BorderAlignment::Outer),
            )
            .position(
                Position::new_absolute()
                    .top(if lift { 10.0 } else { 150.0 })
                    .left(if lift { 200.0 } else { 90.0 }),
            )
            .layer(Layer::Overlay);
        rect()
            .expanded()
            .tw(&tokens, &[bg(Paint::Bg), p(S4), gap(S2)])
            .child(label().text(format!("{:02}:{:02}", clock / 60, clock % 60)))
            .child(Group::new(None::<String>).rows((0..4).map(|index| {
                row(format!("Row {index}"))
                    .navigates()
                    .on_press(|_| {})
                    .into_element()
            })))
            .child(
                rect()
                    .width(Size::px(width))
                    // ui-lint: allow(a test bar whose width follows an animation)
                    .height(Size::px(6.0))
                    .tw(&tokens, &[bg(Paint::Accent)]),
            )
            // ui-lint: allow(a test list of a fixed height that scrolls)
            .child(ScrollView::new().height(Size::px(70.0)).children(
                (0..30).map(|index| label().text(format!("Line {index}")).into_element()),
            ))
            .child(Input::new(text).width(Size::fill()))
            .child(card)
    }
}

/// A root of [`Page`] and the host's buffer for it.
struct Rig {
    root: EmbedRoot,
    pixels: Vec<u8>,
    clock: Shared<u32>,
    level: Shared<i64>,
    lift: Shared<bool>,
    widths: Shared<Vec<u32>>,
    /// What made the first frame after the last change paint what it did.
    report: String,
}

const SIZE: (f32, f32) = (360.0, 440.0);

impl Rig {
    fn new(scale: f64) -> Self {
        let (clock, level, lift) = (Shared::new(0), Shared::new(10), Shared::new(false));
        let widths = Shared::new(Vec::new());
        let page = Page {
            clock: clock.clone(),
            level: level.clone(),
            lift: lift.clone(),
            widths: widths.clone(),
        };
        let mut rig = Self {
            root: EmbedRoot::new(
                move || crate::desktop::desktop_scope(page.clone()).into_element(),
                SIZE,
                scale,
                Appearance::default(),
            ),
            pixels: Vec::new(),
            clock,
            level,
            lift,
            widths,
            report: String::new(),
        };
        rig.settle();
        rig
    }

    /// One turn and one frame.
    fn frame(&mut self) -> Damage {
        self.pixels.resize(self.root.pixel_buffer_len(), 0);
        self.root.tick(Instant::now());
        self.root.render(&mut self.pixels)
    }

    /// Frames until three in a row have nothing to show; how many had something. Every one of them was compared with a
    /// whole paint by the root.
    fn settle(&mut self) -> usize {
        let mut shown = 0;
        let mut quiet = 0;
        for _ in 0..120 {
            if self.frame().is_empty() {
                quiet += 1;
                if quiet == 3 {
                    break;
                }
            } else {
                quiet = 0;
                shown += 1;
            }
            std::thread::sleep(FRAME);
        }
        shown
    }

    /// The area the last frame repainted, as a share of the frame; 1 when it was all of it.
    fn repainted(&self) -> f64 {
        let (width, height) = self.root.pixel_size();
        let whole = f64::from(width) * f64::from(height);
        match self.root.last_repaint() {
            None => 1.0,
            Some(parts) => {
                parts
                    .iter()
                    .map(|[left, top, right, bottom]| f64::from((right - left) * (bottom - top)))
                    .sum::<f64>()
                    / whole
            }
        }
    }

    /// Settles after `act` and returns the least a frame repainted, as a share of the frame.
    fn after(&mut self, act: impl FnOnce(&mut Self)) -> f64 {
        act(self);
        self.report.clear();
        let mut least = 1.0_f64;
        let mut quiet = 0;
        for _ in 0..120 {
            if self.frame().is_empty() {
                quiet += 1;
                if quiet == 3 {
                    break;
                }
            } else {
                quiet = 0;
                if self.report.is_empty() {
                    self.report = format!(
                        "first frame after the change: {:?}\n{}",
                        self.root.last_repaint(),
                        self.root.last_repaint_report()
                    );
                }
                least = least.min(self.repainted());
            }
            std::thread::sleep(FRAME);
        }
        least
    }
}

#[test]
fn a_frame_repaints_a_part_of_the_picture_and_not_the_page_when_a_row_lights_under_the_pointer() {
    let mut rig = Rig::new(1.0);
    let mut least = 1.0_f64;
    let mut report = String::new();
    for y in (20..SIZE.1 as i32).step_by(10) {
        let share = rig.after(|rig| rig.root.pointer_move(120.0, y as f32));
        if share < least || report.is_empty() {
            least = least.min(share);
            report = format!("at y={y}: {}", rig.report);
        }
    }
    assert!(
        least < 0.25,
        "a hover repainted {least:.2} of the frame at the least\n{report}"
    );
}

#[test]
fn a_clock_that_ticks_repaints_the_clock() {
    let mut rig = Rig::new(1.0);
    for second in 1..6 {
        let shown = rig.after(|rig| {
            rig.clock.set(second * 61);
        });
        assert!(
            shown < 0.2,
            "a new time repainted {shown:.2} of the frame\n{}",
            rig.report
        );
    }
}

/// What a motion is, as a thing to assert whatever the machine's pace: an animation steps once for each frame, and a frame takes
/// as long as it takes, so how many steps a motion has is not asserted. What is: the bar ends at its target, every width it was
/// drawn at lies between where it was and where it went and the widths go one way, and the frames that showed them were
/// compared with a whole paint (by the root).
#[test]
fn a_bar_that_slides_is_painted_over_each_step_of_its_motion() {
    let mut rig = Rig::new(1.0);
    let mut from = 20_u32;
    for level in [80_i64, 20, 100, 0, 55] {
        let to = level as u32 * 2;
        rig.widths.set(Vec::new());
        rig.level.set(level);
        let mut shown = 0;
        let until = Instant::now() + Duration::from_secs(10);
        while rig.widths.get().last() != Some(&to) {
            assert!(
                Instant::now() < until,
                "the bar did not reach {to} in ten seconds: {:?}",
                rig.widths.get()
            );
            if !rig.frame().is_empty() {
                shown += 1;
            }
            std::thread::sleep(FRAME);
        }
        shown += rig.settle();
        assert!(shown >= 1, "the slide to {to} showed no frame");
        let widths = rig.widths.get();
        let (low, high) = (from.min(to), from.max(to));
        assert!(
            widths.iter().all(|width| (low..=high).contains(width)),
            "a slide from {from} to {to} drew widths outside them: {widths:?}"
        );
        let one_way = if to >= from {
            widths.windows(2).all(|pair| pair[0] <= pair[1])
        } else {
            widths.windows(2).all(|pair| pair[0] >= pair[1])
        };
        assert!(
            one_way,
            "a slide from {from} to {to} went both ways: {widths:?}"
        );
        from = to;
    }
}

#[test]
fn a_card_that_moves_over_the_page_leaves_nothing_where_it_was() {
    let mut rig = Rig::new(1.0);
    for lifted in [true, false, true, true, false] {
        rig.after(|rig| {
            rig.lift.set(lifted);
        });
    }
}

#[test]
fn a_wheel_over_a_list_that_scrolls_repaints_the_list() {
    let mut rig = Rig::new(1.0);
    let mut least = 1.0_f64;
    for step in 0..6 {
        let dy = if step < 4 { -1.0 } else { 1.0 };
        least = least.min(rig.after(|rig| {
            rig.root.pointer_move(120.0, 250.0);
            rig.root.scroll(
                120.0,
                250.0,
                0.0,
                dy,
                ScrollUnit::Notches,
                ScrollPhase::None,
            );
        }));
    }
    assert!(
        least < 0.5,
        "a wheel repainted {least:.2} of the frame\n{}",
        rig.report
    );
}

#[test]
fn text_typed_into_a_field_and_deleted_again_repaints_the_field() {
    let mut rig = Rig::new(1.0);
    rig.after(|rig| {
        rig.root.pointer_down(60.0, 400.0, PointerButton::Left);
        rig.root.pointer_up(60.0, 400.0, PointerButton::Left);
    });
    assert!(
        rig.root.wants_keyboard(),
        "the click at (60, 400) reached the text field"
    );
    let mut least = 1.0_f64;
    for letter in ["h", "e", "l", "l", "o"] {
        least = least.min(rig.after(|rig| {
            rig.root.key(&KeyEvent::down(letter, letter));
            rig.root.key(&KeyEvent::up(letter));
        }));
    }
    for _ in 0..3 {
        rig.after(|rig| {
            rig.root.key(&KeyEvent::down("BackSpace", ""));
            rig.root.key(&KeyEvent::up("BackSpace"));
        });
    }
    assert!(
        least < 0.5,
        "a letter repainted {least:.2} of the frame\n{}",
        rig.report
    );
}

#[test]
fn a_new_scale_a_new_size_and_a_new_scheme_are_followed_by_frames_that_repaint_a_part() {
    let mut rig = Rig::new(1.0);
    // The pointer is somewhere else each time: one that has not moved is no hover.
    for (step, scale) in [2.0, 1.25, 1.0].into_iter().enumerate() {
        rig.after(|rig| rig.root.set_scale(scale));
        let y = 120.0 + 56.0 * step as f32;
        let hover = rig.after(|rig| rig.root.pointer_move(100.0, y));
        assert!(
            hover < 0.5,
            "at {scale}x a hover repainted {hover:.2} of the frame\n{}",
            rig.report
        );
    }
    rig.after(|rig| rig.root.resize((300.0, 280.0)));
    rig.after(|rig| rig.root.pointer_move(100.0, 70.0));
    rig.after(|rig| rig.root.resize(SIZE));
    for scheme in [Scheme::PreferLight, Scheme::PreferDark] {
        rig.after(|rig| {
            rig.root.set_appearance(Appearance {
                scheme,
                ..Appearance::default()
            });
        });
        rig.after(|rig| rig.root.pointer_move(100.0, 40.0));
    }
}

#[test]
fn a_scripted_sequence_of_everything_at_once_stays_identical_to_a_whole_paint() {
    let mut rig = Rig::new(1.0);
    for round in 0..4_u32 {
        rig.clock.set(round * 77);
        rig.level.set(i64::from(round) * 30);
        rig.lift.set(round % 2 == 0);
        for (x, y) in [
            (40.0, 40.0),
            (150.0, 90.0),
            (220.0, 140.0),
            (300.0, 250.0),
            (10.0, 290.0),
        ] {
            rig.root.pointer_move(x, y);
            rig.frame();
            std::thread::sleep(FRAME);
        }
        rig.root.scroll(
            150.0,
            250.0,
            0.0,
            -1.0,
            ScrollUnit::Notches,
            ScrollPhase::None,
        );
        rig.settle();
    }
    rig.root.leave();
    rig.settle();
}

/// A node whose picture changed and that a repaint of a part leaves as it was is seen by the check: the comparison is not
/// one that can only pass.
#[test]
fn the_check_sees_a_repaint_that_missed_a_node() {
    let mut rig = Rig::new(1.0);
    rig.root.pointer_move(120.0, 120.0);
    // Let the hover reach the tree, and do not paint it.
    for _ in 0..3 {
        rig.root.tick(Instant::now());
        std::thread::sleep(FRAME);
    }
    assert!(
        rig.root.core.a_skipped_paint_is_seen(&rig.pixels),
        "the picture of a tree with a lit row is not the picture of one with none"
    );
}

#[test]
fn a_frame_with_nothing_new_to_show_paints_nothing_and_a_host_that_lost_its_picture_gets_all_of_it()
{
    let mut rig = Rig::new(1.0);
    assert!(rig.frame().is_empty());
    let held = rig.pixels.clone();
    rig.root.invalidate();
    rig.pixels.fill(0);
    let damage = rig.frame();
    assert_eq!(rig.pixels, held, "a new buffer is given the whole picture");
    let (width, height) = rig.root.pixel_size();
    assert_eq!(damage.rects(), &[[0, 0, width, height]]);
}

// ----- scenes of their own: what the page above does not have

/// What a frame repainted: its boxes, or `None` when it painted all of the tree.
type Repainted = Option<Vec<PaintBox>>;

/// A root of one component and the host's buffer for it, for the scenes below.
struct Bench {
    root: EmbedRoot,
    pixels: Vec<u8>,
}

impl Bench {
    fn new(page: impl Component + Clone + 'static, size: (f32, f32), scale: f64) -> Self {
        let mut bench = Self {
            root: EmbedRoot::new(
                move || crate::desktop::desktop_scope(page.clone()).into_element(),
                size,
                scale,
                Appearance::default(),
            ),
            pixels: Vec::new(),
        };
        bench.run();
        bench
    }

    /// One turn and one frame.
    fn frame(&mut self) -> Damage {
        self.pixels.resize(self.root.pixel_buffer_len(), 0);
        self.root.tick(Instant::now());
        self.root.render(&mut self.pixels)
    }

    /// Frames until three in a row have nothing to show, for at most ten seconds: what each frame that showed something
    /// repainted. The root compared each with a whole paint.
    fn run(&mut self) -> Vec<Repainted> {
        let until = Instant::now() + Duration::from_secs(10);
        let (mut seen, mut quiet) = (Vec::new(), 0);
        while quiet < 3 {
            assert!(
                Instant::now() < until,
                "the root went on painting for ten seconds: {} frames",
                seen.len()
            );
            if self.frame().is_empty() {
                quiet += 1;
            } else {
                quiet = 0;
                seen.push(self.root.last_repaint().map(<[PaintBox]>::to_vec));
            }
            std::thread::sleep(FRAME);
        }
        seen
    }
}

/// A box of a scene: at `at` and of `size`, in logical pixels, painted `paint`.
fn block(tokens: &Tokens, at: (f32, f32), size: (f32, f32), paint: Paint) -> Rect {
    rect()
        // ui-lint: allow(a scene's box of a fixed size and place)
        .width(Size::px(size.0))
        // ui-lint: allow(a scene's box of a fixed size and place)
        .height(Size::px(size.1))
        .position(Position::new_absolute().top(at.1).left(at.0))
        .tw(tokens, &[bg(paint)])
}

/// Four boxes laid over each other, that come in another order and go.
#[derive(Clone)]
struct Stack {
    order: Shared<u8>,
}

impl PartialEq for Stack {
    fn eq(&self, other: &Self) -> bool {
        self.order.get() == other.order.get()
    }
}

impl Component for Stack {
    fn render(&self) -> impl IntoElement {
        let tokens = use_tokens();
        let order = self.order.use_value();
        let cards = [
            (0_u8, Paint::Accent),
            (1, Paint::Control),
            (2, Paint::Raised),
            (3, Paint::Popover),
        ];
        let shown: Vec<(u8, Paint)> = match order {
            0 | 4 => cards.to_vec(),
            1 => cards.iter().rev().copied().collect(),
            2 => vec![cards[0], cards[2], cards[3]],
            _ => vec![cards[0], cards[3], cards[2]],
        };
        rect()
            .expanded()
            .tw(&tokens, &[bg(Paint::Bg)])
            .children(shown.into_iter().map(|(id, paint)| {
                let at = 20.0 + 25.0 * f32::from(id);
                block(&tokens, (at, at), (60.0, 60.0), paint)
                    .key(id)
                    .into_element()
            }))
    }
}

/// Twelve small boxes apart from each other, each lit or not by a bit of `lit`, and one square block (when `edge` is not 0) at the
/// bottom left that changes colour with `flip`.
#[derive(Clone)]
struct Cells {
    lit: Shared<u16>,
    flip: Shared<bool>,
    edge: f32,
}

impl PartialEq for Cells {
    fn eq(&self, other: &Self) -> bool {
        self.lit.get() == other.lit.get()
            && self.flip.get() == other.flip.get()
            && self.edge == other.edge
    }
}

impl Component for Cells {
    fn render(&self) -> impl IntoElement {
        let tokens = use_tokens();
        let lit = self.lit.use_value();
        let flip = self.flip.use_value();
        let mut children: Vec<Element> = (0..12_u16)
            .map(|index| {
                let (column, row) = (f32::from(index % 4), f32::from(index / 4));
                let paint = if (lit >> index) & 1 == 1 {
                    Paint::Accent
                } else {
                    Paint::Control
                };
                block(
                    &tokens,
                    (20.0 + 60.0 * column, 20.0 + 60.0 * row),
                    (30.0, 30.0),
                    paint,
                )
                .into_element()
            })
            .collect();
        if self.edge > 0.0 {
            let paint = if flip { Paint::Popover } else { Paint::Raised };
            children.push(
                block(
                    &tokens,
                    (0.0, SIZE.1 - self.edge),
                    (self.edge, self.edge),
                    paint,
                )
                .into_element(),
            );
        }
        rect()
            .expanded()
            .tw(&tokens, &[bg(Paint::Bg)])
            .children(children)
    }
}

/// A glass card over a bar, and a turned, a scaled and an edge faded box, each changed by a value of its own.
#[derive(Clone)]
struct Effects {
    under: Shared<u8>,
    turn: Shared<u8>,
    grow: Shared<u8>,
    fade: Shared<u8>,
}

impl PartialEq for Effects {
    fn eq(&self, other: &Self) -> bool {
        self.under.get() == other.under.get()
            && self.turn.get() == other.turn.get()
            && self.grow.get() == other.grow.get()
            && self.fade.get() == other.fade.get()
    }
}

impl Component for Effects {
    fn render(&self) -> impl IntoElement {
        let tokens = use_tokens();
        let (under, turn) = (self.under.use_value(), self.turn.use_value());
        let (grow, fade) = (self.grow.use_value(), self.fade.use_value());
        let bar = if under % 2 == 0 {
            Paint::Accent
        } else {
            Paint::Raised
        };
        let strength = f32::from(fade % 3) / 2.0;
        rect()
            .expanded()
            .tw(&tokens, &[bg(Paint::Bg)])
            .child(block(&tokens, (10.0, 10.0), (200.0, 30.0), bar))
            .child(block(&tokens, (110.0, 20.0), (160.0, 50.0), Paint::Frosted).backdrop_blur(BLUR))
            .child(
                block(&tokens, (20.0, 140.0), (80.0, 50.0), Paint::Control)
                    .rotate(f32::from(turn) * 15.0),
            )
            .child(
                block(&tokens, (140.0, 140.0), (60.0, 40.0), Paint::Popover)
                    .scale(1.0 + f32::from(grow) * 0.2),
            )
            .child(
                block(&tokens, (240.0, 140.0), (100.0, 80.0), Paint::Card)
                    .edge_fade(Some(EdgeFade {
                        top: 20.0,
                        top_strength: strength,
                        bottom: 20.0,
                        bottom_strength: strength,
                    }))
                    .children(
                        (0..6).map(|line| label().text(format!("Line {line}")).into_element()),
                    ),
            )
    }
}

/// The radius of the glass card's blur, in logical pixels: its reach is three times that.
// ui-lint: allow(the blur radius of a test scene's glass card)
const BLUR: f32 = 8.0;

#[test]
fn a_glass_card_over_a_part_that_changes_is_painted_with_it_whole() {
    let under = Shared::new(0_u8);
    let effects = Effects {
        under: under.clone(),
        turn: Shared::new(0),
        grow: Shared::new(0),
        fade: Shared::new(0),
    };
    let mut bench = Bench::new(effects, SIZE, 1.0);
    for value in 1..5 {
        under.set(value);
        let seen = bench.run();
        // The card is at (110, 20) and 160 by 50: what it draws from reaches three radii beyond that.
        let reach = [110 - 24, 20 - 24, 270 + 24, 70 + 24];
        let Some(Some(boxes)) = seen.first() else {
            panic!("a new colour under the glass repainted all of the tree, or nothing: {seen:?}");
        };
        assert!(
            boxes.iter().any(|part| {
                part[0] <= reach[0]
                    && part[1] <= reach[1].max(0)
                    && part[2] >= reach[2]
                    && part[3] >= reach[3]
            }),
            "the glass card's reach {reach:?} is not inside one box of {boxes:?}"
        );
    }
}

#[test]
fn a_turned_box_is_painted_whole_when_it_changes_and_the_others_in_parts() {
    let (under, turn) = (Shared::new(0_u8), Shared::new(0_u8));
    let effects = Effects {
        under: under.clone(),
        turn: turn.clone(),
        grow: Shared::new(0),
        fade: Shared::new(0),
    };
    let mut bench = Bench::new(effects, SIZE, 1.0);
    for value in 1..4 {
        turn.set(value);
        let seen = bench.run();
        assert_eq!(
            seen.first(),
            Some(&None),
            "a box that turned is drawn through no bound: all of the tree is painted"
        );
        under.set(value);
        let seen = bench.run();
        assert!(
            matches!(seen.first(), Some(Some(_))),
            "a change beside a turned box repainted all of the tree: {seen:?}"
        );
    }
}

#[test]
fn a_scaled_box_and_an_edge_fade_are_painted_where_they_change() {
    let (grow, fade) = (Shared::new(0_u8), Shared::new(0_u8));
    let effects = Effects {
        under: Shared::new(0),
        turn: Shared::new(0),
        grow: grow.clone(),
        fade: fade.clone(),
    };
    let mut bench = Bench::new(effects, SIZE, 1.0);
    for value in 1..5 {
        grow.set(value);
        let seen = bench.run();
        assert!(
            matches!(seen.first(), Some(Some(_))),
            "a box that grew repainted all of the tree, or nothing: {seen:?}"
        );
        fade.set(value);
        let seen = bench.run();
        assert!(
            matches!(seen.first(), Some(Some(_))),
            "an edge fade that changed repainted all of the tree, or nothing: {seen:?}"
        );
    }
    // The same at another scale, where each box is rounded outwards to whole pixels.
    let effects = Effects {
        under: Shared::new(0),
        turn: Shared::new(0),
        grow: grow.clone(),
        fade: fade.clone(),
    };
    let mut bench = Bench::new(effects, SIZE, 1.25);
    for value in 5..8 {
        grow.set(value);
        bench.run();
        fade.set(value);
        bench.run();
    }
}

#[test]
fn siblings_that_change_places_or_go_are_painted_where_they_were_and_where_they_are() {
    let order = Shared::new(0_u8);
    let mut bench = Bench::new(
        Stack {
            order: order.clone(),
        },
        SIZE,
        1.0,
    );
    for step in [1, 0, 2, 3, 4, 1] {
        order.set(step);
        let seen = bench.run();
        let Some(Some(boxes)) = seen.first() else {
            panic!(
                "a change of order (step {step}) repainted all of the tree, or nothing: {seen:?}"
            );
        };
        assert!(
            boxes.iter().all(|part| part[2] <= 170 && part[3] <= 170),
            "a change of order (step {step}) repainted outside the cards: {boxes:?}"
        );
    }
}

#[test]
fn eight_separate_changes_are_eight_boxes_and_nine_are_the_one_box_that_holds_them() {
    let lit = Shared::new(0_u16);
    let mut bench = Bench::new(
        Cells {
            lit: lit.clone(),
            flip: Shared::new(false),
            edge: 0.0,
        },
        SIZE,
        1.0,
    );
    for (mask, boxes) in [(0x007_u16, 3), (0x0f8, 8), (0x107, 1)] {
        lit.set(mask);
        let seen = bench.run();
        let Some(Some(parts)) = seen.first() else {
            panic!("the cells {mask:#x} repainted all of the tree, or nothing: {seen:?}");
        };
        assert_eq!(parts.len(), boxes, "the cells {mask:#x}: {parts:?}");
    }
}

#[test]
fn a_change_that_covers_a_quarter_of_the_frame_is_painted_whole() {
    for (edge, whole) in [(150.0, false), (200.0, true)] {
        let flip = Shared::new(false);
        let mut bench = Bench::new(
            Cells {
                lit: Shared::new(0),
                flip: flip.clone(),
                edge,
            },
            SIZE,
            1.0,
        );
        flip.set(true);
        let seen = bench.run();
        assert_eq!(
            seen.first().map(Option::is_none),
            Some(whole),
            "a block of {edge} by {edge} in a frame of {SIZE:?}: {seen:?}"
        );
    }
}

#[test]
fn boxes_are_cut_to_the_frame_merged_when_they_touch_and_at_most_eight() {
    let frame = [0, 0, 1000, 1000];
    let merge = |boxes: &[PaintBox]| PaintRecord::merge(boxes, &[], &frame);
    assert_eq!(
        merge(&[[0, 0, 50, 10], [50, 0, 100, 10], [-20, -20, 5, 5]]),
        PaintDamage::Boxes(vec![[0, 0, 100, 10]]),
        "touching boxes are one, and one that leaves the frame is cut to it"
    );
    let apart = |count: i32| -> Vec<PaintBox> {
        (0..count)
            .map(|index| [index * 100, 0, index * 100 + 20, 20])
            .collect()
    };
    let PaintDamage::Boxes(eight) = merge(&apart(8)) else {
        panic!("eight small boxes cover far less than a quarter");
    };
    assert_eq!(eight.len(), 8);
    assert_eq!(
        merge(&apart(9)),
        PaintDamage::Boxes(vec![[0, 0, 820, 20]]),
        "nine boxes are the one that holds them"
    );
}

#[test]
fn the_whole_frame_is_painted_from_a_quarter_of_it() {
    let frame = [0, 0, 100, 100];
    let merge = |boxes: &[PaintBox]| PaintRecord::merge(boxes, &[], &frame);
    assert_eq!(merge(&[[0, 0, 100, 25]]), PaintDamage::Whole);
    assert_eq!(
        merge(&[[0, 0, 100, 24]]),
        PaintDamage::Boxes(vec![[0, 0, 100, 24]])
    );
    assert_eq!(
        merge(&[[0, 0, 50, 25], [60, 0, 100, 35]]),
        PaintDamage::Whole,
        "two boxes that are apart add up"
    );
}

#[test]
fn the_reach_of_a_blur_is_taken_in_by_the_box_that_holds_two_touching_boxes() {
    let frame = [0, 0, 1000, 1000];
    // An L: neither arm meets the reach of the blur, the box that holds both does.
    let (top, left) = ([0, 0, 100, 10], [0, 0, 10, 100]);
    let blur = [50, 50, 150, 150];
    assert_eq!(
        PaintRecord::merge(&[top, left], &[blur], &frame),
        PaintDamage::Boxes(vec![[0, 0, 150, 150]])
    );
    // A reach that no box of the damage meets is left alone.
    assert_eq!(
        PaintRecord::merge(&[top], &[blur], &frame),
        PaintDamage::Boxes(vec![top])
    );
    // Nine boxes are merged into the one that holds them, and that one meets a reach that none of them did.
    let apart: Vec<PaintBox> = (0..9)
        .map(|index| [index * 100, 0, index * 100 + 20, 20])
        .collect();
    assert_eq!(
        PaintRecord::merge(&apart, &[[430, 10, 490, 60]], &frame),
        PaintDamage::Boxes(vec![[0, 0, 820, 60]])
    );
}

/// A view's picture that a new frame of its producer changes, with nothing in its tree changed or with something beside it that
/// changed too: the frame is painted over the picture the host holds. A repaint of only what the tree changed would leave the view
/// as it was.
#[derive(Clone)]
struct Viewer {
    source: std::sync::Arc<crate::frame_view::PatternSource>,
    clock: Shared<u32>,
}

impl PartialEq for Viewer {
    fn eq(&self, other: &Self) -> bool {
        std::sync::Arc::ptr_eq(&self.source, &other.source) && self.clock.get() == other.clock.get()
    }
}

impl Component for Viewer {
    fn render(&self) -> impl IntoElement {
        let tokens = use_tokens();
        let clock = self.clock.use_value();
        rect()
            .expanded()
            .tw(&tokens, &[bg(Paint::Bg)])
            .child(label().text(format!("{clock}")))
            .child(
                rect()
                    // ui-lint: allow(a test view of a fixed size)
                    .width(Size::px(200.0))
                    // ui-lint: allow(a test view of a fixed size)
                    .height(Size::px(120.0))
                    .child(crate::frame_view::frame_view(
                        self.source.clone(),
                        "Pattern",
                    )),
            )
    }
}

#[test]
fn a_view_that_shows_a_new_picture_while_its_tree_has_not_changed_is_painted_again() {
    let source = crate::frame_view::PatternSource::stepped(200, 120);
    let clock = Shared::new(0_u32);
    let mut bench = Bench::new(
        Viewer {
            source: source.clone(),
            clock: clock.clone(),
        },
        (360.0, 200.0),
        1.0,
    );
    let view = |bench: &Bench| {
        let stride = 360 * 4;
        (40..160)
            .flat_map(|row| bench.pixels[row * stride..row * stride + 200 * 4].to_vec())
            .collect::<Vec<u8>>()
    };
    for round in 1..7_u32 {
        let before = view(&bench);
        source.step();
        // Every other frame of the view has the clock beside it change as well.
        if round % 2 == 0 {
            clock.set(round);
        }
        // The producer's wake reaches the root with the next turn, and the frame after it shows the picture.
        for _ in 0..40 {
            bench.frame();
            if view(&bench) != before {
                break;
            }
            std::thread::sleep(FRAME);
        }
        bench.run();
        assert_ne!(
            view(&bench),
            before,
            "round {round}: a new frame of the view was not shown"
        );
    }
}

/// A root of [`Page`] that paints a large picture one band at a time (a slice with nothing left in it), and the state its page
/// reads.
fn sliced_page(size: (f32, f32)) -> (EmbedRoot, Shared<u32>, Shared<bool>) {
    let (clock, level, lift) = (Shared::new(0), Shared::new(10), Shared::new(false));
    let page = Page {
        clock: clock.clone(),
        level,
        lift: lift.clone(),
        widths: Shared::new(Vec::new()),
    };
    let mut root = EmbedRoot::new(
        move || crate::desktop::desktop_scope(page.clone()).into_element(),
        size,
        1.0,
        Appearance::default(),
    );
    root.set_paint_slice(Some(Duration::ZERO));
    (root, clock, lift)
}

#[test]
fn a_large_picture_is_painted_in_bands_over_several_frames_and_shown_when_all_of_it_is_painted() {
    let (mut root, clock, lift) = sliced_page(SIZE);
    let mut pixels = vec![0; root.pixel_buffer_len()];
    let mut unfinished = 0;
    let mut shown = None;
    for frame in 0..60 {
        root.tick(Instant::now());
        let damage = root.render(&mut pixels);
        if !damage.is_empty() {
            shown = Some(frame);
            break;
        }
        assert!(
            root.painting(),
            "frame {frame}: nothing was shown and no paint is under way"
        );
        assert!(
            root.next_frame_due().is_some(),
            "a paint under way asks for the next frame at once"
        );
        unfinished += 1;
        match unfinished {
            // The tree changes while the picture is part painted, over a band that is painted and one that is not.
            2 => {
                clock.set(7);
                lift.set(true);
            }
            // The host loses the buffer: the paint starts over.
            4 => root.invalidate(),
            _ => {}
        }
        std::thread::sleep(FRAME);
    }
    assert!(
        unfinished >= 3,
        "a picture of four bands takes more than one frame: {unfinished} frames showed nothing"
    );
    assert!(shown.is_some(), "the picture was never shown whole");
    assert!(
        !root.painting(),
        "nothing is left to paint once it is shown"
    );
    // The root compared the picture with a whole paint of the tree when it was complete (see the module's docs), and it goes on
    // like any other root: a change afterwards repaints a part.
    let mut quiet = 0;
    for _ in 0..120 {
        root.tick(Instant::now());
        if root.render(&mut pixels).is_empty() {
            quiet += 1;
            if quiet == 3 {
                break;
            }
        } else {
            quiet = 0;
        }
        std::thread::sleep(FRAME);
    }
    assert_eq!(quiet, 3, "the page settled");
}

#[test]
fn a_small_picture_is_painted_at_once_whatever_the_slice() {
    let (mut root, ..) = sliced_page((100.0, 100.0));
    let mut pixels = vec![0; root.pixel_buffer_len()];
    root.tick(Instant::now());
    assert!(
        !root.render(&mut pixels).is_empty(),
        "a picture under the size that is worth cutting up is shown by its first frame"
    );
    assert!(!root.painting());
}

#[test]
fn a_picture_whose_tree_changes_in_every_frame_is_still_finished() {
    // The clock is at the top of the page, in the first band that is painted: every frame repaints it before it goes on.
    let (mut root, clock, _) = sliced_page(SIZE);
    let mut pixels = vec![0; root.pixel_buffer_len()];
    let mut shown = None;
    for frame in 0..80_u32 {
        clock.set(frame + 1);
        root.tick(Instant::now());
        if !root.render(&mut pixels).is_empty() {
            shown = Some(frame);
            break;
        }
        std::thread::sleep(FRAME);
    }
    assert!(
        shown.is_some(),
        "a picture whose first band changes on every frame was never shown"
    );
    assert!(
        !root.painting(),
        "nothing is left to paint once it is shown"
    );
}

#[test]
fn a_view_whose_picture_changes_while_the_picture_is_painted_in_bands_is_painted_again() {
    let source = crate::frame_view::PatternSource::stepped(200, 120);
    let viewer = Viewer {
        source: source.clone(),
        clock: Shared::new(0),
    };
    let mut root = EmbedRoot::new(
        move || crate::desktop::desktop_scope(viewer.clone()).into_element(),
        (360.0, 200.0),
        1.0,
        Appearance::default(),
    );
    root.set_paint_slice(Some(Duration::ZERO));
    let mut pixels = vec![0; root.pixel_buffer_len()];
    let mut shown = false;
    for frame in 0..80 {
        root.tick(Instant::now());
        if !root.render(&mut pixels).is_empty() {
            shown = true;
            break;
        }
        // The view has a new picture that its tree does not show, between two bands. The root compares the finished picture with
        // a whole paint of the tree and panics in a test when they differ.
        if frame == 0 {
            source.step();
        }
        std::thread::sleep(FRAME);
    }
    assert!(shown, "the picture was never shown whole");
}
