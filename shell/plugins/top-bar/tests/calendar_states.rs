//! The calendar agenda's states, drawn into pixels by the embed host at 1x in both schemes (`CalendarPopup.qml`: `emptyAgenda`, a
//! compact `StateMessage`): a 16 px glyph, or a spinner while loading, left of left-aligned text, the whole block centred in the
//! 144 px card, which keeps 12 px from the card's edge to the glyph. A message that stands for the whole card, centred and
//! stacked with the glyph above the text, is the other treatment of `StateMessage` and is not this one.

use bingux_shell_top_bar::calendar_state::Source;
use bingux_ui::embed::Scheme;

mod common;
use common::Calendar;

/// The agenda card inside the popup, as the layout puts it: the card's 1 px edge and the popup's 16 px padding in from the popup's
/// sides, 350 px wide and 144 px high, under the date heading (52 px), the month card (338 px) and the agenda heading (44 px), each
/// followed by a 16 px gap (`ui::calendar::size`).
const EDGE: usize = 1;
const POPUP_PAD: usize = 16;
const CARD_X: usize = EDGE + POPUP_PAD;
const CARD_WIDTH: usize = 384 - 2 * CARD_X;
const CARD_HEIGHT: usize = 144;
const CARD_TOP: usize = EDGE + POPUP_PAD + (52 + 16) + (338 + 16) + (44 + 16);

/// How far a pixel's three channels, added up, differ from the card's own colour for it to count as drawn.
const INK: i32 = 90;

/// A run of consecutive rows or columns, as the first and the last index.
type Run = (usize, usize);

/// Runs of `true`, joined when fewer than `gap` flags apart.
fn runs(flags: &[bool], gap: usize) -> Vec<Run> {
    let mut found: Vec<Run> = Vec::new();
    for (at, _) in flags.iter().enumerate().filter(|(_, set)| **set) {
        match found.last_mut() {
            Some(last) if at - last.1 <= gap => last.1 = at,
            _ => found.push((at, at)),
        }
    }
    found
}

/// What the card shows, measured in the card's own pixels.
struct Measured {
    glyph: Run,
    glyph_rows: Run,
    /// The text's columns, and each line's rows.
    text: Run,
    lines: Vec<Run>,
    /// How far the strongest pixel of the glyph and of each line differs from the card's colour, and the glyph's colour there.
    glyph_peak: ([i32; 3], i32),
    line_peaks: Vec<i32>,
}

fn measure(calendar: &Calendar) -> Measured {
    let (width, _) = calendar.size();
    let at = |x: usize, y: usize| {
        let i = ((CARD_TOP + y) * width + CARD_X + x) * 4;
        [
            i32::from(calendar.pixels[i]),
            i32::from(calendar.pixels[i + 1]),
            i32::from(calendar.pixels[i + 2]),
        ]
    };
    let ground = at(24, 8);
    let away = |x: usize, y: usize| {
        let pixel = at(x, y);
        (0..3).map(|c| (pixel[c] - ground[c]).abs()).sum::<i32>()
    };
    // The card's edge and its rounded corners are not what is looked at.
    let (x0, x1, y0, y1) = (4, CARD_WIDTH - 4, 4, CARD_HEIGHT - 4);
    let drawn = |x, y| away(x, y) > INK;
    let columns: Vec<bool> = (0..CARD_WIDTH)
        .map(|x| (x0..x1).contains(&x) && (y0..y1).any(|y| drawn(x, y)))
        .collect();
    let across = runs(&columns, 6);
    assert_eq!(
        across.len(),
        2,
        "a glyph and a block of text, left to right ({across:?})"
    );
    let (glyph, text) = (across[0], across[1]);
    let rows_in = |run: Run| -> Vec<bool> {
        (0..CARD_HEIGHT)
            .map(|y| (y0..y1).contains(&y) && (run.0..=run.1).any(|x| drawn(x, y)))
            .collect()
    };
    let glyph_rows = runs(&rows_in(glyph), 2);
    assert_eq!(
        glyph_rows.len(),
        1,
        "the glyph is one shape ({glyph_rows:?})"
    );
    let lines = runs(&rows_in(text), 3);
    let peak = |columns: Run, rows: Run| {
        let mut best = ([0; 3], 0);
        for y in rows.0..=rows.1 {
            for x in columns.0..=columns.1 {
                let away = away(x, y);
                if away > best.1 {
                    best = (at(x, y), away);
                }
            }
        }
        best
    };
    Measured {
        glyph,
        glyph_rows: glyph_rows[0],
        text,
        glyph_peak: peak(glyph, glyph_rows[0]),
        line_peaks: lines.iter().map(|line| peak(text, *line).1).collect(),
        lines,
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Look {
    Neutral,
    Danger,
}

/// The four states of the agenda: the source's flags, how many lines of text it shows and in which tone.
fn states() -> [(&'static str, Source, usize, Look); 4] {
    [
        (
            "loading",
            Source {
                loading: true,
                ..Source::default()
            },
            1,
            Look::Neutral,
        ),
        (
            "error",
            Source {
                error: true,
                ..Source::default()
            },
            2,
            Look::Danger,
        ),
        (
            "no-events",
            Source {
                available: true,
                ..Source::default()
            },
            2,
            Look::Neutral,
        ),
        ("no-calendar", Source::default(), 2, Look::Neutral),
    ]
}

#[test]
fn an_empty_agenda_is_a_row_with_the_glyph_left_of_left_aligned_text() {
    for (scheme, name) in [(Scheme::PreferDark, "dark"), (Scheme::PreferLight, "light")] {
        for (state, source, lines, look) in states() {
            let calendar = Calendar::with(source, scheme);
            calendar.save(&format!("agenda-{state}-{name}"));
            let m = measure(&calendar);
            let report = format!(
                "{state} in {name}: glyph columns {:?} rows {:?}, text columns {:?}, lines {:?}, peaks glyph {:?} lines {:?}",
                m.glyph, m.glyph_rows, m.text, m.lines, m.glyph_peak, m.line_peaks
            );
            // The spinner is a comet that turns: only the glyphs that stand still are measured for their box and their colour.
            let turns = state == "loading";
            if !turns {
                // 12 px from the card's edge to the glyph's box, the glyph 16 px wide and drawn inside it.
                assert!(
                    (12..=15).contains(&m.glyph.0),
                    "the glyph keeps 12 px from the edge: {report}"
                );
                assert!(
                    (10..=16).contains(&(m.glyph.1 - m.glyph.0 + 1)),
                    "the glyph is 16 px wide: {report}"
                );
                // The glyph hangs from the top of the text (`Qt.AlignTop`).
                assert!(
                    m.glyph_rows.0.abs_diff(m.lines[0].0) <= 4,
                    "the glyph is level with the first line: {report}"
                );
                let [red, green, blue] = m.glyph_peak.0;
                match look {
                    // The error's glyph is the danger red; the others' is the muted grey of the text.
                    Look::Danger => assert!(
                        red - green.max(blue) > 40,
                        "the glyph is in the danger colour: {report}"
                    ),
                    Look::Neutral => assert!(
                        (red - blue).abs() <= 40 && (red - green).abs() <= 40,
                        "the glyph is muted: {report}"
                    ),
                }
            }
            // The text starts one gap (8 px) after the glyph's box, which ends 28 px in: aligned to the left there, not centred.
            assert!(
                (35..=40).contains(&m.text.0),
                "the text starts 8 px after the glyph: {report}"
            );
            assert_eq!(m.lines.len(), lines, "the lines of text: {report}");
            // The block is centred in the card.
            let last = m.lines.last().expect("a line");
            let first = if turns {
                m.lines[0].0
            } else {
                m.glyph_rows.0.min(m.lines[0].0)
            };
            let end = if turns {
                last.1
            } else {
                m.glyph_rows.1.max(last.1)
            };
            assert!(
                ((first + end) / 2).abs_diff(CARD_HEIGHT / 2) <= 6,
                "the block is centred in the card: {report}"
            );
            // A compact neutral title is muted like the detail under it; a danger title is the text ink.
            if lines == 2 {
                let (title, detail) = (m.line_peaks[0], m.line_peaks[1]);
                match look {
                    Look::Danger => assert!(
                        title > detail + 40,
                        "the danger title is brighter than the detail: {report}"
                    ),
                    Look::Neutral => assert!(
                        (title - detail).abs() <= 70,
                        "the neutral title is as muted as the detail: {report}"
                    ),
                }
            }
        }
    }
}
