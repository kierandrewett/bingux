//! A mark in the corner of every picture that says how big the picture is, for tests that read the frames the compositor presents.
//!
//! The compositor stretches a picture over its node, so what a frame shows of a card is the node's size, the picture's size and
//! where the content lies in it, and nothing in the frame says which picture it is. With `BINGUX_SHELL_PROBE=1` the host stamps
//! four pixels near the top left of each picture it writes with the picture's own width and height in pixels
//! (`tests/desktop/bxdesktop/smoothness.py` reads them back). A frame then says which picture it shows, and a test compares that
//! with the card's extent in the same frame: a card whose picture was drawn for another size shows a mark that is not where its size
//! puts it, or one the stretch has blurred past reading. The mark is opaque and sits inside the card's corner rounding; it is a
//! test aid and nothing sets the variable in a session a person uses.

use std::sync::LazyLock;

use crate::content::Frame;

/// Where the mark's first pixel is, in the picture's own pixels.
pub const AT: (u32, u32) = (60, 6);

/// The three bytes of the first pixel.
pub const MAGIC: [u8; 3] = [0xa5, 0x5a, 0xc3];

/// A picture needs this much room for the mark.
const MIN: (u32, u32) = (AT.0 + 8, AT.1 + 2);

/// Whether `BINGUX_SHELL_PROBE` asks for the mark. Read once.
pub fn enabled() -> bool {
    static ON: LazyLock<bool> = LazyLock::new(|| {
        matches!(
            std::env::var("BINGUX_SHELL_PROBE").as_deref(),
            Ok("1" | "true")
        )
    });
    *ON
}

/// The four pixels of the mark for a picture of `width` by `height`: [`MAGIC`], then the width and the height in big-endian 16 bits
/// each, then their sum modulo 256, each pixel opaque.
pub fn mark(width: u32, height: u32) -> [[u8; 4]; 4] {
    let [wh, wl] = (width.min(0xffff) as u16).to_be_bytes();
    let [hh, hl] = (height.min(0xffff) as u16).to_be_bytes();
    let sum = wh.wrapping_add(wl).wrapping_add(hh).wrapping_add(hl);
    [
        [MAGIC[0], MAGIC[1], MAGIC[2], 0xff],
        [wh, wl, hh, 0xff],
        [hl, sum, 0x3c, 0xff],
        [0x5a, 0xa5, 0x3c, 0xff],
    ]
}

/// Writes the mark into `frame`, when it is big enough to take it.
pub fn stamp(frame: &mut Frame) {
    let (width, height) = (frame.width(), frame.height());
    if width < MIN.0 || height < MIN.1 {
        return;
    }
    let pixels = mark(width, height);
    let row = (AT.1 * width) as usize * 4;
    let rows = frame.rows_mut();
    for (index, pixel) in pixels.iter().enumerate() {
        let at = row + (AT.0 as usize + index) * 4;
        rows[at..at + 4].copy_from_slice(pixel);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_mark_holds_the_size_of_its_picture() {
        let mut frame = Frame::new(200, 40);
        stamp(&mut frame);
        let at = (AT.1 * 200 + AT.0) as usize * 4;
        let rows = frame.rows();
        assert_eq!(&rows[at..at + 4], &[0xa5, 0x5a, 0xc3, 0xff]);
        assert_eq!(&rows[at + 4..at + 7], &[0, 200, 0]);
        assert_eq!(rows[at + 8], 40);
    }

    #[test]
    fn a_picture_too_small_for_the_mark_is_left_alone() {
        let mut frame = Frame::new(40, 40);
        stamp(&mut frame);
        assert!(frame.rows().iter().all(|byte| *byte == 0));
    }
}
