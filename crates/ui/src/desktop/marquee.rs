//! A line of text that scrolls when it does not fit: `MarqueeText.qml`.
//!
//! At rest the line is cut with an ellipsis. Once it is `active` (a row under the pointer or
//! with keyboard focus) for 500 ms, and when it is wider than its room, it scrolls left at
//! 32 px a second, passing a gap of 32 px, and starts again after resting 800 ms; a second copy
//! follows the first so the line is never blank. While it scrolls the edges fade out over 12 px
//! (the left edge only once it has moved), as the QML's `MultiEffect` mask does. Reduced motion
//! never starts it.

use std::time::Duration;

use freya::prelude::*;

use crate::component::ComponentName;

use crate::controls::text_width;
use crate::motion::use_cycle;
use crate::style::desktop::space;
use crate::style::*;
use crate::surface::use_tokens;
use crate::typography::{Ink, TextStyle};

/// How fast the line scrolls, in px a second (`MarqueeText.qml:61`).
const SPEED: f32 = 32.0;
/// The gap between the end of the line and its second copy, and the shortest pass in ms.
const GAP: f32 = 32.0;
const SHORTEST_PASS_MS: f32 = 1000.0;

/// A stretch of a marquee's text. An `accent` run is drawn bold in the accent, as a search match is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MarqueeRun {
    pub text: String,
    pub accent: bool,
}

impl MarqueeRun {
    pub fn plain(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            accent: false,
        }
    }

    pub fn accent(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            accent: true,
        }
    }

    /// The style the run is drawn in when the line is in `style`.
    fn style(&self, style: TextStyle) -> TextStyle {
        if self.accent {
            TextStyle {
                weight: FontWeight::BOLD,
                ink: Ink::Desk(DeskPaint::Accent),
                ..style
            }
        } else {
            style
        }
    }
}

/// The text of `runs` as one string.
fn joined(runs: &[MarqueeRun]) -> String {
    runs.iter().map(|run| run.text.as_str()).collect()
}

/// How wide `runs` are in `style`, an accented run in bold: what a line of runs measures for its marquee.
pub fn run_width(runs: &[MarqueeRun], style: TextStyle) -> f32 {
    runs.iter()
        .map(|run| text_width(&run.text, run.style(style)))
        .sum()
}

/// A line of `text` in [`DESK_TEXT`] that scrolls while `active` when it does not fit.
pub fn marquee_text(text: impl Into<String>) -> MarqueeText {
    let text = text.into();
    MarqueeText {
        rest_text: text.clone(),
        text,
        style: DESK_TEXT,
        active: false,
        scrolled: None,
        runs: None,
        rest_runs: None,
    }
}

/// See [`marquee_text`].
#[derive(Clone, PartialEq)]
pub struct MarqueeText {
    text: String,
    rest_text: String,
    style: TextStyle,
    active: bool,
    scrolled: Option<f32>,
    runs: Option<Vec<MarqueeRun>>,
    rest_runs: Option<Vec<MarqueeRun>>,
}

impl MarqueeText {
    /// The line as runs, some of them accented (a search result's matches). The text is the runs
    /// joined, and a scrolling line of runs has no faded edges.
    pub fn runs(mut self, runs: Vec<MarqueeRun>) -> Self {
        self.text = joined(&runs);
        self.rest_text = self.text.clone();
        self.runs = Some(runs);
        self
    }

    /// What a line of [`runs`](Self::runs) shows before it scrolls, as [`rest_text`](Self::rest_text) does.
    pub fn rest_runs(mut self, runs: Vec<MarqueeRun>) -> Self {
        self.rest_text = joined(&runs);
        self.rest_runs = Some(runs);
        self
    }

    /// What the line shows before it scrolls, when it differs from `text` (a path with its
    /// middle cut short), `restText`.
    pub fn rest_text(mut self, rest_text: impl Into<String>) -> Self {
        self.rest_text = rest_text.into();
        self
    }

    /// The text style: 14 px regular by default; a subtitle passes [`DESK_CAPTION`].
    pub fn style(mut self, style: TextStyle) -> Self {
        self.style = style;
        self
    }

    /// Scroll the line (once the pointer or the keyboard is on its row).
    pub fn active(mut self, active: bool) -> Self {
        self.active = active;
        self
    }

    /// Show the line scrolled by `offset` px and still, as a wheel turned over it leaves it
    /// (`scrollBy`). The offset is held between 0 and the text's overflow.
    pub fn scrolled(mut self, offset: f32) -> Self {
        self.scrolled = Some(offset);
        self
    }
}

/// How far the line scrolls in one pass, `MarqueeText.travel`: the text and the gap.
fn travel(text_width: f32) -> f32 {
    text_width + GAP
}

/// How long one pass takes in ms, never under a second (`MarqueeText.qml:60`).
fn pass_ms(travel: f32) -> f32 {
    (travel / SPEED * 1000.0).max(SHORTEST_PASS_MS)
}

/// The offset of the first copy `phase` (0 to 1) of the way round a cycle of a pass and the
/// rest after it, `travel` px long: it moves for the pass and holds at 0 for the rest.
fn offset_at(phase: f32, travel: f32, rest_ms: f32) -> f32 {
    let pass = pass_ms(travel);
    let along = phase * (pass + rest_ms) / pass;
    if along < 1.0 { travel * along } else { 0.0 }
}

impl Component for MarqueeText {
    fn render(&self) -> impl IntoElement {
        let tokens = use_tokens();
        let mut width = use_state(|| 0.0_f32);
        let revealed = use_state(|| false);
        let generation = use_state(|| 0_u64);
        let measured = match &self.runs {
            Some(runs) => runs
                .iter()
                .map(|run| text_width(&run.text, run.style(self.style)))
                .sum(),
            None => text_width(&self.text, self.style),
        };
        let overflow = (measured - width()).max(0.0);
        let reduced = tokens.reduced_motion;
        let dwell = DeskMotion::MarqueeDwell.ms();
        let deps = (
            self.text.clone(),
            self.rest_text.clone(),
            width().round() as i32,
            self.active,
            reduced,
            self.style.size.px().round() as i32,
        );
        use_side_effect_with_deps(&deps, move |(_, _, _, active, reduced, _)| {
            let mut revealed = revealed;
            let mut generation = generation;
            revealed.set(false);
            let current = generation.peek().wrapping_add(1);
            generation.set(current);
            if *active && !*reduced {
                spawn(async move {
                    timer(Duration::from_millis(dwell)).await;
                    if *generation.peek() == current {
                        revealed.set(true);
                    }
                });
            }
        });

        let mode = if overflow <= 0.0 {
            Mode::Rest
        } else if let Some(offset) = self.scrolled {
            Mode::Held(offset.clamp(0.0, overflow))
        } else if revealed() {
            Mode::Running
        } else {
            Mode::Rest
        };
        let line = self.style.size.px() * self.style.leading;
        let scroller = |offset: Option<f32>| MarqueeLine {
            text: self.text.clone(),
            runs: self.runs.clone(),
            style: self.style,
            width: width(),
            measured,
            offset,
        };
        let body: Element = match mode {
            Mode::Rest => match self.rest_runs.as_ref().or(self.runs.as_ref()) {
                Some(runs) => run_paragraph(self.style, &tokens, runs)
                    .max_lines(1)
                    .text_overflow(TextOverflow::Ellipsis)
                    .into_element(),
                None => self
                    .style
                    .label(&tokens, self.rest_text.clone())
                    .max_lines(1)
                    .text_overflow(TextOverflow::Ellipsis)
                    .into_element(),
            },
            Mode::Held(offset) => scroller(Some(offset)).into_element(),
            Mode::Running => MarqueeCycle {
                line: scroller(None),
            }
            .into_element(),
        };
        rect()
            .component("MarqueeText")
            .tw(&tokens, &[w_full(), clip()])
            .height(Size::px(line))
            .on_sized(move |event: Event<SizedEventData>| width.set_if_modified(event.area.width()))
            .child(body)
    }
}

/// The line of `runs` in `style`: each run in the style it asks for.
fn run_paragraph(
    style: TextStyle,
    tokens: &crate::theme::Tokens,
    runs: &[MarqueeRun],
) -> Paragraph {
    style.styled_runs(
        tokens,
        runs.iter().map(|run| (run.style(style), run.text.clone())),
    )
}

/// What the line is doing: showing its cut-short text, held scrolled by a wheel, or running.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Mode {
    Rest,
    Held(f32),
    Running,
}

/// The scrolling line at an offset: two copies of the text a gap apart, with faded edges. With
/// no `offset` it is mid-pass and its [`MarqueeCycle`] has set it.
#[derive(Clone, PartialEq)]
struct MarqueeLine {
    text: String,
    runs: Option<Vec<MarqueeRun>>,
    style: TextStyle,
    width: f32,
    measured: f32,
    /// `Some` for a line held still; a running line gets its offset from [`MarqueeCycle`].
    offset: Option<f32>,
}

impl MarqueeLine {
    fn draw(&self, tokens: &crate::theme::Tokens, offset: f32, running: bool) -> Element {
        let travel = travel(self.measured);
        let ink = self.style.ink.color(tokens);
        let line = self.style.size.px() * self.style.leading;
        let edge = space::PAD.fixed_px();
        let visible = self.width;
        // A copy at `x` in the row: its ink fades to nothing across the first `edge` px of the
        // visible span (once the line has moved) and the last `edge` px of it.
        let copy = |x: f32| {
            let percent = |at: f32| ((at - x) / self.measured.max(1.0) * 100.0).clamp(0.0, 100.0);
            let left_in = percent(edge);
            let right_out = percent(visible - edge).max(left_in);
            let end = percent(visible).max(right_out);
            let mut gradient = LinearGradient::new()
                .angle(270.0)
                .stop(GradientStop::new(ink.with_a(0), 0.0));
            if offset > 0.0 {
                gradient = gradient
                    .stop(GradientStop::new(ink.with_a(0), percent(0.0).min(left_in)))
                    .stop(GradientStop::new(ink, left_in));
            } else {
                gradient = gradient
                    .stop(GradientStop::new(ink, 0.0))
                    .stop(GradientStop::new(ink, left_in));
            }
            gradient = gradient
                .stop(GradientStop::new(ink, right_out))
                .stop(GradientStop::new(ink.with_a(0), end))
                .stop(GradientStop::new(ink.with_a(0), 100.0));
            let text: Element = match &self.runs {
                Some(runs) => run_paragraph(self.style, tokens, runs)
                    .max_lines(1)
                    .into_element(),
                None => self
                    .style
                    .label_filled(tokens, self.text.clone(), gradient)
                    .max_lines(1)
                    .into_element(),
            };
            rect()
                .position(Position::new_absolute().top(0.0).left(x))
                .child(text)
        };
        rect()
            .width(Size::px(visible))
            .height(Size::px(line))
            .child(copy(-offset))
            .maybe_child(running.then(|| copy(travel - offset)))
            .into_element()
    }
}

impl Component for MarqueeLine {
    fn render(&self) -> impl IntoElement {
        let tokens = use_tokens();
        self.draw(&tokens, self.offset.unwrap_or(0.0), false)
    }
}

/// A line running its cycle: a pass and the rest after it, driven by [`use_cycle`], so a
/// line that is not running costs no frames.
#[derive(PartialEq)]
struct MarqueeCycle {
    line: MarqueeLine,
}

impl Component for MarqueeCycle {
    fn render(&self) -> impl IntoElement {
        let tokens = use_tokens();
        let travel = travel(self.line.measured);
        let rest = DeskMotion::MarqueeRest.ms() as f32;
        let cycle = pass_ms(travel) + rest;
        let phase = use_cycle(cycle.round() as u64);
        self.line
            .draw(&tokens, offset_at(phase, travel, rest), true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pass_is_32_px_a_second_and_never_under_a_second() {
        assert_eq!(pass_ms(320.0), 10000.0);
        assert_eq!(pass_ms(10.0), 1000.0);
        assert_eq!(travel(100.0), 132.0);
    }

    /// The first copy moves for the whole pass and then holds at the start for the rest.
    #[test]
    fn the_line_moves_for_a_pass_then_rests() {
        let travel = 132.0;
        let pass = pass_ms(travel);
        let rest = 800.0;
        assert_eq!(offset_at(0.0, travel, rest), 0.0);
        let half = pass / 2.0 / (pass + rest);
        assert!((offset_at(half, travel, rest) - travel / 2.0).abs() < 1e-3);
        let resting = (pass + rest / 2.0) / (pass + rest);
        assert_eq!(offset_at(resting, travel, rest), 0.0);
    }
}
