//! A count that rolls: `AnimatedCount.qml`, the number of a badge, a notification indicator
//! and the OSD's percentage.
//!
//! The whole label slides out upwards (downwards when the count falls) while the new one rises
//! in, each fading, inside a clipped box as wide as the wider of the two and at least 16 px
//! tall. Unlike [`crate::motion::animated_number`], which rolls each changed digit of a clock
//! in its own column (`RollingNumber.qml`), a count turns over as one label, and a count that
//! moves by up to five steps through every value on the way: from 3 to 5 it shows 4, then 5,
//! each step taking `max(70, 180 / steps)` ms along out cubic. A bigger jump goes straight to
//! the new value in one 180 ms roll. Under reduced motion, and when two counts draw the same
//! label (everything over 99 is "99+"), it changes at once.

use std::cell::Cell;
use std::rc::Rc;

use freya::animation::Function;
use freya::prelude::*;

use crate::component::ComponentName;

use crate::controls::text_width;
use crate::motion::use_tween_with;
use crate::style::*;
use crate::surface::use_tokens;
use crate::typography::TextStyle;

/// A count of 1 to 99 shows as it is; more shows `99+` (`AnimatedCount.label`).
const CAP: i64 = 99;
/// The shortest and the whole time of a roll (`AnimatedCount.advance`).
const SHORTEST_MS: f32 = 70.0;
const TOTAL_MS: f32 = 180.0;
/// A change of more than this many goes straight to the new value.
const STEP_LIMIT: i64 = 5;

/// A rolling count showing `value`. Its text is [`DESK_TEXT_STRONG`] at 12 px
/// (`AnimatedCount.qml:48-52`) unless [`AnimatedCount::style`] says otherwise.
pub fn animated_count(value: i64) -> AnimatedCount {
    AnimatedCount {
        value,
        style: count_style(),
        format: label,
        labels: None,
        step_values: true,
        colour: None,
    }
}

/// The text of a count unless it says otherwise.
pub(super) fn count_style() -> TextStyle {
    TextStyle {
        size: TextSize::Dense,
        ..DESK_TEXT_STRONG
    }
}

/// `AnimatedCount.label`: the count, `99+` past 99.
pub(super) fn label(value: i64) -> String {
    if value > CAP {
        format!("{CAP}+")
    } else {
        value.to_string()
    }
}

/// See [`animated_count`].
#[derive(Clone)]
pub struct AnimatedCount {
    value: i64,
    style: TextStyle,
    format: fn(i64) -> String,
    labels: Option<Rc<[String]>>,
    step_values: bool,
    colour: Option<Color>,
}

impl PartialEq for AnimatedCount {
    fn eq(&self, other: &Self) -> bool {
        self.value == other.value
            && self.style == other.style
            && std::ptr::fn_addr_eq(self.format, other.format)
            && self.labels == other.labels
            && self.step_values == other.step_values
            && self.colour == other.colour
    }
}

impl AnimatedCount {
    /// The text style: the OSD's percentage is 20 px, a dock badge's 13 px bold.
    pub fn style(mut self, style: TextStyle) -> Self {
        self.style = style;
        self
    }

    /// How a count is written, instead of the number with `99+` over 99 (`formatter`). It
    /// must give the same text for the same count.
    pub fn format(mut self, format: fn(i64) -> String) -> Self {
        self.format = format;
        self
    }

    /// The count is an index into `labels` and the text is the label at it, `--` past the end: a formatter that names things
    /// (`InputSourceSelector.qml`: the layout's short name at its index). It replaces [`AnimatedCount::format`].
    pub fn labels(mut self, labels: impl Into<Rc<[String]>>) -> Self {
        self.labels = Some(labels.into());
        self
    }

    /// The text of `value`.
    fn text(&self, value: i64) -> String {
        match &self.labels {
            Some(labels) => usize::try_from(value)
                .ok()
                .and_then(|index| labels.get(index))
                .cloned()
                .unwrap_or_else(|| "--".to_owned()),
            None => (self.format)(value),
        }
    }

    /// Whether a count that moves by up to five passes through every value (the default);
    /// off, it goes straight to the new one (`stepValues`).
    pub fn step_values(mut self, step_values: bool) -> Self {
        self.step_values = step_values;
        self
    }

    /// The text colour as a resolved colour, for a card that computed its own ink (the lock
    /// screen's OSD is white whatever the theme says). The style's ink otherwise.
    pub fn colour(mut self, colour: Color) -> Self {
        self.colour = Some(colour);
        self
    }
}

/// One run of rolls: from the value the count showed to the value it settles on, in `steps`
/// rolls of `step_ms` each, starting at step `anchor` of the clock.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Run {
    from: i64,
    to: i64,
    steps: u32,
    step_ms: u64,
    anchor: f32,
}

impl Run {
    fn at_rest(value: i64) -> Self {
        Self {
            from: value,
            to: value,
            steps: 0,
            step_ms: 0,
            anchor: 0.0,
        }
    }

    /// The value shown after `k` whole rolls of this run.
    fn value_after(&self, k: u32) -> i64 {
        if k >= self.steps {
            self.to
        } else if self.steps == 1 {
            self.from
        } else {
            self.from + (self.to - self.from).signum() * i64::from(k)
        }
    }

    /// Where the run is when the clock reads `clock`: the value on show, the value rolling in
    /// and how far along out cubic the roll is.
    fn at(&self, clock: f32) -> (i64, i64, f32) {
        let along = (clock - self.anchor).clamp(0.0, self.steps as f32);
        let k = along.floor() as u32;
        let progress = Curve::OutCubic.at(along - k as f32);
        (self.value_after(k), self.value_after(k + 1), progress)
    }
}

impl Component for AnimatedCount {
    fn render(&self) -> impl IntoElement {
        let tokens = use_tokens();
        let run = use_state(|| Run::at_rest(self.value));
        // The clock counts rolls, one per unit, and runs linear: each unit is one out cubic
        // roll, so a count that steps through values rolls each of them in turn.
        let clock_now = use_hook(|| Rc::new(Cell::new(0.0_f32)));
        let current = *run.read();
        let target = current.anchor + current.steps as f32;
        let clock = use_tween_with(
            0.0,
            target,
            tokens.motion(current.step_ms * u64::from(current.steps)),
            Function::Linear,
        );
        clock_now.set(clock);

        let (value, step_values) = (self.value, self.step_values);
        let this = self.clone();
        let reduced = tokens.reduced_motion;
        use_side_effect_with_deps(&value, move |&value: &i64| {
            let mut run = run;
            let now = clock_now.get();
            let on_show = run.peek().at(now).0;
            if on_show == value {
                return;
            }
            // A change that draws the same text, or any change under reduced motion, is at once.
            if reduced || this.text(on_show) == this.text(value) {
                run.set(Run {
                    anchor: now,
                    ..Run::at_rest(value)
                });
                return;
            }
            let difference = value - on_show;
            let steps = if !step_values || difference.abs() > STEP_LIMIT {
                1
            } else {
                difference.unsigned_abs() as u32
            };
            let step_ms = (TOTAL_MS / difference.abs().max(1) as f32)
                .max(SHORTEST_MS)
                .round() as u64;
            run.set(Run {
                from: on_show,
                to: value,
                steps,
                step_ms,
                anchor: now.floor(),
            });
        });

        let (shown, coming, progress) = current.at(clock);
        let direction = if coming >= shown { 1.0 } else { -1.0 };
        let (shown_text, coming_text) = (self.text(shown), self.text(coming));
        let width = text_width(&shown_text, self.style).max(text_width(&coming_text, self.style));
        let height = IconSize::Control.px().max(self.style.line());
        let line = |text: String, offset: f32, opacity: f32| {
            rect()
                .position(Position::new_absolute().top(offset).left(0.0))
                .width(Size::px(width))
                .height(Size::px(height))
                .opacity(opacity)
                .tw(&tokens, &[center()])
                .child(
                    match self.colour {
                        Some(colour) => self.style.label_filled(&tokens, text, colour),
                        None => self.style.label(&tokens, text),
                    }
                    .max_lines(1),
                )
        };
        rect()
            .component("AnimatedCount")
            .width(Size::px(width))
            .height(Size::px(height))
            .tw(&tokens, &[clip()])
            .child(line(
                shown_text,
                -direction * progress * height,
                1.0 - progress,
            ))
            .maybe_child(
                (progress > 0.0)
                    .then(|| line(coming_text, direction * (1.0 - progress) * height, progress)),
            )
    }
}

/// Text whose digits roll (`RollingNumber.qml`): each run of digits is a number that rolls where it changes, the rest is
/// plain text.
pub fn rolling_text(text: &str, style: TextStyle) -> Element {
    let tokens = crate::surface::tokens_now();
    let mut row = rect().tw(&tokens, &[flex_row(), items(Align::Center)]);
    let mut rest = text;
    while !rest.is_empty() {
        let digits = rest.chars().take_while(char::is_ascii_digit).count();
        if digits > 0 {
            let (run, tail) = rest.split_at(digits);
            let value: f64 = run.parse().unwrap_or(0.0);
            row = row.child(
                crate::motion::animated_number(value)
                    .min_digits(digits)
                    .style(style)
                    .silent(),
            );
            rest = tail;
        } else {
            let other = rest
                .chars()
                .take_while(|c| !c.is_ascii_digit())
                .map(char::len_utf8)
                .sum();
            let (run, tail) = rest.split_at(other);
            row = row.child(style.label(&tokens, keep_trailing_space(run)));
            rest = tail;
        }
    }
    row.into_element()
}

/// A run of text with its trailing spaces made unbreakable: a line's width stops before a trailing space, so the gap between
/// "Mon " and the number after it would close up.
fn keep_trailing_space(run: &str) -> String {
    let kept = run.trim_end_matches(' ');
    let spaces = run.len() - kept.len();
    format!("{kept}{}", "\u{a0}".repeat(spaces))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_count_past_99_is_capped() {
        assert_eq!(label(7), "7");
        assert_eq!(label(99), "99");
        assert_eq!(label(100), "99+");
        assert_eq!(label(4000), "99+");
    }

    #[test]
    fn a_small_change_steps_through_every_value() {
        let run = Run {
            from: 3,
            to: 6,
            steps: 3,
            step_ms: 70,
            anchor: 0.0,
        };
        assert_eq!(run.at(0.0), (3, 4, 0.0));
        assert_eq!(run.at(1.0), (4, 5, 0.0));
        assert_eq!(run.at(2.5).0, 5);
        assert_eq!(run.at(3.0), (6, 6, 0.0));
        // Falling counts go down one at a time.
        let down = Run {
            from: 5,
            to: 3,
            steps: 2,
            step_ms: 90,
            anchor: 0.0,
        };
        assert_eq!(down.at(1.0).0, 4);
        assert_eq!(down.at(2.0).0, 3);
    }

    #[test]
    fn a_big_change_is_one_roll_straight_to_the_new_value() {
        let run = Run {
            from: 3,
            to: 40,
            steps: 1,
            step_ms: 180,
            anchor: 0.0,
        };
        assert_eq!(run.at(0.0), (3, 40, 0.0));
        assert_eq!(run.at(1.0).0, 40);
    }

    /// Each roll follows out cubic: three quarters of the way by the half.
    #[test]
    fn a_roll_runs_along_out_cubic() {
        let run = Run {
            from: 0,
            to: 1,
            steps: 1,
            step_ms: 180,
            anchor: 0.0,
        };
        let (_, _, progress) = run.at(0.5);
        assert!((progress - 0.875).abs() < 1e-6);
    }
}
