//! What changed between two frames, in 64 x 64 pixel tiles.
//!
//! Freya repaints the whole tree every frame (`RenderPipeline` carries a `TODO: Use incremental
//! rendering`), so the damage is found by comparing the new buffer with the last one. A tile that
//! did not change is not reported, and a frame with no changed tile is not sent.

use super::core::TILE;

/// Compares `now` (`width * height` RGBA8 pixels) with `last`, copies what changed into `last`
/// and returns the changed area as `[x, y, width, height]` rectangles in pixels.
///
/// With `full`, or when `last` is of another size (the first frame, a resize), the whole buffer
/// is the damage.
pub(crate) fn compare(
    last: &mut Vec<u8>,
    now: &[u8],
    width: usize,
    height: usize,
    full: bool,
) -> Vec<[u32; 4]> {
    if full || last.len() != now.len() {
        last.clear();
        last.extend_from_slice(now);
        return vec![[0, 0, width as u32, height as u32]];
    }
    let tiles_x = width.div_ceil(TILE);
    let tiles_y = height.div_ceil(TILE);
    let mut rects: Vec<[u32; 4]> = Vec::new();
    // Rectangles that end at the tile row being scanned, to grow downward.
    let mut open: Vec<usize> = Vec::new();
    for tile_y in 0..tiles_y {
        let y0 = tile_y * TILE;
        let y1 = (y0 + TILE).min(height);
        let mut still_open = Vec::new();
        let mut run: Option<usize> = None;
        for tile_x in 0..=tiles_x {
            let changed = tile_x < tiles_x && {
                let x0 = tile_x * TILE;
                let x1 = (x0 + TILE).min(width);
                let changed = (y0..y1).any(|y| {
                    let row = y * width * 4;
                    now[row + x0 * 4..row + x1 * 4] != last[row + x0 * 4..row + x1 * 4]
                });
                if changed {
                    for y in y0..y1 {
                        let row = y * width * 4;
                        last[row + x0 * 4..row + x1 * 4]
                            .copy_from_slice(&now[row + x0 * 4..row + x1 * 4]);
                    }
                }
                changed
            };
            match (changed, run) {
                (true, None) => run = Some(tile_x),
                (false, Some(start)) => {
                    run = None;
                    let x = (start * TILE) as u32;
                    let w = ((tile_x * TILE).min(width) - start * TILE) as u32;
                    // The same columns as a rectangle that ended on the row above: one taller one.
                    let grown = open
                        .iter()
                        .copied()
                        .find(|&index| rects[index][0] == x && rects[index][2] == w);
                    match grown {
                        Some(index) => {
                            rects[index][3] += (y1 - y0) as u32;
                            still_open.push(index);
                        }
                        None => {
                            rects.push([x, y0 as u32, w, (y1 - y0) as u32]);
                            still_open.push(rects.len() - 1);
                        }
                    }
                }
                _ => {}
            }
        }
        open = still_open;
    }
    rects
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(width: usize, height: usize, value: u8) -> Vec<u8> {
        vec![value; width * height * 4]
    }

    fn paint(buffer: &mut [u8], width: usize, x: usize, y: usize, value: u8) {
        buffer[(y * width + x) * 4] = value;
    }

    #[test]
    fn the_first_frame_and_a_forced_one_are_all_damage() {
        let mut last = Vec::new();
        let now = frame(100, 70, 1);
        assert_eq!(
            compare(&mut last, &now, 100, 70, false),
            vec![[0, 0, 100, 70]]
        );
        assert_eq!(
            compare(&mut last, &now, 100, 70, true),
            vec![[0, 0, 100, 70]]
        );
    }

    #[test]
    fn an_identical_frame_has_no_damage() {
        let mut last = Vec::new();
        let now = frame(200, 130, 7);
        compare(&mut last, &now, 200, 130, true);
        assert!(compare(&mut last, &now, 200, 130, false).is_empty());
    }

    #[test]
    fn a_changed_pixel_damages_its_tile_and_the_edge_tiles_are_cut_to_the_buffer() {
        let (w, h) = (200, 130);
        let mut last = Vec::new();
        let mut now = frame(w, h, 0);
        compare(&mut last, &now, w, h, true);
        paint(&mut now, w, 70, 3, 9);
        assert_eq!(compare(&mut last, &now, w, h, false), vec![[64, 0, 64, 64]]);
        // The corner tile is 8 x 2 pixels.
        paint(&mut now, w, 199, 129, 9);
        assert_eq!(
            compare(&mut last, &now, w, h, false),
            vec![[192, 128, 8, 2]]
        );
        assert!(
            compare(&mut last, &now, w, h, false).is_empty(),
            "the change was taken in"
        );
    }

    #[test]
    fn neighbouring_tiles_join_into_runs_and_columns() {
        let (w, h) = (256, 256);
        let mut last = Vec::new();
        let mut now = frame(w, h, 0);
        compare(&mut last, &now, w, h, true);
        // A 2 x 2 block of tiles joins into one rectangle, and a tile apart from it stays alone.
        for (x, y) in [(10, 10), (70, 10), (10, 70), (70, 70), (200, 200)] {
            paint(&mut now, w, x, y, 5);
        }
        let mut rects = compare(&mut last, &now, w, h, false);
        rects.sort_unstable();
        assert_eq!(rects, vec![[0, 0, 128, 128], [192, 192, 64, 64]]);
    }
}
