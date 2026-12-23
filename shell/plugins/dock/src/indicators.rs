//! The strip of window dots under a tile, and the pill that stands in for it while the app is starting
//! (`DockWindowIndicators.qml`).
//!
//! One dot per window, up to four in view, the focused one a wide accent pill. With more than four windows the strip scrolls to
//! keep the focused one in view and marks the side that hides more with a small dot. While a launch waits for its window the strip
//! is a 16 x 6 pill with a bar that sweeps through it; when the window comes the pill fills and fades into the dots.
//!
//! [`Indicators`] holds the motion of one strip; [`Indicators::view`] reads it at a time, in the numbers the drawing needs.

use std::time::Instant;

use bingux_shell_host::Curve;

use crate::motion::{Animated, sooner};
use crate::windows::WindowId;

/// The room of an unfocused dot, and of a focused one.
const SLOT: f64 = 8.0;
const SLOT_ACTIVE: f64 = 18.0;
/// The dot itself: 6 high, 6 wide, or 16 wide when focused.
pub const DOT_HEIGHT: f64 = 6.0;
const DOT: f64 = 6.0;
const DOT_ACTIVE: f64 = 16.0;
/// The strip's height.
pub const HEIGHT: f64 = 8.0;
/// How many dots show at once.
pub const VISIBLE: usize = 4;
/// The width of the strip while a launch waits: the pill and a little more.
const LAUNCHING_WIDTH: f64 = 28.0;
/// The room kept round the dots, so the focused one's pill does not touch the edge.
const MARGIN: f64 = 5.0;
/// How long the sweep of the loading pill takes to go round.
const SWEEP_MS: f64 = 750.0;

const MS_WIDTH: u64 = 220;
const MS_COMPLETE: u64 = 260;
const MS_SCROLL: u64 = 240;
const MS_APPEAR_OPACITY: u64 = 180;
const MS_APPEAR_SCALE: u64 = 240;
const MS_LEAVE: u64 = 140;
const MS_COLOUR: u64 = 180;
const MS_MARK: u64 = 140;

/// What a dot is doing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Life {
    Present,
    /// Its window went: it shrinks and fades, then its slot is given back.
    Leaving,
}

#[derive(Clone, Debug)]
struct Dot {
    window: WindowId,
    life: Life,
    active: bool,
    opacity: Animated,
    scale: Animated,
    /// How wide the dot's room is.
    slot: Animated,
    /// How wide the dot is.
    width: Animated,
    /// 0 for the muted colour, 1 for the accent.
    mix: Animated,
    /// How far the dot is from its place after a neighbour came or went; it slides home.
    shift: Animated,
    /// When a leaving dot is gone.
    gone: Option<Instant>,
}

/// A dot as it is drawn.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DotView {
    /// The room's left edge, from the strip's own origin (before the scroll).
    pub x: f64,
    pub slot: f64,
    /// The dot's width; it is [`DOT_HEIGHT`] high, centred in the room.
    pub width: f64,
    /// 0 is the muted colour and 1 the accent.
    pub mix: f64,
    pub opacity: f64,
    pub scale: f64,
}

/// The loading pill.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PillView {
    pub opacity: f64,
    /// The alpha of its accent track: 0.25 to 1.
    pub track: f64,
    /// The bar inside it: left, width, top and height, from the pill's own corner.
    pub bar: (f64, f64, f64, f64),
}

/// What is drawn of one strip.
#[derive(Clone, Debug, PartialEq)]
pub struct View {
    /// The strip's width; it takes no room when 0.
    pub width: f64,
    pub pill: Option<PillView>,
    /// How much of the dots shows while the pill hands over to them.
    pub dots_opacity: f64,
    pub dots: Vec<DotView>,
    /// Where the dots' viewport starts and how wide it is, and how far the dots are scrolled in it.
    pub viewport: (f64, f64),
    pub scroll: f64,
    /// The opacity of the marks at the left and right ends that say more dots are out of view.
    pub more_before: f64,
    pub more_after: f64,
    /// What a screen reader says.
    pub label: String,
}

/// The motion of one tile's strip.
#[derive(Clone, Debug)]
pub struct Indicators {
    dots: Vec<Dot>,
    /// How many windows the tile has now: the count the strip sizes itself by (a leaving dot is not counted).
    count: usize,
    active: Option<usize>,
    first_visible: usize,
    launching: bool,
    completion: Animated,
    width: Animated,
    scroll: Animated,
    more_before: Animated,
    more_after: Animated,
    /// When the pill's sweep started.
    sweep_from: Instant,
    reduced: bool,
}

fn ms(reduced: bool, ms: u64) -> u64 {
    if reduced { 0 } else { ms }
}

impl Indicators {
    pub fn new(now: Instant, reduced: bool) -> Self {
        Self {
            dots: Vec::new(),
            count: 0,
            active: None,
            first_visible: 0,
            launching: false,
            completion: Animated::at(1.0, now),
            width: Animated::at(0.0, now),
            scroll: Animated::at(0.0, now),
            more_before: Animated::at(0.0, now),
            more_after: Animated::at(0.0, now),
            sweep_from: now,
            reduced,
        }
    }

    pub fn set_reduced(&mut self, reduced: bool) {
        self.reduced = reduced;
    }

    fn visible_count(&self) -> usize {
        self.count.min(VISIBLE)
    }

    fn effective_first(&self) -> usize {
        self.first_visible
            .min(self.count.saturating_sub(self.visible_count()))
    }

    /// Takes the tile's windows (in the order the tile lists them), which of them is focused and whether a launch waits.
    pub fn update(&mut self, windows: &[(WindowId, bool)], launching: bool, now: Instant) {
        let reduced = self.reduced;
        // Launching: the completion falls to 0 at once; leaving it, it climbs to 1.
        if launching != self.launching {
            self.launching = launching;
            if launching {
                self.completion.set(now, 0.0);
                self.sweep_from = now;
            } else {
                self.completion
                    .go(now, 1.0, ms(reduced, MS_COMPLETE), Curve::OutCubic);
            }
        }
        // The dots: a window that is new gets a dot that grows in, one that went shrinks away.
        let before: Vec<f64> = self.layout_x(now);
        let mut changed = false;
        for (window, focused) in windows {
            match self.dots.iter_mut().find(|dot| dot.window == *window) {
                Some(dot) => {
                    if dot.life == Life::Leaving {
                        // The window is back before its dot went: the dot returns.
                        dot.life = Life::Present;
                        dot.gone = None;
                        dot.opacity
                            .go(now, 1.0, ms(reduced, MS_APPEAR_OPACITY), Curve::OutQuad);
                        dot.scale
                            .go(now, 1.0, ms(reduced, MS_APPEAR_SCALE), Curve::OutBack(0.6));
                        changed = true;
                    }
                    dot.set_active(*focused, now, reduced);
                }
                None => {
                    let mut dot = Dot::new(*window, *focused, now, reduced);
                    dot.opacity = Animated::at(0.0, now);
                    dot.scale = Animated::at(0.5, now);
                    dot.opacity
                        .go(now, 1.0, ms(reduced, MS_APPEAR_OPACITY), Curve::OutQuad);
                    dot.scale
                        .go(now, 1.0, ms(reduced, MS_APPEAR_SCALE), Curve::OutBack(0.6));
                    self.dots.push(dot);
                    changed = true;
                }
            }
        }
        let order: Vec<WindowId> = windows.iter().map(|(window, _)| *window).collect();
        for dot in &mut self.dots {
            if dot.life == Life::Present && !order.contains(&dot.window) {
                dot.life = Life::Leaving;
                dot.gone = Some(now + std::time::Duration::from_millis(ms(reduced, MS_LEAVE)));
                dot.opacity
                    .go(now, 0.0, ms(reduced, MS_LEAVE), Curve::InQuad);
                dot.scale
                    .go(now, 0.5, ms(reduced, MS_LEAVE), Curve::InCubic);
                changed = true;
            }
        }
        // The dots follow the tile's order, a leaving one where it was.
        self.dots.sort_by_key(|dot| {
            order
                .iter()
                .position(|window| *window == dot.window)
                .unwrap_or(usize::MAX)
        });
        self.count = windows.len();
        self.active = windows.iter().position(|(_, focused)| *focused);
        self.reveal_active();
        if changed {
            self.slide_neighbours(&before, now);
        }
        self.retarget(now);
    }

    /// Where each dot's room starts, in order, from the widths now.
    fn layout_x(&self, now: Instant) -> Vec<f64> {
        let mut x = 0.0;
        self.dots
            .iter()
            .map(|dot| {
                let at = x;
                x += dot.slot.value(now);
                at
            })
            .collect()
    }

    /// The dots that stayed slide from where they were to where they are (`displaced`, 220 ms out cubic).
    fn slide_neighbours(&mut self, before: &[f64], now: Instant) {
        let after = self.layout_x(now);
        let reduced = self.reduced;
        for (index, dot) in self.dots.iter_mut().enumerate() {
            let was = before.get(index).copied();
            if dot.life == Life::Present
                && let Some(was) = was
                && dot.opacity.value(now) > 0.0
                && (was - after[index]).abs() > 0.5
                && dot.shift.value(now) == 0.0
            {
                dot.shift.go_from(
                    now,
                    was - after[index],
                    0.0,
                    ms(reduced, MS_WIDTH),
                    Curve::OutCubic,
                );
            }
        }
    }

    fn reveal_active(&mut self) {
        let mut start = self
            .effective_first()
            .min(self.count.saturating_sub(VISIBLE));
        if let Some(active) = self.active {
            if active < start {
                start = active;
            } else if active >= start + VISIBLE {
                start = active + 1 - VISIBLE;
            }
        }
        self.first_visible = start;
    }

    fn retarget(&mut self, now: Instant) {
        let reduced = self.reduced;
        let first = self.effective_first();
        let visible = self.visible_count();
        let active_in_view = self
            .active
            .is_some_and(|active| active >= first && active < first + visible);
        let width = if self.launching {
            LAUNCHING_WIDTH
        } else if visible > 0 {
            visible as f64 * SLOT + 10.0 + if active_in_view { 10.0 } else { 0.0 }
        } else {
            0.0
        };
        self.width
            .go(now, width, ms(reduced, MS_WIDTH), Curve::OutCubic);
        let hidden_active = self.active.is_some_and(|active| active < first);
        let scroll = -(first as f64) * SLOT - if hidden_active { 10.0 } else { 0.0 };
        // The scroll animates only when there is something to scroll.
        let scrolls = self.count > visible && !reduced;
        self.scroll.go(
            now,
            scroll,
            if scrolls { MS_SCROLL } else { 0 },
            Curve::OutQuart,
        );
        let before = if !self.launching && first > 0 {
            0.5
        } else {
            0.0
        };
        let after = if !self.launching && first + visible < self.count {
            0.5
        } else {
            0.0
        };
        self.more_before
            .go(now, before, ms(reduced, MS_MARK), Curve::InOutSine);
        self.more_after
            .go(now, after, ms(reduced, MS_MARK), Curve::InOutSine);
    }

    /// Drops the dots whose leaving is over. Returns whether any went (the strip is then laid out again).
    pub fn tick(&mut self, now: Instant) -> bool {
        let before = self.layout_x(now);
        let count = self.dots.len();
        self.dots
            .retain(|dot| dot.gone.is_none_or(|gone| gone > now));
        let removed = self.dots.len() != count;
        if removed {
            self.slide_neighbours(&before, now);
        }
        removed
    }

    /// Whether anything moves at `now`.
    pub fn running(&self, now: Instant) -> bool {
        self.launching
            || self.completion.running(now)
            || self.width.running(now)
            || self.scroll.running(now)
            || self.more_before.running(now)
            || self.more_after.running(now)
            || self.dots.iter().any(|dot| dot.running(now))
    }

    /// When the strip next needs a frame: now while it moves, else never.
    pub fn next_frame(&self, now: Instant) -> Option<Instant> {
        let mut due = None;
        if self.running(now) {
            due = Some(now);
        }
        for dot in &self.dots {
            due = sooner(due, dot.gone);
        }
        due
    }

    /// The strip at `now`.
    pub fn view(&self, now: Instant) -> View {
        let completion = self.completion.value(now);
        let width = self.width.value(now);
        let opacity = (1.0 - ((completion - 0.65) / 0.35).max(0.0)).clamp(0.0, 1.0);
        let pill = (opacity > 0.0).then(|| {
            let phase = if self.reduced || !self.launching {
                None
            } else {
                let elapsed = now.saturating_duration_since(self.sweep_from).as_secs_f64() * 1000.0;
                Some((elapsed % SWEEP_MS) / SWEEP_MS)
            };
            let (head, tail) = match (phase, self.reduced) {
                (Some(phase), _) => ((phase * 1.65).min(1.0), ((phase - 0.35) / 0.65).max(0.0)),
                (None, true) => (0.7, 0.3),
                // Not launching any more and not reduced: the sweep stopped where it was; the fill takes over.
                (None, false) => (1.0, 0.0),
            };
            let inset = 1.0 - completion;
            let fill_head = head + (1.0 - head) * completion;
            let fill_tail = tail * (1.0 - completion);
            let inner = 16.0 - 2.0 * inset;
            PillView {
                opacity,
                track: 0.25 + 0.75 * completion,
                bar: (
                    inset + fill_tail * inner,
                    ((fill_head - fill_tail) * inner).max(0.0),
                    inset,
                    DOT_HEIGHT - 2.0 * inset,
                ),
            }
        });
        let dots_opacity = ((completion - 0.65) / 0.35).clamp(0.0, 1.0);
        let mut x = 0.0;
        let dots = self
            .dots
            .iter()
            .map(|dot| {
                let slot = dot.slot.value(now);
                let view = DotView {
                    x: x + dot.shift.value(now),
                    slot,
                    width: dot.width.value(now),
                    mix: dot.mix.value(now),
                    opacity: dot.opacity.value(now),
                    scale: dot.scale.value(now),
                };
                x += slot;
                view
            })
            .collect();
        let label = if self.launching {
            "Opening window".to_owned()
        } else {
            format!(
                "{} windows{}",
                self.count,
                self.active
                    .map(|active| format!(", window {} active", active + 1))
                    .unwrap_or_default()
            )
        };
        View {
            width,
            pill,
            dots_opacity,
            dots,
            viewport: (MARGIN, (width - 2.0 * MARGIN).max(0.0)),
            scroll: self.scroll.value(now),
            more_before: self.more_before.value(now),
            more_after: self.more_after.value(now),
            label,
        }
    }
}

impl Dot {
    fn new(window: WindowId, active: bool, now: Instant, _reduced: bool) -> Self {
        Self {
            window,
            life: Life::Present,
            active,
            opacity: Animated::at(1.0, now),
            scale: Animated::at(1.0, now),
            slot: Animated::at(if active { SLOT_ACTIVE } else { SLOT }, now),
            width: Animated::at(if active { DOT_ACTIVE } else { DOT }, now),
            mix: Animated::at(if active { 1.0 } else { 0.0 }, now),
            shift: Animated::at(0.0, now),
            gone: None,
        }
    }

    fn set_active(&mut self, active: bool, now: Instant, reduced: bool) {
        if self.active == active {
            return;
        }
        self.active = active;
        self.slot.go(
            now,
            if active { SLOT_ACTIVE } else { SLOT },
            ms(reduced, MS_WIDTH),
            Curve::OutCubic,
        );
        self.width.go(
            now,
            if active { DOT_ACTIVE } else { DOT },
            ms(reduced, MS_WIDTH),
            Curve::OutCubic,
        );
        self.mix.go(
            now,
            if active { 1.0 } else { 0.0 },
            ms(reduced, MS_COLOUR),
            Curve::InOutSine,
        );
    }

    fn running(&self, now: Instant) -> bool {
        self.opacity.running(now)
            || self.scale.running(now)
            || self.slot.running(now)
            || self.width.running(now)
            || self.mix.running(now)
            || self.shift.running(now)
    }
}

impl From<View> for bingux_ui::desktop::Indicators {
    fn from(view: View) -> Self {
        Self {
            width: view.width as f32,
            pill: view.pill.map(|pill| bingux_ui::desktop::LoadingPill {
                opacity: pill.opacity as f32,
                track: pill.track as f32,
                bar: (
                    pill.bar.0 as f32,
                    pill.bar.1 as f32,
                    pill.bar.2 as f32,
                    pill.bar.3 as f32,
                ),
            }),
            dots_opacity: view.dots_opacity as f32,
            dots: view
                .dots
                .into_iter()
                .map(|dot| bingux_ui::desktop::Dot {
                    x: dot.x as f32,
                    slot: dot.slot as f32,
                    width: dot.width as f32,
                    mix: dot.mix as f32,
                    opacity: dot.opacity as f32,
                    scale: dot.scale as f32,
                })
                .collect(),
            viewport: (view.viewport.0 as f32, view.viewport.1 as f32),
            scroll: view.scroll as f32,
            more_before: view.more_before as f32,
            more_after: view.more_after as f32,
            label: view.label,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    fn win(id: u64) -> WindowId {
        WindowId(id)
    }

    fn at(start: Instant, ms: u64) -> Instant {
        start + Duration::from_millis(ms)
    }

    fn settled(windows: &[(u64, bool)], launching: bool) -> (Indicators, Instant) {
        let start = Instant::now();
        let mut strip = Indicators::new(start, false);
        let list: Vec<(WindowId, bool)> = windows.iter().map(|(id, f)| (win(*id), *f)).collect();
        strip.update(&list, launching, start);
        (strip, at(start, 2000))
    }

    #[test]
    fn a_strip_with_no_window_has_no_width() {
        let (strip, later) = settled(&[], false);
        assert_eq!(strip.view(later).width, 0.0);
    }

    #[test]
    fn three_windows_with_one_focused_are_8_per_dot_plus_10_plus_10() {
        let (strip, later) = settled(&[(1, false), (2, true), (3, false)], false);
        let view = strip.view(later);
        assert_eq!(view.width, 3.0 * 8.0 + 10.0 + 10.0);
        assert_eq!(view.dots.len(), 3);
        assert_eq!(view.dots[1].width, 16.0);
        assert_eq!(view.dots[0].width, 6.0);
        assert_eq!(view.dots[1].mix, 1.0);
        assert_eq!(view.dots[2].x, 8.0 + 18.0);
        assert_eq!(view.label, "3 windows, window 2 active");
    }

    #[test]
    fn with_no_window_focused_the_strip_is_8_per_dot_plus_10() {
        let (strip, later) = settled(&[(1, false), (2, false)], false);
        assert_eq!(strip.view(later).width, 26.0);
    }

    #[test]
    fn the_strip_grows_over_220_ms_along_out_cubic_when_a_window_comes() {
        let start = Instant::now();
        let mut strip = Indicators::new(start, false);
        strip.update(&[(win(1), false)], false, start);
        let settled = at(start, 1000);
        assert_eq!(strip.view(settled).width, 18.0);
        strip.update(&[(win(1), false), (win(2), false)], false, settled);
        let half = strip.view(at(settled, 110)).width;
        // 18 to 26 along out cubic: 0.875 of the way at the half.
        assert!((half - (18.0 + 8.0 * 0.875)).abs() < 1e-6, "{half}");
        assert_eq!(strip.view(at(settled, 220)).width, 26.0);
    }

    #[test]
    fn five_windows_show_four_dots_and_mark_the_side_that_hides_more() {
        let (strip, later) = settled(
            &[(1, false), (2, false), (3, false), (4, false), (5, false)],
            false,
        );
        let view = strip.view(later);
        assert_eq!(view.width, 4.0 * 8.0 + 10.0);
        assert_eq!(view.more_after, 0.5);
        assert_eq!(view.more_before, 0.0);
    }

    #[test]
    fn the_strip_scrolls_to_keep_the_focused_window_in_view_and_marks_the_other_side() {
        let (mut strip, later) = settled(
            &[(1, false), (2, false), (3, false), (4, false), (5, false)],
            false,
        );
        let windows: Vec<(WindowId, bool)> = (1..=5).map(|id| (win(id), id == 5)).collect();
        strip.update(&windows, false, later);
        let done = at(later, 1000);
        let view = strip.view(done);
        assert_eq!(view.scroll, -8.0);
        assert_eq!(view.more_before, 0.5);
        assert_eq!(view.more_after, 0.0);
        // The focused window is in view, so its pill adds 10.
        assert_eq!(view.width, 4.0 * 8.0 + 10.0 + 10.0);
    }

    #[test]
    fn a_launch_shows_a_pill_of_28_that_sweeps_and_a_window_turns_it_into_dots() {
        let start = Instant::now();
        let mut strip = Indicators::new(start, false);
        strip.update(&[], true, start);
        let during = at(start, 400);
        let view = strip.view(during);
        assert_eq!(view.width, 28.0);
        let pill = view.pill.expect("a pill");
        assert_eq!(pill.opacity, 1.0);
        assert_eq!(pill.track, 0.25);
        assert_eq!(view.dots_opacity, 0.0);
        // The sweep: 400 ms of 750.
        let phase = 400.0 / 750.0;
        let head = (phase * 1.65f64).min(1.0);
        let tail = ((phase - 0.35) / 0.65f64).max(0.0);
        assert!(
            (pill.bar.0 - (1.0 + tail * 14.0)).abs() < 1e-6,
            "{:?}",
            pill.bar
        );
        assert!(
            (pill.bar.1 - (head - tail) * 14.0).abs() < 1e-6,
            "{:?}",
            pill.bar
        );
        // The window arrives.
        strip.update(&[(win(1), true)], false, during);
        let after = strip.view(at(during, 260));
        assert!(after.pill.is_none());
        assert_eq!(after.dots_opacity, 1.0);
        assert_eq!(after.width, 8.0 + 10.0 + 10.0);
    }

    #[test]
    fn under_reduced_motion_the_pill_is_still_and_everything_lands_at_once() {
        let start = Instant::now();
        let mut strip = Indicators::new(start, true);
        strip.update(&[], true, start);
        let view = strip.view(start);
        assert_eq!(view.width, 28.0);
        let pill = view.pill.expect("a pill");
        // Head 0.7, tail 0.3 of the 14 px track.
        assert!((pill.bar.0 - (1.0 + 0.3 * 14.0)).abs() < 1e-9);
        assert!((pill.bar.1 - 0.4 * 14.0).abs() < 1e-9);
        strip.update(&[(win(1), false)], false, start);
        let view = strip.view(start);
        assert!(view.pill.is_none());
        assert_eq!(view.width, 18.0);
    }

    #[test]
    fn a_dot_grows_in_over_240_ms_and_a_dot_that_goes_shrinks_for_140_then_is_dropped() {
        let start = Instant::now();
        let mut strip = Indicators::new(start, false);
        strip.update(&[(win(1), false)], false, start);
        let later = at(start, 1000);
        strip.update(&[(win(1), false), (win(2), false)], false, later);
        let new = strip.view(later).dots[1];
        assert_eq!((new.opacity, new.scale), (0.0, 0.5));
        let done = strip.view(at(later, 240)).dots[1];
        assert_eq!((done.opacity, done.scale), (1.0, 1.0));
        let gone = at(later, 1000);
        strip.update(&[(win(1), false)], false, gone);
        assert_eq!(strip.view(gone).dots.len(), 2);
        let mid = strip.view(at(gone, 70)).dots[1];
        assert!(mid.opacity < 1.0 && mid.opacity > 0.0);
        assert!(strip.tick(at(gone, 141)));
        assert_eq!(strip.view(at(gone, 141)).dots.len(), 1);
    }

    #[test]
    fn the_focused_dot_changes_colour_over_180_ms_and_width_over_220() {
        let start = Instant::now();
        let mut strip = Indicators::new(start, false);
        strip.update(&[(win(1), false), (win(2), true)], false, start);
        let later = at(start, 1000);
        strip.update(&[(win(1), true), (win(2), false)], false, later);
        let view = strip.view(at(later, 90));
        assert!(view.dots[0].mix > 0.0 && view.dots[0].mix < 1.0);
        let done = strip.view(at(later, 220));
        assert_eq!(done.dots[0].width, 16.0);
        assert_eq!(done.dots[1].width, 6.0);
        assert_eq!(done.dots[0].mix, 1.0);
    }
}
