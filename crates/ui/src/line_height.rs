//! The height of one line of text, from the face's own metrics, by the rule Qt Quick uses for a QML `Text`.
//!
//! The QML shell draws its text with Qt, so a line there has the height Qt gives it, and every box the shell sizes round a
//! line, every pitch between wrapped lines and every row of text follows from it. Qt's rule, read in Qt 6.9.3 (the version
//! the QML shell is built against), is:
//!
//! 1. A face's ascent and descent come from its `hhea` table, which the `OS/2` table overrides: the typographic pair when the
//!    face sets `USE_TYPO_METRICS` (`fsSelection` bit 7), else the Windows pair. Each is `font units * pixel size / units
//!    per em`, and is held as a `QFixed`, a 26.6 fixed point number, made by truncating (`qfontengine.cpp`
//!    `processHheaTable` and `processOS2Table`, `qfixed_p.h:35`). The face's `lineGap` is not part of a line: a `Text` never asks
//!    for the leading to be included.
//! 2. Qt rounds the ascent and the descent to whole pixels only for an engine that cannot place glyphs at fractional
//!    positions (`qfontengine.cpp`, `initializeHeightMetrics`, the `supportsSubPixelPositions()` branch). A Quick `Text`
//!    with the default render type lays out with design metrics, and `QFontEngineFT::supportsHorizontalSubPixelPositions`
//!    is then true (`qfontengine_ft.cpp:2469`), so they stay as they are.
//! 3. A line is `ascent + descent`, rounded up to a whole pixel (`QScriptLine::height`, `qtextengine_p.h:342`;
//!    `QTextLine::height`, `qtextlayout.cpp:1524`, `.ceil()` of the `QFixed` sum).
//! 4. A QML `Text` advances each line by that height times `lineHeight` when the line height mode is proportional, the
//!    default (`QQuickTextPrivate::setLineGeometry`, `qquicktext.cpp:1291`; `QQuickTextLine::setHeight`, `qquicktext.cpp:711`).
//!    So a proportional `lineHeight` multiplies the whole-pixel natural height and is not rounded again.
//! 5. The glyphs sit at the top of that pitch: the line is placed at the running height (`line.setPosition(.., height)`) and
//!    its baseline is the ascent below that, so what a `lineHeight` above 1 adds is under the text, line by line. The text
//!    engine of the port (a Skia paragraph with a `height`, which has no half leading) spreads the same pitch over the ascent
//!    and the descent in their proportion, so its baseline is lower than Qt's by [`skia_lift`]: a paragraph is drawn that
//!    much higher to stand where the QML text stands, and its box, which is the pitch times the lines in both, stays.
//!
//! A QML `Text` in Adwaita Sans (hhea and OS/2 typographic: ascent 1984, descent 494 over 2048 units) measures 16, 17 and
//! 19 px per line at 13, 14 and 15 px, and 22, 25 and 30 at 18, 20 and 24 px: this rule. A font size times
//! 1.21 (15.73, 16.94, 18.15) is what the lines had before, and put every line up to 0.85 px off the Qt text it stands for.
//!
//! [`natural_line`] is the one place that computes it. The face is read once for the process; a size is two multiplications.

use std::sync::Arc;

use freya::engine::prelude::{FontMgr, FontStyle};

use crate::computed::Computed;

/// A line's height as a multiple of the size, when no face can be read at all (not even the system's default): the middle
/// of what sans faces have. Never reached on a machine that has a font.
const LAST_RESORT_LINE_PER_EM: f32 = 1.2;

/// The same for the ascent, the part of that line above the baseline.
const LAST_RESORT_ASCENT_PER_EM: f32 = 0.95;

const USE_TYPO_METRICS: u16 = 1 << 7;

/// The vertical metrics of a face that Qt reads, in the face's font units.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct FaceLines {
    units_per_em: u16,
    /// Above the baseline, positive.
    ascent: i32,
    /// Below the baseline, positive.
    descent: i32,
}

fn u16_at(bytes: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_be_bytes(bytes.get(at..at + 2)?.try_into().ok()?))
}

fn i16_at(bytes: &[u8], at: usize) -> Option<i16> {
    Some(i16::from_be_bytes(bytes.get(at..at + 2)?.try_into().ok()?))
}

fn u32_at(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes(bytes.get(at..at + 4)?.try_into().ok()?))
}

/// The bytes of the sfnt table `tag` in a font file (the first face of a collection).
fn table<'a>(font: &'a [u8], tag: &[u8; 4]) -> Option<&'a [u8]> {
    let base = if font.get(..4)? == b"ttcf" {
        u32_at(font, 12)? as usize
    } else {
        0
    };
    let count = usize::from(u16_at(font, base + 4)?);
    (0..count).find_map(|index| {
        let record = base + 12 + 16 * index;
        if font.get(record..record + 4)? != tag {
            return None;
        }
        let offset = u32_at(font, record + 8)? as usize;
        let length = u32_at(font, record + 12)? as usize;
        font.get(offset..offset.checked_add(length)?)
    })
}

impl FaceLines {
    /// Qt's `processHheaTable`, then `processOS2Table` over it, from the three tables' bytes. `None` when the face has
    /// neither a usable `hhea` nor a usable `OS/2` pair: Qt then asks FreeType for the (hinted) metrics, which this does
    /// not model.
    fn from_tables(head: &[u8], hhea: Option<&[u8]>, os2: Option<&[u8]>) -> Option<Self> {
        let units_per_em = u16_at(head, 18).filter(|units| *units > 0)?;
        let mut metrics = None;
        if let Some(hhea) = hhea {
            let (ascent, descent) = (i16_at(hhea, 4)?, i16_at(hhea, 6)?);
            // "Some fonts may have invalid HHEA data": both zero is skipped.
            if ascent != 0 || descent != 0 {
                metrics = Some((i32::from(ascent), -i32::from(descent)));
            }
        }
        if let Some(os2) = os2.filter(|os2| os2.len() >= 78) {
            let selection = u16_at(os2, 62)?;
            let (ascent, descent) = if selection & USE_TYPO_METRICS != 0 {
                (i32::from(i16_at(os2, 68)?), -i32::from(i16_at(os2, 70)?))
            } else {
                (i32::from(u16_at(os2, 74)?), i32::from(u16_at(os2, 76)?))
            };
            if ascent != 0 || descent != 0 {
                metrics = Some((ascent, descent));
            }
        }
        let (ascent, descent) = metrics?;
        Some(Self {
            units_per_em,
            ascent,
            descent,
        })
    }

    fn from_font_file(font: &[u8]) -> Option<Self> {
        Self::from_tables(
            table(font, b"head")?,
            table(font, b"hhea"),
            table(font, b"OS/2"),
        )
    }

    /// The face the system picks for `family`, when no file of it is at hand: the text engine draws it from there too.
    fn from_system(family: &str) -> Option<Self> {
        let manager = FontMgr::default();
        let typeface = manager
            .match_family_style(family, FontStyle::normal())
            .or_else(|| manager.legacy_make_typeface(None, FontStyle::normal()))?;
        let tag = |tag: &[u8; 4]| typeface.copy_table_data(u32::from_be_bytes(*tag));
        let (head, hhea, os2) = (tag(b"head")?, tag(b"hhea"), tag(b"OS/2"));
        Self::from_tables(&head, hhea.as_deref(), os2.as_deref())
    }

    /// One of the two values, in Qt's `QFixed` (64ths of a pixel) at `px`: `QFixed::fromReal(units * px / upem)`, which
    /// truncates.
    fn fixed(self, units: i32, px: f32) -> i64 {
        (f64::from(units) * f64::from(px) / f64::from(self.units_per_em) * 64.0) as i64
    }

    /// The ascent at `px`: how far the baseline is below the top of the line's ascent and descent. Qt puts the baseline
    /// there; the pixel the line is rounded up by is added below the descent.
    fn ascent(self, px: f32) -> f32 {
        self.fixed(self.ascent, px) as f32 / 64.0
    }

    /// The height of a line at `px`: ascent plus descent, rounded up to a whole pixel.
    fn natural_line(self, px: f32) -> f32 {
        let sum = self.fixed(self.ascent, px) + self.fixed(self.descent, px);
        ((sum + 63) & !63) as f32 / 64.0
    }

    /// How far below Qt's baseline a Skia paragraph puts the first one when it is given `multiple` times the natural line
    /// (module documentation, rule 5): Skia scales the face's ascent, as the face states it, by the pitch over the face's
    /// ascent and descent; Qt keeps the ascent as it is.
    fn lift(self, px: f32, multiple: f32) -> f32 {
        let per_unit = f64::from(px) / f64::from(self.units_per_em);
        let ascent = f64::from(self.ascent) * per_unit;
        let sum = ascent + f64::from(self.descent) * per_unit;
        let pitch = f64::from(self.natural_line(px)) * f64::from(multiple);
        (ascent * pitch / sum - f64::from(self.ascent(px))) as f32
    }
}

/// The face's lines for the sans (`mono` false: the interface font) or the monospace family, read once.
fn face(mono: bool) -> Option<FaceLines> {
    static SANS: Computed<Option<FaceLines>> = Computed::new();
    static MONO: Computed<Option<FaceLines>> = Computed::new();
    *(if mono { &MONO } else { &SANS }).get_or_compute(|| {
        if mono {
            let family = crate::typography::mono_family();
            crate::theme::font_files(family, 1)
                .first()
                .and_then(|file| FaceLines::from_font_file(file))
                .or_else(|| FaceLines::from_system(family))
        } else {
            // The file the labels are drawn from: the first of the interface font's, the regular one (a variable font's
            // weights share their tables).
            crate::theme::interface_font_files()
                .first()
                .map(Arc::clone)
                .and_then(|file| FaceLines::from_font_file(&file))
                .or_else(|| FaceLines::from_system(crate::theme::font_family()))
        }
    })
}

/// The height in px of one line of text `px` px tall in the interface font (`mono` false) or the monospace one: what a QML
/// `Text` of that pixel size takes for each of its lines at the default line height (module documentation).
pub(crate) fn natural_line(px: f32, mono: bool) -> f32 {
    face(mono).map_or_else(
        || (px * LAST_RESORT_LINE_PER_EM).ceil(),
        |lines| lines.natural_line(px),
    )
}

/// The ascent in px of the interface font (`mono` false) or the monospace one at `px`: how far the baseline is below the
/// top of a natural line there (module documentation).
pub(crate) fn natural_ascent(px: f32, mono: bool) -> f32 {
    face(mono).map_or_else(|| px * LAST_RESORT_ASCENT_PER_EM, |lines| lines.ascent(px))
}

/// How many px lower than a QML `Text` of `px` px with a proportional `lineHeight` of `multiple` (1.0 when the QML sets none) a
/// Skia paragraph of the same pitch draws its text: the paragraph is moved up by this much (module documentation, rule 5).
pub(crate) fn skia_lift(px: f32, multiple: f32, mono: bool) -> f32 {
    face(mono).map_or_else(
        || {
            let line = px * LAST_RESORT_LINE_PER_EM;
            px * LAST_RESORT_ASCENT_PER_EM * (line.ceil() * multiple / line - 1.0)
        },
        |lines| lines.lift(px, multiple),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A `head` table with `units_per_em` (the field is at byte 18).
    fn head(units_per_em: u16) -> Vec<u8> {
        let mut head = vec![0; 54];
        head[18..20].copy_from_slice(&units_per_em.to_be_bytes());
        head
    }

    fn hhea(ascent: i16, descent: i16, gap: i16) -> Vec<u8> {
        let mut hhea = vec![0; 36];
        hhea[4..6].copy_from_slice(&ascent.to_be_bytes());
        hhea[6..8].copy_from_slice(&descent.to_be_bytes());
        hhea[8..10].copy_from_slice(&gap.to_be_bytes());
        hhea
    }

    fn os2(selection: u16, typo: (i16, i16), win: (u16, u16)) -> Vec<u8> {
        let mut os2 = vec![0; 96];
        os2[62..64].copy_from_slice(&selection.to_be_bytes());
        os2[68..70].copy_from_slice(&typo.0.to_be_bytes());
        os2[70..72].copy_from_slice(&typo.1.to_be_bytes());
        os2[74..76].copy_from_slice(&win.0.to_be_bytes());
        os2[76..78].copy_from_slice(&win.1.to_be_bytes());
        os2
    }

    /// Adwaita Sans: 2048 units, hhea and typographic 1984 over 494 (the Windows pair is the same), `USE_TYPO_METRICS` set.
    fn adwaita_sans() -> FaceLines {
        FaceLines::from_tables(
            &head(2048),
            Some(&hhea(1984, -494, 0)),
            Some(&os2(0xc0, (1984, -494), (1984, 494))),
        )
        .expect("a face")
    }

    #[test]
    fn the_shell_face_has_qts_line_at_the_shell_sizes() {
        // A QML `Text` of each pixel size measured with `implicitHeight` in Qt 6.9.3, and the line pitch of captures of the QML shell:
        // 13, 14 and 15 px take 16, 17 and 19 px a line; 18, 20 and 24 px take 22, 25 and 30.
        let lines = adwaita_sans();
        for (px, line) in [
            (11.0, 14.0),
            (12.0, 15.0),
            (13.0, 16.0),
            (14.0, 17.0),
            (15.0, 19.0),
            (16.0, 20.0),
            (18.0, 22.0),
            (20.0, 25.0),
            (24.0, 30.0),
        ] {
            assert_eq!(lines.natural_line(px), line, "{px} px");
        }
        // Not the size times 1.21, which is the same rule before its ceiling: 15.73, 16.94 and 18.15.
        for px in [13.0_f32, 14.0, 15.0] {
            assert!(lines.natural_line(px) > px * 1.21);
        }
    }

    #[test]
    fn the_ascent_and_the_descent_are_truncated_to_64ths_before_they_are_added() {
        // 14 px: 1984 * 14 / 2048 = 13.5625 (868/64) and 494 * 14 / 2048 = 3.3769.. (216.1/64, kept as 216/64): 1084/64
        // is 16.9375, which rounds up to 17. A face whose parts sum to exactly a whole pixel is not rounded up past it
        // (500 and 500 over 1000 units at 12 px are 6 + 6 = 12), and a hair over is a pixel more (12.1 px).
        let exact = FaceLines {
            units_per_em: 1000,
            ascent: 500,
            descent: 500,
        };
        assert_eq!(exact.natural_line(12.0), 12.0);
        assert_eq!(exact.natural_line(12.1), 13.0);
        assert_eq!(adwaita_sans().natural_line(14.0), 17.0);
    }

    #[test]
    fn the_os2_table_overrides_hhea_and_typographic_metrics_need_their_flag() {
        let hhea_only =
            FaceLines::from_tables(&head(1000), Some(&hhea(900, -300, 0)), None).unwrap();
        assert_eq!((hhea_only.ascent, hhea_only.descent), (900, 300));
        // Without USE_TYPO_METRICS the Windows pair wins, with it the typographic pair.
        let windows = FaceLines::from_tables(
            &head(1000),
            Some(&hhea(900, -300, 0)),
            Some(&os2(0, (800, -200), (1000, 250))),
        )
        .unwrap();
        assert_eq!((windows.ascent, windows.descent), (1000, 250));
        let typographic = FaceLines::from_tables(
            &head(1000),
            Some(&hhea(900, -300, 0)),
            Some(&os2(USE_TYPO_METRICS, (800, -200), (1000, 250))),
        )
        .unwrap();
        assert_eq!((typographic.ascent, typographic.descent), (800, 200));
        // A pair of zeros is "invalid": the table below it stands.
        let zeros = FaceLines::from_tables(
            &head(1000),
            Some(&hhea(900, -300, 0)),
            Some(&os2(USE_TYPO_METRICS, (0, 0), (0, 0))),
        )
        .unwrap();
        assert_eq!((zeros.ascent, zeros.descent), (900, 300));
        // The line gap is not part of a line: 70 units of gap change nothing.
        let gap = FaceLines::from_tables(&head(1000), Some(&hhea(900, -300, 70)), None).unwrap();
        assert_eq!(gap, hhea_only);
        assert!(FaceLines::from_tables(&head(1000), Some(&hhea(0, 0, 0)), None).is_none());
        assert!(FaceLines::from_tables(&head(0), Some(&hhea(900, -300, 0)), None).is_none());
    }

    #[test]
    fn tables_are_found_in_a_font_file_and_in_a_collection() {
        let mut file = Vec::new();
        file.extend_from_slice(&[0, 1, 0, 0]);
        file.extend_from_slice(&2_u16.to_be_bytes());
        file.extend_from_slice(&[0; 6]);
        let tables = [(*b"head", head(2048)), (*b"hhea", hhea(1984, -494, 0))];
        let mut offset = 12 + 16 * tables.len();
        for (tag, body) in &tables {
            file.extend_from_slice(tag);
            file.extend_from_slice(&[0; 4]);
            file.extend_from_slice(&(offset as u32).to_be_bytes());
            file.extend_from_slice(&(body.len() as u32).to_be_bytes());
            offset += body.len();
        }
        for (_, body) in &tables {
            file.extend_from_slice(body);
        }
        let lines = FaceLines::from_font_file(&file).expect("the tables are read");
        assert_eq!(
            (lines.units_per_em, lines.ascent, lines.descent),
            (2048, 1984, 494)
        );
        assert!(table(&file, b"OS/2").is_none());
        // The same font as the first face of a collection: the header says where its directory is.
        let mut collection = Vec::new();
        collection.extend_from_slice(b"ttcf");
        collection.extend_from_slice(&[0, 1, 0, 0]);
        collection.extend_from_slice(&1_u32.to_be_bytes());
        collection.extend_from_slice(&16_u32.to_be_bytes());
        let shift = collection.len() as u32;
        let mut moved = file.clone();
        for index in 0..tables.len() {
            let at = 12 + 16 * index + 8;
            let old = u32::from_be_bytes(moved[at..at + 4].try_into().unwrap());
            moved[at..at + 4].copy_from_slice(&(old + shift).to_be_bytes());
        }
        collection.extend_from_slice(&moved);
        assert_eq!(FaceLines::from_font_file(&collection), Some(lines));
        assert!(FaceLines::from_font_file(&file[..20]).is_none());
    }

    #[test]
    fn the_installed_interface_font_gives_a_qml_texts_lines() {
        assert_eq!(
            crate::theme::font_family(),
            "Adwaita Sans",
            "the shell's face is installed where the tests run"
        );
        for (px, line) in [(13.0, 16.0), (14.0, 17.0), (15.0, 19.0)] {
            assert_eq!(natural_line(px, false), line, "{px} px");
        }
        // A quarter pixel size (a scaled label) is the same rule, not a lookup: 13.25 px is 12.83 + 3.19 = 16.02 -> 17.
        assert_eq!(natural_line(13.25, false), 17.0);
        // The ascent is the face's 1984 over 2048 units of the size, to 64ths: 116.25 px at 120 px, 19.375 at 20 px.
        assert_eq!(natural_ascent(120.0, false), 116.25);
        assert_eq!(natural_ascent(20.0, false), 19.375);
    }

    #[test]
    fn a_paragraph_is_lifted_by_what_skia_puts_above_the_text_that_qt_puts_below() {
        let lines = adwaita_sans();
        // The installer card's title (34 px at the scale 1.5 is 51 px, `lineHeight: 1.05`): the natural line is 62 px, the pitch
        // 65.1 px, Skia's baseline 49.406 * 65.1 / 61.708 = 52.122 px down against Qt's 49.406: 2.716 px.
        assert!((lines.lift(51.0, 1.05) - 2.7158).abs() < 0.001);
        // Its lead (17 px at 1.5 is 26 px, `lineHeight: 1.25`): the natural line is 32 px, the pitch 40 px, Skia's baseline
        // 25.1875 * 40 / 31.459 = 32.026 px against Qt's 25.1875: 6.838 px.
        assert!((lines.lift(26.0, 1.25) - 6.8383).abs() < 0.001);
        // A line with no `lineHeight` is only as far off as the pixel its natural line is rounded up by.
        assert!(lines.lift(26.0, 1.0) > 0.0 && lines.lift(26.0, 1.0) < 0.5);
        // More pitch, more lift; none for the face's own pitch to the pixel.
        assert!(lines.lift(26.0, 1.5) > lines.lift(26.0, 1.25));
        let exact = FaceLines {
            units_per_em: 1000,
            ascent: 500,
            descent: 500,
        };
        assert_eq!(exact.lift(12.0, 1.0), 0.0);
    }
}
