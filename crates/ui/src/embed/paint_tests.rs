//! A frame repaints what changed over the last picture, and the picture is the one a repaint of everything gives.
//!
//! A root made by a test paints every frame twice, in parts and whole, and fails when the two differ
//! ([`EmbedRoot::set_paint_check`]), so each test here is a scripted sequence the check is run along: what the pointer, the
//! wheel, the keys, a motion, a new scale or scheme or size do to a page that has what a shell surface has (rows that light under
//! the pointer, a scrolling list, a text field, a bar that slides, shadows, borders, opacity, an overlay over the page). What a
//! test asserts besides is that a frame did repaint a part, so the check is not passing for lack of anything to compare.

use std::time::{Duration, Instant};

use freya::prelude::*;

use super::*;
use crate::group::Group;
use crate::rows::row;
use crate::style::*;
use crate::surface::use_tokens;

const FRAME: Duration = Duration::from_millis(16);

/// The page: a clock, rows, a bar that follows a level, a scrolling list, a text field, and a card with a shadow, a border and
/// half its opacity over a corner of them that moves with `lift`.
#[derive(Clone)]
struct Page {
    clock: Shared<u32>,
    level: Shared<i64>,
    lift: Shared<bool>,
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
    /// What made the first frame after the last change paint what it did.
    report: String,
}

const SIZE: (f32, f32) = (360.0, 440.0);

impl Rig {
    fn new(scale: f64) -> Self {
        let (clock, level, lift) = (Shared::new(0), Shared::new(10), Shared::new(false));
        let page = Page {
            clock: clock.clone(),
            level: level.clone(),
            lift: lift.clone(),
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

#[test]
fn a_bar_that_slides_is_painted_over_each_step_of_its_motion() {
    let mut rig = Rig::new(1.0);
    let mut steps = 0;
    for level in [80, 20, 100, 0, 55] {
        rig.level.set(level);
        rig.root.tick(Instant::now());
        for _ in 0..60 {
            if rig.frame().is_empty() {
                if rig.root.next_frame_due().is_none() {
                    break;
                }
            } else {
                steps += 1;
            }
            std::thread::sleep(FRAME);
        }
    }
    assert!(steps >= 10, "the bar took {steps} steps over five readings");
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
