//! What changed between two frames, in 64 x 64 pixel tiles.
//!
//! The renderer repaints only what changed (`PaintRecord`), but the picture is still compared with the last one: a repaint
//! that came out the same is no damage. A tile that did not change is not reported, and a frame with no changed tile is not
//! sent.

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
    scan(last, now, width, height, full, None)
}

/// [`compare`] of the tiles that `repainted` (`[left, top, right, bottom]` boxes in pixels) touch only: what was painted
/// over `last` is nowhere else, so nothing else is read.
pub(crate) fn compare_within(
    last: &mut Vec<u8>,
    now: &[u8],
    width: usize,
    height: usize,
    repainted: &[[i32; 4]],
) -> Vec<[u32; 4]> {
    scan(last, now, width, height, false, Some(repainted))
}

/// The tiles, row by row, that any of `boxes` touches.
fn tiles_of(boxes: &[[i32; 4]], tiles_x: usize, tiles_y: usize) -> Vec<bool> {
    let mut mask = vec![false; tiles_x * tiles_y];
    for &[left, top, right, bottom] in boxes {
        if left >= right || top >= bottom {
            continue;
        }
        let (first_x, last_x) = (left.max(0) as usize / TILE, (right as usize - 1) / TILE);
        let (first_y, last_y) = (top.max(0) as usize / TILE, (bottom as usize - 1) / TILE);
        for tile_y in first_y..=last_y.min(tiles_y.saturating_sub(1)) {
            for tile_x in first_x..=last_x.min(tiles_x.saturating_sub(1)) {
                mask[tile_y * tiles_x + tile_x] = true;
            }
        }
    }
    mask
}

fn scan(
    last: &mut Vec<u8>,
    now: &[u8],
    width: usize,
    height: usize,
    full: bool,
    within: Option<&[[i32; 4]]>,
) -> Vec<[u32; 4]> {
    if full || last.len() != now.len() {
        last.clear();
        last.extend_from_slice(now);
        return vec![[0, 0, width as u32, height as u32]];
    }
    let tiles_x = width.div_ceil(TILE);
    let tiles_y = height.div_ceil(TILE);
    let mask = within.map(|boxes| tiles_of(boxes, tiles_x, tiles_y));
    let within = mask.as_deref();
    let mut rects: Vec<[u32; 4]> = Vec::new();
    // Rectangles that end at the tile row being scanned, to grow downward.
    let mut open: Vec<usize> = Vec::new();
    for tile_y in 0..tiles_y {
        let y0 = tile_y * TILE;
        let y1 = (y0 + TILE).min(height);
        let mut still_open = Vec::new();
        let mut run: Option<usize> = None;
        for tile_x in 0..=tiles_x {
            let changed =
                tile_x < tiles_x && within.is_none_or(|mask| mask[tile_y * tiles_x + tile_x]) && {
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
