//! Tooltips, frame by frame, with the pointer resting on real icon buttons.
//!
//! Each test steps the headless app one 16 ms frame at a time and looks at what
//! that frame draws: the bubble's text, where it is and how opaque. A bubble
//! that is centred on its control, at the same distance from it, in every
//! frame cannot have jumped.

use std::time::Duration;

use freya::prelude::*;

use crate::controls::icon_button;
use crate::icons::Icon;
use crate::nav::{Location, ModalKind, RouteTable};
use crate::shell::overlays::{OverlayHost, Overlays};
use crate::snapshot::Snapshot;
use crate::style::*;
use crate::theme::provide_tokens;
use crate::window::WindowHost;

const WINDOW: (f32, f32) = (800.0, 600.0);
const FRAME: Duration = Duration::from_millis(16);
/// Longer than a one-line tip, so it wraps inside the widest bubble.
const LONG: &str = "Turns the sound off for every app and every device until you turn it back on, alerts and the volume tone too";

/// An icon button whose tooltip is `off` until it is pressed, `on` after.
#[derive(PartialEq, Clone)]
struct Toggle {
    at: (f32, f32),
    off: &'static str,
    on: &'static str,
    /// Pressing it takes its button away, as a mode switch swaps a footer.
    vanishes: bool,
    /// A sibling button before it, which the press takes away too, as the mini
    /// player takes the Queue button away before its own.
    queue: bool,
}

impl Toggle {
    fn new(at: (f32, f32), off: &'static str, on: &'static str) -> Self {
        Self {
            at,
            off,
            on,
            vanishes: false,
            queue: false,
        }
    }

    fn vanishing(mut self) -> Self {
        self.vanishes = true;
        self
    }

    fn with_queue(mut self) -> Self {
        self.queue = true;
        self
    }

    /// The point in the middle of the button.
    fn middle(&self) -> (f32, f32) {
        let half = Dim::Control.px_in(SizeClass::Regular) / 2.0;
        (self.at.0 + half, self.at.1 + half)
    }

    fn top(&self) -> f32 {
        self.at.1
    }

    fn bottom(&self) -> f32 {
        self.at.1 + Dim::Control.px_in(SizeClass::Regular)
    }

    fn centre_x(&self) -> f32 {
        self.middle().0
    }
}

impl Component for Toggle {
    fn render(&self) -> impl IntoElement {
        let mut flipped = use_state(|| false);
        let gone = self.vanishes && flipped();
        let queue = self.queue && !flipped();
        rect()
            .position(Position::new_absolute().left(self.at.0).top(self.at.1))
            .tw_layout(&[flex_row()])
            .maybe_child(queue.then(|| {
                icon_button(Icon::ViewListOrdered, |_: ()| {})
                    .tooltip("Queue")
                    .size(Dim::Control)
            }))
            .maybe_child((!gone).then(|| {
                icon_button(Icon::ViewReveal, move |_: ()| flipped.toggle())
                    .tooltip(if flipped() { self.on } else { self.off })
                    .size(Dim::Control)
            }))
    }
}

/// The window: some toggles, and a menu that opens on the "m" key.
#[derive(PartialEq, Clone)]
struct Page {
    toggles: Vec<Toggle>,
}

impl Component for Page {
    fn render(&self) -> impl IntoElement {
        let overlays = try_consume_context::<Overlays>();
        // The "s" key stands for a notch of the wheel: the window's scroll
        // signal, which every scroll view sets when its content moves.
        let activity = scroll_activity();
        // The "c" key opens and closes a choice list or popover, which is a modal of the
        // window's navigation as a `Panel` makes it.
        let mut choice = use_state(|| false);
        // The "h" key takes the toggles away, as a footer swap does.
        let mut hidden = use_state(|| false);
        let mut page =
            rect()
                .expanded()
                .on_global_key_down(move |event: Event<KeyboardEventData>| {
                    if let Key::Character(key) = &event.key
                        && key == "c"
                    {
                        choice.toggle();
                    }
                    if let Key::Character(key) = &event.key
                        && key == "h"
                    {
                        hidden.toggle();
                    }
                    if let (Some(overlays), Key::Character(key)) = (overlays, &event.key)
                        && key == "m"
                    {
                        overlays
                            .show_menu((40.0, 40.0), vec![crate::shell::menu_item("Open", |_| {})]);
                    }
                    if let (Some(activity), Key::Character(key)) = (activity, &event.key)
                        && key == "s"
                    {
                        activity.pulse();
                    }
                });
        let toggles: &[Toggle] = if hidden() { &[] } else { &self.toggles };
        for toggle in toggles {
            page = page.child(Element::from(toggle.clone()));
        }
        page.child(Element::from(ChoiceStandIn { open: choice() }))
    }
}

/// What a choice list or popover is to the window's stack while it is open.
#[derive(PartialEq)]
struct ChoiceStandIn {
    open: bool,
}

impl Component for ChoiceStandIn {
    fn render(&self) -> impl IntoElement {
        crate::nav::router::use_modal(self.open, ModalKind::Choice, "", |()| {});
        rect()
    }
}

/// The window host needs the tokens above it, as an app's root component gives.
#[derive(PartialEq, Clone)]
struct Root {
    page: Page,
}

impl Component for Root {
    fn render(&self) -> impl IntoElement {
        let _tokens = provide_tokens();
        let table = std::sync::Arc::new(RouteTable::new("tips").index("Tips", |_| rect().into()));
        crate::nav::provide_router(table, &Location::new("tips"));
        WindowHost::new(OverlayHost::new(self.page.clone()))
    }
}

fn app(toggles: Vec<Toggle>) -> Snapshot {
    let root = Root {
        page: Page { toggles },
    };
    Snapshot::new(move || root.clone().into_element(), WINDOW)
}

/// One bubble in one frame: the box of the bubble itself, which is what has to stay
/// centred on its control and inside the window, and the box of its text, which lies
/// inside it and is as wide as the longest line of the text.
#[derive(Clone, Debug)]
struct Seen {
    text: String,
    area: Area,
    label: Area,
    opacity: f32,
}

impl Seen {
    fn centre_x(&self) -> f32 {
        self.area.min_x() + self.area.width() / 2.0
    }
}

/// The visible bubbles in this frame. A label's bubble is the smallest box
/// around it that has an opacity of its own: the bubble's fade, or for the
/// hidden copy that measures new text, the zero that hides it. A bubble that
/// has not begun to fade in has an opacity of zero and does not count either.
fn bubbles(shot: &mut Snapshot, texts: &[&str]) -> Vec<Seen> {
    let found = shot.runner().find_many(|node, element| {
        let label = Label::try_downcast(element)?;
        texts
            .iter()
            .any(|text| label.text == *text)
            .then(|| (label.text.to_string(), node.layout().area))
    });
    found
        .into_iter()
        .filter_map(|(text, label)| {
            let centre = Area::center(&label);
            let around = shot.runner().find_many(|node, element| {
                let own = element.effect()?.opacity?;
                let boxed = node.layout().area;
                boxed.contains(centre).then(|| (boxed, own))
            });
            let (area, opacity) = around.into_iter().min_by(|a, b| {
                (a.0.width() * a.0.height()).total_cmp(&(b.0.width() * b.0.height()))
            })?;
            (opacity > 0.0).then_some(Seen {
                text,
                area,
                label,
                opacity,
            })
        })
        .collect()
}

/// A pointer move that stops at the frame its own events drew, as [`press_at`].
fn move_to(shot: &mut Snapshot, x: f32, y: f32) {
    shot.runner().move_cursor((x as f64, y as f64));
}

fn frame(shot: &mut Snapshot) {
    shot.runner().poll_n(FRAME, 1);
}

/// Steps until a bubble is fully opaque, and returns it.
fn until_shown(shot: &mut Snapshot, texts: &[&str]) -> Seen {
    for _ in 0..120 {
        frame(shot);
        if let Some(seen) = bubbles(shot, texts)
            .into_iter()
            .find(|seen| seen.opacity > 0.99)
        {
            return seen;
        }
    }
    panic!("no tooltip showed for {texts:?}");
}

/// Steps `frames` frames, returning each frame's bubbles.
fn watch(shot: &mut Snapshot, texts: &[&str], frames: usize) -> Vec<Vec<Seen>> {
    (0..frames)
        .map(|_| {
            frame(shot);
            bubbles(shot, texts)
        })
        .collect()
}

/// A click that stops at the frame its own events drew. `Snapshot::click` goes
/// on to one more update, which would run the layout events of that frame and
/// hide it: the frame that a label change draws first is the one that jumps.
fn press_at(shot: &mut Snapshot, x: f32, y: f32) {
    shot.runner().click_cursor((x as f64, y as f64));
}

/// Like [`watch`], but the first sample is the frame the last input already
/// drew, before any step: a press that changes the label draws its first frame
/// of new text there.
fn watch_from_now(shot: &mut Snapshot, texts: &[&str], frames: usize) -> Vec<Vec<Seen>> {
    let mut all = vec![bubbles(shot, texts)];
    all.extend(watch(shot, texts, frames - 1));
    all
}

/// One line per frame, for `cargo test -- --nocapture`.
fn trace(name: &str, frames: &[Vec<Seen>]) {
    for (index, seen) in frames.iter().enumerate() {
        let line: Vec<String> = seen
            .iter()
            .map(|seen| {
                format!(
                    "{:?} x {:.2}..{:.2} y {:.2}..{:.2} opacity {:.2}",
                    seen.text,
                    seen.area.min_x(),
                    seen.area.max_x(),
                    seen.area.min_y(),
                    seen.area.max_y(),
                    seen.opacity
                )
            })
            .collect();
        eprintln!(
            "{name} frame {index:2}: {}",
            if line.is_empty() {
                "-".into()
            } else {
                line.join(" | ")
            }
        );
    }
}

#[test]
fn a_new_label_never_moves_the_bubble_off_its_control() {
    let toggle = Toggle::new((300.0, 200.0), "Play", "Pause");
    let mut shot = app(vec![toggle.clone()]);
    shot.settle(Duration::from_millis(300));
    let (x, y) = toggle.middle();
    shot.hover(x, y);
    let before = until_shown(&mut shot, &["Play", "Pause"]);
    assert_eq!(before.text, "Play");
    assert!(
        (before.centre_x() - toggle.centre_x()).abs() <= 0.51,
        "the bubble opens centred on its control: {:?}",
        before.area
    );
    let steady_top = before.area.min_y();
    assert!(
        steady_top > toggle.bottom(),
        "the bubble opens below its control"
    );

    // Press: the label changes under the resting pointer. Press again to go
    // back. Every frame of both changes is checked.
    let mut texts_seen = Vec::new();
    let mut after_width = None;
    for press in 0..2 {
        press_at(&mut shot, x, y);
        let frames = watch_from_now(&mut shot, &["Play", "Pause"], 24);
        trace(&format!("press {press}"), &frames);
        let mut last_centre = None;
        for (index, seen) in frames.iter().enumerate() {
            let [seen] = seen.as_slice() else {
                panic!(
                    "press {press}, frame {index}: {} bubbles, not one: {seen:?}",
                    seen.len()
                );
            };
            assert!(
                (seen.centre_x() - toggle.centre_x()).abs() <= 0.51,
                "press {press}, frame {index}: {:?} is {:.2} px off the control's middle",
                seen.text,
                seen.centre_x() - toggle.centre_x()
            );
            assert!(
                (seen.area.min_y() - steady_top).abs() <= 0.01,
                "press {press}, frame {index}: {:?} moved to y {} from {steady_top}",
                seen.text,
                seen.area.min_y()
            );
            assert!(
                seen.opacity > 0.99,
                "press {press}, frame {index}: faded to {}",
                seen.opacity
            );
            if let Some(last) = last_centre {
                assert!((seen.centre_x() - last as f32).abs() <= 0.51);
            }
            last_centre = Some(seen.centre_x());
            if texts_seen.last() != Some(&seen.text) {
                texts_seen.push(seen.text.clone());
            }
            if seen.text == "Pause" {
                after_width = Some(seen.area.width());
            }
        }
    }
    assert_eq!(
        texts_seen,
        ["Play", "Pause", "Play"],
        "each press changes the text once, with no flicker between old and new"
    );
    let after = after_width.expect("the Pause bubble was drawn");
    assert!(
        (after - before.area.width()).abs() >= 3.0,
        "the two labels must differ in width for this test to mean anything"
    );
}

#[test]
fn moving_to_a_neighbouring_control_opens_its_tip_at_once_and_never_shows_two() {
    let first = Toggle::new((300.0, 200.0), "Alpha", "Alpha");
    let second = Toggle::new((344.0, 200.0), "Beta", "Beta");
    let mut shot = app(vec![first.clone(), second.clone()]);
    shot.settle(Duration::from_millis(300));
    let (x, y) = first.middle();
    shot.hover(x, y);
    let up = until_shown(&mut shot, &["Alpha", "Beta"]);
    assert_eq!(up.text, "Alpha");

    let (x, y) = second.middle();
    move_to(&mut shot, x, y);
    // Within a dozen frames (about 190 ms, well under the 500 ms wait) the
    // second tip is up, and no frame draws both.
    let frames = watch_from_now(&mut shot, &["Alpha", "Beta"], 12);
    trace("neighbour", &frames);
    for (index, seen) in frames.iter().enumerate() {
        assert!(seen.len() <= 1, "frame {index} draws two tips: {seen:?}");
    }
    let opened = frames
        .iter()
        .position(|seen| seen.iter().any(|seen| seen.text == "Beta"))
        .expect("the neighbour's tip opens at once");
    assert!(opened <= 6, "the second tip took {opened} frames");
    // The first stays until the second is drawn and goes in that same frame:
    // no frame between them draws nothing.
    for (index, seen) in frames[..opened].iter().enumerate() {
        assert!(
            seen.len() == 1 && seen[0].text == "Alpha" && seen[0].opacity > 0.99,
            "frame {index}, before the second tip is drawn: {seen:?}"
        );
    }
    assert!(
        frames[opened][0].opacity > 0.99,
        "the second tip shows in full at once"
    );
    let beta = until_shown(&mut shot, &["Alpha", "Beta"]);
    assert_eq!(beta.text, "Beta");
    assert!((beta.centre_x() - second.centre_x()).abs() <= 0.51);
}

#[test]
fn the_wait_comes_back_once_the_pointer_has_been_away() {
    let first = Toggle::new((300.0, 200.0), "Alpha", "Alpha");
    let second = Toggle::new((344.0, 200.0), "Beta", "Beta");
    let mut shot = app(vec![first.clone(), second.clone()]);
    shot.settle(Duration::from_millis(300));
    let (x, y) = first.middle();
    shot.hover(x, y);
    until_shown(&mut shot, &["Alpha", "Beta"]);

    // Off the controls for longer than the grace time.
    shot.hover(600.0, 500.0);
    shot.settle(Duration::from_millis(500));
    assert!(
        bubbles(&mut shot, &["Alpha", "Beta"]).is_empty(),
        "the tip goes when the pointer leaves"
    );

    // Back on a control: nothing for the first 300 ms, then the tip.
    let (x, y) = second.middle();
    shot.hover(x, y);
    let early = watch(&mut shot, &["Alpha", "Beta"], 18);
    assert!(
        early.iter().all(Vec::is_empty),
        "a tip opened before the 500 ms rest: {:?}",
        early.iter().find(|seen| !seen.is_empty())
    );
    assert_eq!(until_shown(&mut shot, &["Alpha", "Beta"]).text, "Beta");
}

#[test]
fn a_long_label_wraps_inside_the_widest_bubble_and_flips_once_at_the_edge() {
    // A control near the bottom: a one-line tip fits below it, a wrapped one
    // does not, so it goes above. Going back to the short label keeps it above.
    let toggle = Toggle::new((300.0, WINDOW.1 - 90.0), "Mute", LONG);
    let mut shot = app(vec![toggle.clone()]);
    shot.settle(Duration::from_millis(300));
    let (x, y) = toggle.middle();
    shot.hover(x, y);
    let short = until_shown(&mut shot, &["Mute", LONG]);
    assert_eq!(short.text, "Mute");
    assert!(
        short.area.min_y() > toggle.bottom(),
        "a short tip opens below"
    );
    let one_line = short.label.height();

    press_at(&mut shot, x, y);
    let frames = watch_from_now(&mut shot, &["Mute", LONG], 24);
    trace("grow", &frames);
    let mut flips = 0;
    let mut below = true;
    for (index, seen) in frames.iter().enumerate() {
        let [seen] = seen.as_slice() else {
            panic!("frame {index}: {} bubbles: {seen:?}", seen.len());
        };
        assert!(
            (seen.centre_x() - toggle.centre_x()).abs() <= 0.51,
            "frame {index}: {:?} off its control",
            seen.text
        );
        let now_below = seen.area.min_y() > toggle.bottom();
        if now_below != below {
            flips += 1;
            below = now_below;
        }
        assert!(
            seen.area.max_x() <= WINDOW.0 - 8.0 && seen.area.min_x() >= 8.0,
            "frame {index}: past the margin"
        );
        assert!(
            seen.area.max_y() <= WINDOW.1 - 8.0 && seen.area.min_y() >= 8.0,
            "frame {index}: past the margin"
        );
    }
    assert_eq!(
        flips, 1,
        "it flips above once when the text grows, not back and forth"
    );
    let long = frames
        .last()
        .and_then(|seen| seen.first())
        .expect("the long tip is up");
    assert_eq!(long.text, LONG);
    assert!(
        long.area.max_y() <= toggle.top(),
        "the wrapped tip sits above the control"
    );
    assert!(
        long.label.height() >= 2.0 * one_line - 1.0,
        "the long text wraps onto more lines"
    );
    assert!(
        long.area.width() <= Dim::TooltipMax.px_in(SizeClass::Regular),
        "the wrapped tip is {} wide, past the {} limit",
        long.area.width(),
        Dim::TooltipMax.px_in(SizeClass::Regular)
    );
    // The bubble of a text that wrapped fills the room it wrapped in: the text inside it
    // is as wide as its longest line, so the box is wider than the text.
    let room = Dim::TooltipMax
        .px_in(SizeClass::Regular)
        .min(WINDOW.0 - 16.0);
    assert!(
        (long.area.width() - room).abs() <= 1.0,
        "a tip whose text wrapped is as wide as its room ({room}), not as its longest line: {}",
        long.area.width()
    );
    assert!(
        long.label.min_x() >= long.area.min_x() && long.label.max_x() <= long.area.max_x(),
        "the text is inside its bubble: {:?} in {:?}",
        long.label,
        long.area
    );

    // Back to the short label: still above, still centred, still one tip.
    press_at(&mut shot, x, y);
    let back = watch_from_now(&mut shot, &["Mute", LONG], 24);
    trace("shrink", &back);
    for (index, seen) in back.iter().enumerate() {
        let [seen] = seen.as_slice() else {
            panic!("frame {index}: {} bubbles: {seen:?}", seen.len());
        };
        assert!(
            seen.area.max_y() <= toggle.top(),
            "frame {index}: {:?} came back below",
            seen.text
        );
        assert!((seen.centre_x() - toggle.centre_x()).abs() <= 0.51);
    }
}

#[test]
fn a_tip_goes_when_a_menu_opens_and_none_opens_over_it() {
    let toggle = Toggle::new((300.0, 200.0), "Copy", "Copy");
    let mut shot = app(vec![toggle.clone()]);
    shot.settle(Duration::from_millis(300));
    let (x, y) = toggle.middle();
    shot.hover(x, y);
    until_shown(&mut shot, &["Copy"]);

    shot.key(Key::Character("m".into()));
    let frames = watch(&mut shot, &["Copy"], 30);
    assert!(
        frames[10..].iter().all(Vec::is_empty),
        "a tip is still drawn under the open menu"
    );
    // The pointer moves about the control while the menu is open: no tip.
    shot.hover(x + 2.0, y + 2.0);
    shot.settle(Duration::from_millis(700));
    assert!(
        bubbles(&mut shot, &["Copy"]).is_empty(),
        "a tip opened over the menu"
    );
}

#[test]
fn a_tip_goes_when_a_choice_or_popover_opens_and_none_opens_over_it() {
    let toggle = Toggle::new((300.0, 200.0), "Copy", "Copy");
    let mut shot = app(vec![toggle.clone()]);
    shot.settle(Duration::from_millis(300));
    let (x, y) = toggle.middle();
    shot.hover(x, y);
    until_shown(&mut shot, &["Copy"]);

    // A popover opens from the control: where the system allows it, it is a window of its
    // own, and a bubble drawn in this window would show from under it.
    shot.key(Key::Character("c".into()));
    let open = shot
        .runner()
        .run_in(|| crate::nav::try_router().map(|router| router.model().modals().len()));
    assert_eq!(open, Some(1), "the choice is on the window's stack");
    let frames = watch(&mut shot, &["Copy"], 30);
    assert!(
        frames[10..].iter().all(Vec::is_empty),
        "a tip is still drawn beside the open choice"
    );
    shot.hover(x + 2.0, y + 2.0);
    shot.settle(Duration::from_millis(700));
    assert!(
        bubbles(&mut shot, &["Copy"]).is_empty(),
        "a tip opened beside the open choice"
    );

    // Closed, the control's tip is back after the usual rest.
    shot.key(Key::Character("c".into()));
    shot.settle(Duration::from_millis(200));
    let open = shot
        .runner()
        .run_in(|| crate::nav::try_router().map(|router| router.model().modals().len()));
    assert_eq!(open, Some(0), "the choice left the window's stack");
    shot.hover(x + 40.0, y + 40.0);
    shot.hover(x, y);
    until_shown(&mut shot, &["Copy"]);
}

/// A notch of scrolling that leaves the pointer where it is, as the "s" key.
fn scroll_notch(shot: &mut Snapshot) {
    shot.key(Key::Character("s".into()));
}

#[test]
fn a_scroll_takes_the_tip_down_at_once_and_it_waits_for_the_content_to_be_still() {
    let toggle = Toggle::new((300.0, 200.0), "Copy", "Copy");
    let mut shot = app(vec![toggle.clone()]);
    shot.settle(Duration::from_millis(300));
    let (x, y) = toggle.middle();
    shot.hover(x, y);
    until_shown(&mut shot, &["Copy"]);

    // The first notch takes it down within two frames, with no fade.
    scroll_notch(&mut shot);
    frame(&mut shot);
    frame(&mut shot);
    assert!(
        bubbles(&mut shot, &["Copy"]).is_empty(),
        "the tip is still up two frames after the scroll began"
    );

    // A second of scrolling, the pointer resting on the control: not one frame
    // draws the tip, and none opens however long the pointer rests.
    for notch in 0..20 {
        scroll_notch(&mut shot);
        for tick in 0..3 {
            frame(&mut shot);
            assert!(
                bubbles(&mut shot, &["Copy"]).is_empty(),
                "notch {notch}, frame {tick}: a tip is drawn while the content scrolls"
            );
        }
    }

    // The content is still: after the 200 ms the window waits and the usual
    // 500 ms rest, the tip is back, on the control the pointer never left.
    // The rest is a timer of real time, so it is real time that is measured: on a loaded machine a frame lasts longer than 16 ms.
    let began = std::time::Instant::now();
    let mut quiet = 0;
    loop {
        frame(&mut shot);
        quiet += 1;
        if !bubbles(&mut shot, &["Copy"]).is_empty() {
            break;
        }
        assert!(quiet < 150, "the tip never came back");
    }
    assert!(
        began.elapsed() >= Duration::from_millis(500),
        "the tip came back after only {} ms of stillness",
        began.elapsed().as_millis()
    );
    assert_eq!(until_shown(&mut shot, &["Copy"]).text, "Copy");
}

#[test]
fn a_pointer_that_arrives_while_the_content_scrolls_opens_no_tip_until_it_is_still() {
    let toggle = Toggle::new((300.0, 200.0), "Copy", "Copy");
    let mut shot = app(vec![toggle.clone()]);
    shot.settle(Duration::from_millis(300));
    scroll_notch(&mut shot);
    let (x, y) = toggle.middle();
    shot.hover(x, y);
    // 900 ms of notches, longer than the 500 ms rest: still no tip.
    for _ in 0..18 {
        scroll_notch(&mut shot);
        for _ in 0..3 {
            frame(&mut shot);
            assert!(
                bubbles(&mut shot, &["Copy"]).is_empty(),
                "a tip opened during the scroll"
            );
        }
    }
    assert_eq!(
        until_shown(&mut shot, &["Copy"]).text,
        "Copy",
        "and it opens once the content is still"
    );
}

/// Failures the tooltip itself raised since `before`.
fn tip_failures_since(before: u64) -> Vec<String> {
    crate::resilience::recent_errors()
        .into_iter()
        .filter(|record| record.id > before && record.component == "HoverTip")
        .map(|record| format!("{:?}: {}", record.kind, record.message))
        .collect()
}

/// A tip whose control is taken away while the tip is up must close quietly.
#[test]
fn a_tip_whose_control_leaves_the_tree_while_up_fails_nothing() {
    let toggle = Toggle::new((300.0, 200.0), "Copy", "Copy");
    let mut shot = app(vec![toggle.clone()]);
    shot.settle(Duration::from_millis(300));
    let before = crate::resilience::error_count();
    let (x, y) = toggle.middle();
    shot.hover(x, y);
    until_shown(&mut shot, &["Copy"]);

    shot.key(Key::Character("h".into()));
    shot.settle(Duration::from_millis(600));
    assert!(
        bubbles(&mut shot, &["Copy"]).is_empty(),
        "the tip outlived its control"
    );
    assert_eq!(tip_failures_since(before), Vec::<String>::new());
}

/// A tip whose control is taken away while the tip is still waiting to open must
/// never open, and must fail nothing when its timer fires.
#[test]
fn a_tip_whose_control_leaves_the_tree_while_waiting_fails_nothing() {
    let toggle = Toggle::new((300.0, 200.0), "Copy", "Copy");
    let mut shot = app(vec![toggle.clone()]);
    shot.settle(Duration::from_millis(300));
    let before = crate::resilience::error_count();
    let (x, y) = toggle.middle();
    shot.hover(x, y);
    frame(&mut shot);

    shot.key(Key::Character("h".into()));
    shot.settle(Duration::from_millis(1200));
    assert!(
        bubbles(&mut shot, &["Copy"]).is_empty(),
        "a tip opened after its control left"
    );
    assert_eq!(tip_failures_since(before), Vec::<String>::new());
}

/// The mini player swap: a press changes the control's label, so its anchor
/// changes size, and the control leaves the tree in the same moment, with its
/// tip still up. The tip must fail nothing.
#[test]
fn a_tip_whose_control_resizes_and_leaves_the_tree_at_once_fails_nothing() {
    let toggle = Toggle::new((300.0, 200.0), "Copy", LONG);
    let mut shot = app(vec![toggle.clone()]);
    shot.settle(Duration::from_millis(300));
    let before = crate::resilience::error_count();
    let (x, y) = toggle.middle();
    shot.hover(x, y);
    until_shown(&mut shot, &["Copy"]);

    press_at(&mut shot, x, y);
    shot.key(Key::Character("h".into()));
    shot.settle(Duration::from_millis(1200));
    assert_eq!(tip_failures_since(before), Vec::<String>::new());
}

/// A press takes the control away while its tip is up, as the mini player's
/// button does when the mode it switches leaves the footer. Its tip fails nothing,
/// even when the pointer moves on afterwards.
#[test]
fn a_tip_whose_control_is_pressed_away_fails_nothing() {
    let toggle = Toggle::new((300.0, 200.0), "Copy", "Copy").vanishing();
    let mut shot = app(vec![toggle.clone()]);
    shot.settle(Duration::from_millis(300));
    let before = crate::resilience::error_count();
    let (x, y) = toggle.middle();
    shot.hover(x, y);
    until_shown(&mut shot, &["Copy"]);

    press_at(&mut shot, x, y);
    shot.settle(Duration::from_millis(600));
    move_to(&mut shot, 40.0, 500.0);
    shot.settle(Duration::from_millis(1200));
    assert_eq!(tip_failures_since(before), Vec::<String>::new());
}

/// The mini player's row: Queue sits before the PiP button, and a press on PiP
/// takes Queue away and flips PiP's label at once, with PiP's tip still up.
#[test]
fn a_tip_whose_row_loses_a_sibling_as_its_control_is_pressed_fails_nothing() {
    let toggle = Toggle::new((300.0, 200.0), "Mini player", "Leave mini player").with_queue();
    let mut shot = app(vec![toggle.clone()]);
    shot.settle(Duration::from_millis(300));
    let before = crate::resilience::error_count();
    let half = Dim::Control.px_in(SizeClass::Regular) / 2.0;
    let (x, y) = (toggle.at.0 + 2.0 * half, toggle.at.1 + half);
    shot.hover(x, y);
    until_shown(&mut shot, &["Mini player"]);

    press_at(&mut shot, x, y);
    shot.settle(Duration::from_millis(600));
    move_to(&mut shot, 40.0, 500.0);
    shot.settle(Duration::from_millis(1200));
    assert_eq!(tip_failures_since(before), Vec::<String>::new());
}

/// The mini player: the window shrinks to 360 x 400 while a tip is up, the row
/// loses its Queue button, and the press flips the tip's label. Nothing fails.
#[test]
fn a_tip_up_while_the_window_shrinks_and_its_row_swaps_fails_nothing() {
    let toggle = Toggle::new((200.0, 200.0), "Mini player", "Leave mini player").with_queue();
    let mut shot = app(vec![toggle.clone()]);
    shot.settle(Duration::from_millis(300));
    let before = crate::resilience::error_count();
    let half = Dim::Control.px_in(SizeClass::Regular) / 2.0;
    let (x, y) = (toggle.at.0 + 2.0 * half, toggle.at.1 + half);
    shot.hover(x, y);
    until_shown(&mut shot, &["Mini player"]);

    shot.runner().run_in(|| {
        let window = Platform::get().current_window();
        let mut size = window.root_size;
        size.set(torin::prelude::Size2D::new(360.0, 400.0));
    });
    frame(&mut shot);
    press_at(&mut shot, x, y);
    shot.settle(Duration::from_millis(600));
    move_to(&mut shot, 40.0, 350.0);
    shot.settle(Duration::from_millis(1200));
    assert_eq!(tip_failures_since(before), Vec::<String>::new());
}

/// The control goes while its tip is still waiting out its rest: the pending timer
/// then opens a tip whose control is gone. Nothing fails.
#[test]
fn a_tip_whose_control_goes_while_it_waits_to_rest_fails_nothing() {
    let toggle = Toggle::new((200.0, 200.0), "Mini player", "Leave mini player");
    let mut shot = app(vec![toggle.clone()]);
    shot.settle(Duration::from_millis(300));
    let before = crate::resilience::error_count();
    let (x, y) = toggle.middle();
    shot.hover(x, y);
    // Less than the rest delay: the timer is still pending when the control goes.
    shot.settle(Duration::from_millis(100));
    shot.key(Key::Character("h".into()));
    shot.settle(Duration::from_millis(1200));
    assert_eq!(tip_failures_since(before), Vec::<String>::new());
}

/// The emoji picker with the pointer to be rested on its tone button, the tone row open or not.
#[derive(PartialEq, Clone)]
struct EmojiRoot {
    tone_open: bool,
}

impl Component for EmojiRoot {
    fn render(&self) -> impl IntoElement {
        use crate::desktop::{
            EmojiActions, EmojiFocus, EmojiTip, EmojiView, desktop_scope, emoji_picker,
        };
        let _tokens = provide_tokens();
        let table = std::sync::Arc::new(RouteTable::new("tips").index("Tips", |_| rect().into()));
        crate::nav::provide_router(table, &Location::new("tips"));
        let none = EventHandler::new(|_: ()| {});
        let view = EmojiView {
            query: String::new(),
            cells: std::rc::Rc::new(Vec::new()),
            selected: 0,
            category: String::new(),
            tone: 0,
            tone_open: self.tone_open,
            focus: EmojiFocus::Search,
            error: String::new(),
            empty: String::new(),
            hint: String::new(),
            reveal: 0,
            reset: 0,
        };
        let actions = EmojiActions {
            on_query: EventHandler::new(|_: String| {}),
            on_hover: EventHandler::new(|_: usize| {}),
            on_choose: EventHandler::new(|_: usize| {}),
            on_category: EventHandler::new(|_: String| {}),
            on_tone_button: none.clone(),
            on_tone: EventHandler::new(|_: usize| {}),
            on_outside: none,
            on_tip: EventHandler::new(|tip: Option<EmojiTip>| {
                TIPS.with(|tips| tips.borrow_mut().push(tip));
            }),
        };
        WindowHost::new(OverlayHost::new(desktop_scope(emoji_picker(view, actions))))
    }
}

/// The centre of the tone button of a picker at the window's origin: the card is 440 px wide, the button the field's height square
/// at the right of the search row.
const TONE_BUTTON: (f32, f32) = (404.0, 36.0);

thread_local! {
    /// What the picker's tooltip requests said, in order.
    static TIPS: std::cell::RefCell<Vec<Option<crate::desktop::EmojiTip>>> =
        const { std::cell::RefCell::new(Vec::new()) };
}

fn tips_heard() -> Vec<Option<crate::desktop::EmojiTip>> {
    TIPS.with(|tips| std::mem::take(&mut *tips.borrow_mut()))
}

/// `EmojiPicker.qml:566-570`: `ShellTooltip { text: "Skin tone"; visible: toneButton.hovered && !tonePopup.opened }`. The picker draws no
/// bubble of its own: the pointer coming to the button asks the owner for one, saying where the button is, and leaving it takes the
/// request back. None is asked for while the tone row is open.
#[test]
fn the_emoji_tone_button_asks_for_a_tip_over_itself_and_not_while_the_row_is_open() {
    let mut shot = Snapshot::new(
        || EmojiRoot { tone_open: false }.into_element(),
        (440.0, 408.0),
    );
    shot.settle(Duration::from_millis(300));
    let _ = tips_heard();
    shot.hover(TONE_BUTTON.0, TONE_BUTTON.1);
    shot.settle(Duration::from_millis(100));
    let asked = tips_heard();
    assert_eq!(asked.len(), 1, "one request on entering: {asked:?}");
    let tip = asked[0].clone().expect("a request, not a withdrawal");
    assert_eq!((tip.key.as_str(), tip.text.as_str()), ("tone", "Skin tone"));
    let anchor = tip.anchor;
    assert!(
        anchor.x <= TONE_BUTTON.0
            && TONE_BUTTON.0 <= anchor.x + anchor.width
            && anchor.y <= TONE_BUTTON.1
            && TONE_BUTTON.1 <= anchor.y + anchor.height,
        "the box is the button's, round the pointer: {anchor:?}"
    );
    assert!(
        (anchor.width - 40.0).abs() < 1.0 && (anchor.height - 40.0).abs() < 1.0,
        "the button is 40 px square: {anchor:?}"
    );
    shot.hover(200.0, 300.0);
    shot.settle(Duration::from_millis(100));
    assert_eq!(tips_heard(), vec![None], "leaving takes the request back");

    let mut open = Snapshot::new(
        || EmojiRoot { tone_open: true }.into_element(),
        (440.0, 408.0),
    );
    open.settle(Duration::from_millis(300));
    let _ = tips_heard();
    open.hover(TONE_BUTTON.0, TONE_BUTTON.1);
    open.settle(Duration::from_millis(100));
    assert_eq!(
        tips_heard(),
        Vec::<Option<crate::desktop::EmojiTip>>::new(),
        "no request over the button while the tone row is open"
    );
}
