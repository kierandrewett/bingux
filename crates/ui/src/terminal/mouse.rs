//! Mouse reports: the bytes a program that asked for the mouse is sent for a press, a release, a move and a wheel notch.
//!
//! Two encodings exist and the program picks one: the classic X10/X11 form (`ESC [ M` and three bytes, each cell and
//! button offset by 32) and SGR (`ESC [ < b ; x ; y M` or `m`), which has no limit of 223 cells and tells a release from a
//! press. A modifier held at the time adds its bit to the button: Shift 4, Alt 8, Control 16.

use freya::prelude::Modifiers;
use rio_vt::crosswords::Mode;

/// A mouse button as a terminal knows it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TerminalMouseButton {
    Left,
    Middle,
    Right,
}

impl TerminalMouseButton {
    fn code(self) -> u8 {
        match self {
            Self::Left => 0,
            Self::Middle => 1,
            Self::Right => 2,
        }
    }
}

/// The modifier bits of a report.
fn modifier_bits(modifiers: Modifiers) -> u8 {
    4 * u8::from(modifiers.contains(Modifiers::SHIFT))
        + 8 * u8::from(modifiers.contains(Modifiers::ALT))
        + 16 * u8::from(modifiers.contains(Modifiers::CONTROL))
}

/// One report. `code` is the button with the motion and wheel bits, before the modifiers; `release` ends a press (`m` in
/// SGR, and the fixed button 3 in the classic form).
fn encode(
    code: u8,
    row: usize,
    column: usize,
    mode: Mode,
    modifiers: Modifiers,
    release: bool,
) -> Vec<u8> {
    let (row, column) = (row.saturating_add(1), column.saturating_add(1));
    let bits = modifier_bits(modifiers);
    if mode.contains(Mode::SGR_MOUSE) {
        let last = if release { 'm' } else { 'M' };
        format!("\x1b[<{};{column};{row}{last}", code + bits).into_bytes()
    } else {
        let button = if release { 3 } else { code };
        // The classic form cannot say more than 223 cells; a position past it is the last one it can say.
        let byte = |value: usize| (value.min(223) + 32) as u8;
        vec![
            0x1b,
            b'[',
            b'M',
            button + bits + 32,
            byte(column),
            byte(row),
        ]
    }
}

pub(crate) fn press(
    row: usize,
    column: usize,
    button: TerminalMouseButton,
    mode: Mode,
    modifiers: Modifiers,
) -> Vec<u8> {
    encode(button.code(), row, column, mode, modifiers, false)
}

pub(crate) fn release(
    row: usize,
    column: usize,
    button: TerminalMouseButton,
    mode: Mode,
    modifiers: Modifiers,
) -> Vec<u8> {
    encode(button.code(), row, column, mode, modifiers, true)
}

/// A move, with the button held or `None` for a hover.
pub(crate) fn motion(
    row: usize,
    column: usize,
    held: Option<TerminalMouseButton>,
    mode: Mode,
    modifiers: Modifiers,
) -> Vec<u8> {
    let code = held.map_or(3, TerminalMouseButton::code) + 32;
    encode(code, row, column, mode, modifiers, false)
}

/// A wheel notch: 64 up, 65 down.
pub(crate) fn wheel(
    row: usize,
    column: usize,
    up: bool,
    mode: Mode,
    modifiers: Modifiers,
) -> Vec<u8> {
    encode(
        if up { 64 } else { 65 },
        row,
        column,
        mode,
        modifiers,
        false,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sgr_reports_say_press_and_release_and_one_based_cells() {
        let mode = Mode::SGR_MOUSE;
        let none = Modifiers::empty();
        assert_eq!(
            press(0, 0, TerminalMouseButton::Left, mode, none),
            b"\x1b[<0;1;1M"
        );
        assert_eq!(
            release(4, 9, TerminalMouseButton::Right, mode, none),
            b"\x1b[<2;10;5m"
        );
        assert_eq!(wheel(2, 3, true, mode, none), b"\x1b[<64;4;3M");
        assert_eq!(wheel(2, 3, false, mode, none), b"\x1b[<65;4;3M");
    }

    #[test]
    fn classic_reports_offset_everything_by_32_and_release_is_button_3() {
        let none = Modifiers::empty();
        assert_eq!(
            press(0, 0, TerminalMouseButton::Left, Mode::NONE, none),
            [0x1b, b'[', b'M', 32, 33, 33]
        );
        assert_eq!(
            release(0, 0, TerminalMouseButton::Left, Mode::NONE, none),
            [0x1b, b'[', b'M', 35, 33, 33]
        );
        // Past 223 cells the classic form clamps.
        assert_eq!(
            press(0, 400, TerminalMouseButton::Left, Mode::NONE, none)[4],
            255
        );
    }

    #[test]
    fn modifiers_and_motion_add_their_bits() {
        let mode = Mode::SGR_MOUSE;
        assert_eq!(
            press(
                0,
                0,
                TerminalMouseButton::Left,
                mode,
                Modifiers::SHIFT | Modifiers::CONTROL
            ),
            b"\x1b[<20;1;1M"
        );
        // A drag with the left button held is 32 + 0; a hover is 32 + 3.
        assert_eq!(
            motion(
                1,
                1,
                Some(TerminalMouseButton::Left),
                mode,
                Modifiers::empty()
            ),
            b"\x1b[<32;2;2M"
        );
        assert_eq!(
            motion(1, 1, None, mode, Modifiers::empty()),
            b"\x1b[<35;2;2M"
        );
    }
}
