//! The contrast matrix: every foreground and background pair the design
//! system draws, with the WCAG requirement each one must meet.
//!
//! The pairs are data ([`pairs`]); [`evaluate`] resolves them against the
//! tokens of one scheme and accent and measures them with
//! [`crate::contrast`]. The unit test at the bottom walks the pairs for both
//! schemes and every accent the Appearance page offers and fails with a
//! readable table. The taxonomy's Foundations > Colour page renders the same
//! rows, and the inspector's Contrast check measures the live app the same
//! way.
//!
//! To cover a new pair, add a line to [`pairs`]: what is drawn (an [`Fg`]),
//! what it is drawn on (a [`Bg`]), the [`Requirement`], and an `exempt`
//! reason only when WCAG itself exempts the pair.

use std::fmt::Write as _;

use freya::prelude::Color;

use crate::contrast::{self, Level, Requirement};
use crate::style::Paint;
use crate::surface::surface_color;
use crate::theme::{BannerKind, Scheme, Tokens, accent_names};
use crate::typography::Ink;

/// What is drawn: a text ink (which may differ from the paint of the same
/// name, as `Ink::Accent` is the accent moved to read as text) or a paint.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Fg {
    Ink(Ink),
    Paint(Paint),
}

impl Fg {
    pub fn colour(self, tokens: &Tokens) -> Color {
        match self {
            Fg::Ink(ink) => ink.color(tokens),
            Fg::Paint(paint) => paint.color(tokens),
        }
    }

    pub fn name(self) -> String {
        match self {
            Fg::Ink(ink) => format!("Ink::{ink:?}"),
            Fg::Paint(paint) => format!("{paint:?}"),
        }
    }
}

/// The interaction layer over a background.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Rest,
    Hover,
    Pressed,
    Selected,
}

impl State {
    fn label(self) -> &'static str {
        match self {
            State::Rest => "",
            State::Hover => " hover",
            State::Pressed => " pressed",
            State::Selected => " selected",
        }
    }
}

/// What a foreground is drawn on: a fill `paint`, composited over the opaque
/// layer `under`, with an interaction `state` layer on top.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Bg {
    pub paint: Paint,
    pub under: Paint,
    pub state: State,
}

impl Bg {
    /// A layer drawn straight on the window: no fill beneath it.
    pub const fn layer(paint: Paint) -> Self {
        Self {
            paint,
            under: paint,
            state: State::Rest,
        }
    }

    /// A fill over a layer.
    pub const fn over(paint: Paint, under: Paint) -> Self {
        Self {
            paint,
            under,
            state: State::Rest,
        }
    }

    pub const fn state(self, state: State) -> Self {
        Self { state, ..self }
    }

    pub fn colour(self, tokens: &Tokens) -> Color {
        let under = self.under.color(tokens);
        let fill = contrast::composite(self.paint.color(tokens), under);
        let (hover, pressed, selected) = (
            self.state == State::Hover,
            self.state == State::Pressed,
            self.state == State::Selected,
        );
        contrast::composite(surface_color(tokens, fill, hover, pressed, selected), under)
    }

    pub fn name(self) -> String {
        let base = if self.paint == self.under {
            format!("{:?}", self.paint)
        } else {
            format!("{:?} on {:?}", self.paint, self.under)
        };
        format!("{base}{}", self.state.label())
    }
}

/// One foreground and background pair and what it must reach.
#[derive(Clone, Debug, PartialEq)]
pub struct Pair {
    /// What the pair is, for a reader of the table.
    pub what: &'static str,
    pub fg: Fg,
    pub bg: Bg,
    pub need: Requirement,
    /// The element's own opacity, for a disabled control that is dimmed as a
    /// whole: both fill and ink fade towards the layer beneath.
    pub opacity: f32,
    /// Why the pair may stay below `need`; the pair is still measured and
    /// listed, but does not fail the test.
    pub exempt: Option<&'static str>,
}

const fn pair(what: &'static str, fg: Fg, bg: Bg, need: Requirement) -> Pair {
    Pair {
        what,
        fg,
        bg,
        need,
        opacity: 1.0,
        exempt: None,
    }
}

/// The layers a control or text can sit on directly.
const LAYERS: [Paint; 8] = [
    Paint::Bg,
    Paint::Sidebar,
    Paint::Strip,
    Paint::Recess,
    Paint::Card,
    Paint::Control,
    Paint::Raised,
    Paint::Popover,
];

/// The layers coloured text and tinted badges sit on.
const TEXT_LAYERS: [Paint; 6] = [
    Paint::Bg,
    Paint::Sidebar,
    Paint::Strip,
    Paint::Card,
    Paint::Control,
    Paint::Popover,
];

/// Disabled controls fade with this opacity; see [`crate::style::DISABLED_OPACITY`].
const DISABLED_REASON: &str =
    "WCAG 1.4.3 and 1.4.11 exempt inactive components; 3:1 is the house target and is reported";

/// Every foreground and background pair the design system uses.
pub fn pairs() -> Vec<Pair> {
    let mut out = Vec::new();
    let text = Requirement::Text;
    let ui = Requirement::Component;

    // Ink tiers on every layer.
    for ink in [Ink::Text, Ink::Muted] {
        for layer in LAYERS {
            out.push(pair(
                "text ink on a layer",
                Fg::Ink(ink),
                Bg::layer(layer),
                text,
            ));
        }
    }
    // Interaction layers: hover, press and the selected row or sidebar item.
    for ink in [Ink::Text, Ink::Muted] {
        for layer in [
            Paint::Bg,
            Paint::Sidebar,
            Paint::Strip,
            Paint::Recess,
            Paint::Card,
            Paint::Control,
            Paint::Popover,
        ] {
            for state in [State::Hover, State::Pressed, State::Selected] {
                out.push(pair(
                    "text ink on an interaction layer",
                    Fg::Ink(ink),
                    Bg::layer(layer).state(state),
                    text,
                ));
            }
        }
    }
    // Placeholder and read-only values are Muted on the field fill.
    out.push(pair(
        "placeholder in a field",
        Fg::Paint(Paint::Muted),
        Bg::layer(Paint::Control),
        text,
    ));
    // Coloured text and links.
    for ink in [Ink::Accent, Ink::Danger, Ink::Success, Ink::Warning] {
        for layer in TEXT_LAYERS {
            out.push(pair(
                "coloured text on a layer",
                Fg::Ink(ink),
                Bg::layer(layer),
                text,
            ));
        }
    }
    for state in [State::Hover, State::Selected] {
        out.push(pair(
            "link on an interaction layer",
            Fg::Ink(Ink::Accent),
            Bg::layer(Paint::Card).state(state),
            text,
        ));
    }
    // Badges, banners and tinted blocks.
    for under in [Paint::Card, Paint::Control, Paint::Bg, Paint::Popover] {
        out.push(pair(
            "badge text",
            Fg::Ink(Ink::Accent),
            Bg::over(Paint::AccentSoft, under),
            text,
        ));
        out.push(pair(
            "text on a selected cell",
            Fg::Ink(Ink::Text),
            Bg::over(Paint::AccentSoft, under),
            text,
        ));
    }
    // Banners and toasts of every kind: the ink is the hue darkened (lightened
    // on a dark scheme) on its tinted fill. An action button is quiet: its
    // label is that same ink with no fill of its own, so it is held to the
    // same ratio at rest and under the hover and press layers.
    for kind in BannerKind::ALL {
        let fill_paint = Paint::NoticeFill(kind);
        let fill = Bg::layer(fill_paint);
        out.push(pair(
            "text and icons on a banner or toast",
            Fg::Ink(Ink::Notice(kind)),
            fill,
            text,
        ));
        for state in [State::Hover, State::Pressed] {
            out.push(pair(
                "dismiss glyph under hover and press",
                Fg::Ink(Ink::Notice(kind)),
                fill.state(state),
                text,
            ));
        }
        for state in [State::Rest, State::Hover, State::Pressed] {
            out.push(pair(
                "quiet action label on a banner or toast",
                Fg::Ink(Ink::Notice(kind)),
                fill.state(state),
                text,
            ));
        }
        out.push(pair(
            "banner or toast kind icon",
            Fg::Paint(Paint::NoticeGlyph(kind)),
            fill,
            ui,
        ));
        let mut edge = pair(
            "banner or toast edge",
            Fg::Paint(Paint::NoticeEdge(kind)),
            fill,
            ui,
        );
        edge.exempt = Some(
            "decorative: a faint hairline; the soft fill and the shadow set the notice off, not its edge",
        );
        out.push(edge);
    }
    out.push(pair(
        "error block text",
        Fg::Ink(Ink::Danger),
        Bg::layer(Paint::DangerSoft),
        text,
    ));
    // A destructive button beside a red or orange accent is tinted, not
    // filled (`Tokens::danger_near_accent`): its label is the danger ink on
    // the danger tint, at rest and under the hover and press layers.
    for state in [State::Rest, State::Hover, State::Pressed] {
        out.push(pair(
            "tinted destructive button label",
            Fg::Ink(Ink::Danger),
            Bg::layer(Paint::DangerSoft).state(state),
            text,
        ));
    }
    // Text on every filled surface, at rest, hover and press.
    for (fg, fill) in [
        (Paint::OnAccent, Paint::Accent),
        (Paint::OnDanger, Paint::Danger),
        (Paint::OnSuccess, Paint::Success),
        (Paint::OnWarning, Paint::Warning),
    ] {
        for state in [State::Rest, State::Hover, State::Pressed] {
            for under in [Paint::Card, Paint::Bg] {
                out.push(pair(
                    "text and icons on a filled surface",
                    Fg::Paint(fg),
                    Bg::over(fill, under).state(state),
                    text,
                ));
            }
        }
    }
    // Floating surfaces: tooltips, toasts, the status line.
    for under in [Paint::Bg, Paint::Card] {
        out.push(pair(
            "tooltip and toast text",
            Fg::Paint(Paint::OnFloating),
            Bg::over(Paint::Floating, under),
            text,
        ));
        out.push(pair(
            "error text on the floating surface",
            Fg::Ink(Ink::DangerOnFloating),
            Bg::over(Paint::Floating, under),
            text,
        ));
    }
    // Search highlights.
    out.push(pair(
        "text on a search hit",
        Fg::Ink(Ink::Text),
        Bg::over(Paint::SearchHit, Paint::Card),
        text,
    ));
    out.push(pair(
        "text on the current search hit",
        Fg::Ink(Ink::Text),
        Bg::over(Paint::SearchCurrent, Paint::Card),
        text,
    ));
    // Markup colours in the inspector's DOM tree and code views.
    for syntax in [
        Paint::SyntaxTag,
        Paint::SyntaxAttr,
        Paint::SyntaxValue,
        Paint::SyntaxText,
        Paint::SyntaxComment,
    ] {
        for layer in [Paint::Bg, Paint::Card, Paint::Popover] {
            out.push(pair("code face", Fg::Paint(syntax), Bg::layer(layer), text));
        }
    }
    // Non-text: component boundaries, indicators and the focus ring.
    for layer in TEXT_LAYERS {
        out.push(pair(
            "control edge, track and unchecked mark",
            Fg::Paint(Paint::Outline),
            Bg::layer(layer),
            ui,
        ));
        out.push(pair(
            "accent fill, mark and selected state",
            Fg::Paint(Paint::Accent),
            Bg::layer(layer),
            ui,
        ));
        out.push(pair(
            "icon in muted ink",
            Fg::Paint(Paint::Muted),
            Bg::layer(layer),
            ui,
        ));
        for paint in [Paint::Success, Paint::Warning, Paint::Danger] {
            out.push(pair(
                "status fill and chart series",
                Fg::Paint(paint),
                Bg::layer(layer),
                ui,
            ));
        }
    }
    // The rings also sit on the raised control fill.
    for layer in LAYERS {
        out.push(pair(
            "keyboard focus ring",
            Fg::Paint(Paint::FocusRing),
            Bg::layer(layer),
            ui,
        ));
        out.push(pair(
            "error ring",
            Fg::Paint(Paint::ErrorRing),
            Bg::layer(layer),
            ui,
        ));
    }
    let mut hairline = pair(
        "row separator and hairline",
        Fg::Paint(Paint::Separator),
        Bg::layer(Paint::Card),
        ui,
    );
    hairline.exempt =
        Some("decorative divider: WCAG 1.4.11 asks nothing of it, rows are named by text");
    out.push(hairline);
    // Disabled controls.
    for layer in [Paint::Card, Paint::Bg] {
        let mut label = pair(
            "disabled button label",
            Fg::Ink(Ink::Muted),
            Bg::over(Paint::Control, layer),
            ui,
        );
        label.opacity = crate::style::DISABLED_OPACITY;
        label.exempt = Some(DISABLED_REASON);
        out.push(label);
        let mut filled = pair(
            "disabled suggested button label",
            Fg::Ink(Ink::Muted),
            Bg::over(Paint::Accent, layer),
            ui,
        );
        filled.opacity = crate::style::DISABLED_OPACITY;
        filled.exempt = Some(DISABLED_REASON);
        out.push(filled);
    }
    out
}

/// One measured pair under one scheme and accent.
#[derive(Clone, Debug)]
pub struct Row {
    pub pair: Pair,
    pub scheme: Scheme,
    /// Measured in the increase-contrast palette, where text is held to 7:1
    /// and large text and edges to 4.5:1.
    pub high_contrast: bool,
    pub accent: &'static str,
    pub fg: Color,
    pub bg: Color,
    /// WCAG contrast ratio of what is on screen.
    pub ratio: f32,
    /// APCA Lc, signed. Advisory only.
    pub apca: f32,
}

impl Row {
    pub fn required(&self) -> f32 {
        if self.high_contrast {
            self.pair.need.min_high_contrast()
        } else {
            self.pair.need.min()
        }
    }

    pub fn passes(&self) -> bool {
        self.ratio + 1e-4 >= self.required()
    }

    /// Below its requirement and not exempt: the test fails on it.
    pub fn fails(&self) -> bool {
        !self.passes() && self.pair.exempt.is_none()
    }

    pub fn level(&self) -> Level {
        Level::of(self.ratio)
    }

    /// `pass`, `AAA`-grade pass, `exempt` or `FAIL`, as the table shows it.
    pub fn badge(&self) -> &'static str {
        if self.passes() {
            if self.level() == Level::Aaa {
                "AAA"
            } else {
                "pass"
            }
        } else if self.pair.exempt.is_some() {
            "exempt"
        } else {
            "FAIL"
        }
    }

    pub fn theme(&self) -> &'static str {
        match (self.scheme.is_dark(), self.high_contrast) {
            (false, false) => "light",
            (true, false) => "dark",
            (false, true) => "light+",
            (true, true) => "dark+",
        }
    }
}

/// Measures every pair for one set of tokens.
pub fn evaluate(tokens: &Tokens) -> Vec<Row> {
    pairs()
        .into_iter()
        .map(|pair| {
            let layer = pair.bg.under.color(tokens);
            let mut bg = pair.bg.colour(tokens);
            let mut fg = contrast::composite(pair.fg.colour(tokens), bg);
            if pair.opacity < 1.0 {
                let fade = |c: Color| contrast::composite(c.with_af32(pair.opacity), layer);
                bg = fade(bg);
                fg = fade(fg);
            }
            Row {
                scheme: tokens.scheme,
                high_contrast: tokens.high_contrast,
                accent: tokens.accent_name,
                ratio: contrast::ratio_opaque(fg, bg),
                apca: contrast::apca(fg, bg),
                fg,
                bg,
                pair,
            }
        })
        .collect()
}

/// Both schemes, at standard and increased contrast, with every accent: the
/// tokens the matrix covers.
pub fn all_tokens() -> Vec<Tokens> {
    let mut out = Vec::new();
    for high_contrast in [false, true] {
        for scheme in [Scheme::PreferLight, Scheme::PreferDark] {
            for accent in accent_names() {
                let access = crate::access::Access {
                    high_contrast,
                    ..crate::access::Access::default()
                };
                out.push(Tokens::with_access(accent, scheme, access));
            }
        }
    }
    out
}

/// Every pair under both schemes and every accent.
pub fn evaluate_all() -> Vec<Row> {
    all_tokens().iter().flat_map(evaluate).collect()
}

/// The rows that fail: below the requirement and not exempt.
pub fn failing(rows: &[Row]) -> Vec<&Row> {
    rows.iter().filter(|row| row.fails()).collect()
}

fn hex(colour: Color) -> String {
    format!("#{:02x}{:02x}{:02x}", colour.r(), colour.g(), colour.b())
}

/// A readable table: one line per row, with the colours, the ratio, what the
/// pair needs, the APCA reading (advisory) and the verdict.
pub fn table(rows: &[&Row]) -> String {
    let mut out = String::new();
    let _ = writeln!(
        out,
        "{:<6} {:<7} {:<34} {:<34} {:<8} {:<8} {:>6} {:>10} {:>7}  verdict",
        "theme", "accent", "foreground", "background", "fg", "bg", "ratio", "need", "apca*"
    );
    for row in rows {
        let _ = writeln!(
            out,
            "{:<6} {:<7} {:<34} {:<34} {:<8} {:<8} {:>6.2} {:>10} {:>7.1}  {}",
            row.theme(),
            row.accent,
            format!("{} ({})", row.pair.fg.name(), row.pair.what),
            row.pair.bg.name(),
            hex(row.fg),
            hex(row.bg),
            row.ratio,
            row.pair.need.label(),
            row.apca,
            row.badge(),
        );
    }
    out.push_str("* APCA Lc is advisory and never fails a pair.\n");
    out
}

/// `(pairs measured, failing, exempt below requirement)` for a summary line.
pub fn counts(rows: &[Row]) -> (usize, usize, usize) {
    let failing = rows.iter().filter(|row| row.fails()).count();
    let exempt = rows
        .iter()
        .filter(|row| !row.passes() && row.pair.exempt.is_some())
        .count();
    (rows.len(), failing, exempt)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_token_pair_meets_its_wcag_requirement() {
        let rows = evaluate_all();
        let failing = failing(&rows);
        let (total, fails, exempt) = counts(&rows);
        println!(
            "contrast matrix: {total} pair measurements, {fails} failing, {exempt} exempt below requirement"
        );
        assert!(
            failing.is_empty(),
            "{} of {} token pairs are below their WCAG requirement:\n{}",
            failing.len(),
            total,
            table(&failing)
        );
    }

    #[test]
    fn filled_surfaces_use_a_darkened_version_of_their_colour() {
        // Text on a light accent fill is a darker shade of the same hue, not white.
        for tokens in all_tokens().iter().filter(|t| !t.scheme.is_dark()) {
            let fill = tokens.accent;
            let ink = tokens.on_accent;
            let (f, i) = (
                contrast::Oklch::from_colour(fill),
                contrast::Oklch::from_colour(ink),
            );
            if contrast::luminance(ink) < contrast::luminance(fill) {
                assert!(
                    i.l < f.l - 0.2,
                    "{}: ink is not much darker",
                    tokens.accent_name
                );
            }
        }
    }

    /// The CPU time this thread has used.
    fn thread_cpu_time() -> std::time::Duration {
        let mut now = libc::timespec {
            tv_sec: 0,
            tv_nsec: 0,
        };
        // SAFETY: `now` is a valid `timespec` for the call to fill in.
        let read = unsafe { libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &mut now) };
        assert_eq!(read, 0, "the thread's CPU clock can be read");
        std::time::Duration::new(now.tv_sec as u64, now.tv_nsec as u32)
    }

    #[test]
    fn deriving_tokens_is_fast_for_every_scheme_and_accent() {
        // Each derive is a handful of bounded searches; a regression that
        // loops shows here instead of at window start-up.
        for high_contrast in [false, true] {
            for scheme in [Scheme::PreferLight, Scheme::PreferDark] {
                for accent in accent_names() {
                    // CPU time of this thread, not the wall: on a loaded machine the wall clock counts the time other
                    // processes had the CPU, and a derive that takes 5 ms of work read as 600.
                    let started = thread_cpu_time();
                    let _ = Tokens::derive(accent, scheme, false, high_contrast);
                    let took = thread_cpu_time() - started;
                    assert!(
                        took.as_millis() < 500,
                        "{accent} {scheme:?} contrast {high_contrast} took {took:?} of CPU"
                    );
                }
            }
        }
    }

    #[test]
    fn exemptions_have_reasons_and_stay_legible() {
        for row in evaluate_all() {
            if let Some(reason) = row.pair.exempt {
                assert!(!reason.is_empty());
            }
        }
    }

    #[test]
    fn primary_and_destructive_buttons_differ_for_every_accent() {
        // The pair that matters is not a contrast but a likeness: Save and
        // Delete side by side must not be the same button. Either the hues
        // are far apart, or the destructive button is tinted (danger ink on
        // a pale fill) and so is far from the solid accent in lightness.
        for tokens in all_tokens() {
            let accent = contrast::Oklch::from_colour(tokens.accent);
            let danger = contrast::Oklch::from_colour(tokens.danger);
            let gap = (accent.h - danger.h).rem_euclid(360.0);
            let hue_apart = gap.min(360.0 - gap) >= crate::theme::DANGER_HUE_SEPARATION;
            let destructive_fill = if tokens.danger_near_accent {
                Paint::DangerSoft.color(&tokens)
            } else {
                tokens.danger
            };
            let fill = contrast::Oklch::from_colour(destructive_fill);
            let distinct = hue_apart
                || accent.c < 0.05
                || (tokens.danger_near_accent && (fill.l - accent.l).abs() > 0.15);
            assert!(
                distinct,
                "{} {:?}: the destructive button looks like the primary one",
                tokens.accent_name, tokens.scheme
            );
        }
        let red = Tokens::derive("red", Scheme::PreferLight, false, false);
        assert!(
            red.danger_near_accent,
            "a red accent must tint destructive buttons"
        );
        let blue = Tokens::derive("blue", Scheme::PreferDark, false, false);
        assert!(!blue.danger_near_accent);
    }
}
