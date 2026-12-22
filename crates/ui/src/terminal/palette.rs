//! The terminal's colours: the sixteen of the Bingux scheme, the 256-colour cube and ramp, and the three the surface owns.
//!
//! The ANSI table is `shell/qmltermwidget/Bingux.colorscheme`. The foreground, the selection tint and the colour behind
//! the text come from the desktop's tokens ([`TerminalPalette::desktop`]), as `SidebarTerminal.qml:50-61` sets them from
//! `Theme.text`, `Theme.textSelection` and `Theme.barBackground`. The background is never painted: the panel's own
//! surface shows through, and the colour is only what a reversed cell and the glyph under the cursor take as their ink.

use freya::prelude::Color;
use rio_vt::config::colors::{AnsiColor, NamedColor};

use crate::style::DeskPaint;
use crate::style::terminal::{terminal_indexed, terminal_rgb};
use crate::theme::Tokens;

/// Whether a colour is for the glyph or for the cell behind it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Ground {
    Foreground,
    Background,
}

/// The colours a terminal draws with.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TerminalPalette {
    /// Text that sets no colour, and the cursor block.
    pub foreground: Color,
    /// The surface behind the terminal. It is not painted; a reversed cell and the glyph under the cursor take it as their
    /// ink.
    pub background: Color,
    /// The tint over selected cells; the text keeps its colours.
    pub selection: Color,
}

impl TerminalPalette {
    /// The Bingux colour scheme with `foreground`, `background` and `selection` for the three the surface owns.
    pub fn new(foreground: Color, background: Color, selection: Color) -> Self {
        Self {
            foreground,
            background,
            selection,
        }
    }

    /// The scheme on the desktop's tokens: the text colour, the bar surface and the accent selection.
    pub fn desktop(tokens: &Tokens) -> Self {
        Self::new(
            DeskPaint::Text.color(tokens),
            DeskPaint::Bar.color(tokens),
            DeskPaint::Selection.color(tokens),
        )
    }

    /// The colour of `color` for a glyph or a cell. A bold glyph in one of the eight base colours takes the intense
    /// colour, as the scheme has it.
    pub(crate) fn resolve(&self, color: AnsiColor, ground: Ground, bold: bool) -> Color {
        match color {
            AnsiColor::Spec(rgb) => terminal_rgb(rgb.r, rgb.g, rgb.b),
            AnsiColor::Named(name) => self.named(name, ground, bold),
            AnsiColor::Indexed(index) => self.indexed(index, bold),
        }
    }

    fn named(&self, name: NamedColor, ground: Ground, bold: bool) -> Color {
        match name {
            NamedColor::Foreground
            | NamedColor::LightForeground
            | NamedColor::DimForeground
            | NamedColor::Cursor => self.foreground,
            NamedColor::Background => self.background,
            other => {
                let index = other as u32;
                if index < 16 {
                    self.indexed(index as u8, bold)
                } else if let Some(base) = dim_base(other) {
                    self.indexed(base, false)
                } else if ground == Ground::Foreground {
                    self.foreground
                } else {
                    self.background
                }
            }
        }
    }

    /// Entry `index` of the 256-colour palette.
    pub(crate) fn indexed(&self, index: u8, bold: bool) -> Color {
        terminal_indexed(index, bold)
    }

    /// Whether `color` is the one a cell has when nothing set it: no cell background is painted for it.
    pub(crate) fn is_default(color: AnsiColor, ground: Ground) -> bool {
        matches!(
            (color, ground),
            (AnsiColor::Named(NamedColor::Background), Ground::Background)
                | (AnsiColor::Named(NamedColor::Foreground), Ground::Foreground)
        )
    }
}

/// The base colour a dimmed named colour is the dim form of.
fn dim_base(name: NamedColor) -> Option<u8> {
    Some(match name {
        NamedColor::DimBlack => 0,
        NamedColor::DimRed => 1,
        NamedColor::DimGreen => 2,
        NamedColor::DimYellow => 3,
        NamedColor::DimBlue => 4,
        NamedColor::DimMagenta => 5,
        NamedColor::DimCyan => 6,
        NamedColor::DimWhite => 7,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::{Scheme, Tokens};
    use rio_vt::config::colors::ColorRgb;

    fn palette() -> TerminalPalette {
        TerminalPalette::desktop(&Tokens::new("blue", Scheme::PreferDark, false).desktop())
    }

    fn rgb(color: Color) -> (u8, u8, u8) {
        (color.r(), color.g(), color.b())
    }

    /// `Bingux.colorscheme`: `Color1` is 237,75,90 and `Color1Intense` is 255,123,133.
    #[test]
    fn the_base_and_intense_colours_are_the_schemes() {
        let palette = palette();
        let red = |bold| {
            rgb(palette.resolve(AnsiColor::Named(NamedColor::Red), Ground::Foreground, bold))
        };
        assert_eq!(red(false), (237, 75, 90));
        assert_eq!(red(true), (255, 123, 133));
        assert_eq!(
            rgb(palette.resolve(AnsiColor::Indexed(9), Ground::Foreground, false)),
            (255, 123, 133)
        );
        assert_eq!(
            rgb(palette.resolve(
                AnsiColor::Named(NamedColor::LightBlack),
                Ground::Foreground,
                false
            )),
            (112, 112, 112)
        );
    }

    #[test]
    fn the_cube_and_the_ramp_are_xterms() {
        let palette = palette();
        let at = |index| rgb(palette.resolve(AnsiColor::Indexed(index), Ground::Foreground, false));
        assert_eq!(at(16), (0, 0, 0));
        assert_eq!(at(21), (0, 0, 255));
        assert_eq!(at(196), (255, 0, 0));
        assert_eq!(at(231), (255, 255, 255));
        assert_eq!(at(232), (8, 8, 8));
        assert_eq!(at(255), (238, 238, 238));
    }

    #[test]
    fn default_colours_come_from_the_surface_and_true_colour_passes_through() {
        let palette = palette();
        assert_eq!(
            palette.resolve(
                AnsiColor::Named(NamedColor::Foreground),
                Ground::Foreground,
                false
            ),
            palette.foreground
        );
        assert_eq!(
            palette.resolve(
                AnsiColor::Named(NamedColor::Background),
                Ground::Background,
                false
            ),
            palette.background
        );
        assert_eq!(
            rgb(palette.resolve(
                AnsiColor::Spec(ColorRgb { r: 1, g: 2, b: 3 }),
                Ground::Background,
                false
            )),
            (1, 2, 3)
        );
        assert!(TerminalPalette::is_default(
            AnsiColor::Named(NamedColor::Background),
            Ground::Background
        ));
        assert!(!TerminalPalette::is_default(
            AnsiColor::Indexed(0),
            Ground::Background
        ));
    }
}
