//! The colours of the terminal's palette: the sixteen of the Bingux terminal scheme, the 6x6x6 cube and the grey ramp
//! of the 256-colour palette. The scheme's text, selection and surface colours are the desktop's tokens; these are the
//! colours a program names by number.

use freya::prelude::Color;

use super::colour_from_argb;

/// The eight base colours of the scheme: black, red, green, yellow, blue, magenta, cyan and white.
const BASE: [(u8, u8, u8); 8] = [
    (48, 48, 48),
    (237, 75, 90),
    (87, 193, 116),
    (224, 188, 79),
    (120, 174, 237),
    (193, 133, 219),
    (98, 193, 204),
    (222, 221, 218),
];

/// The eight intense colours: what 8 to 15 and a bold base colour draw.
const INTENSE: [(u8, u8, u8); 8] = [
    (112, 112, 112),
    (255, 123, 133),
    (143, 224, 164),
    (248, 228, 92),
    (153, 193, 241),
    (220, 164, 239),
    (153, 225, 234),
    (250, 250, 250),
];

/// The levels of the 6x6x6 colour cube, which is xterm's.
const LEVELS: [u8; 6] = [0, 95, 135, 175, 215, 255];

/// A colour a program sets by its three channels.
pub(crate) fn terminal_rgb(red: u8, green: u8, blue: u8) -> Color {
    colour_from_argb(255, red, green, blue)
}

/// The colour of entry `index` of the 256-colour palette; `bold` lifts the eight base colours to their intense form.
pub(crate) fn terminal_indexed(index: u8, bold: bool) -> Color {
    let index = usize::from(index);
    let (red, green, blue) = match index {
        0..=7 if bold => INTENSE[index],
        0..=7 => BASE[index],
        8..=15 => INTENSE[index - 8],
        16..=231 => {
            let cube = index - 16;
            (LEVELS[cube / 36], LEVELS[(cube / 6) % 6], LEVELS[cube % 6])
        }
        _ => {
            let level = (8 + (index - 232) * 10) as u8;
            (level, level, level)
        }
    };
    terminal_rgb(red, green, blue)
}
