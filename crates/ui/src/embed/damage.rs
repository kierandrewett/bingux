//! What changed between two frames, in 64 x 64 pixel tiles.
//!
//! Freya repaints the whole tree every frame (`RenderPipeline` carries a `TODO: Use incremental
//! rendering`), so the damage is found by comparing the new buffer with the last one. A tile that
//! did not change is not reported, and a frame with no changed tile is not sent.
//!
//! The last frame is kept as one 64-bit hash for each tile, not as a copy of its pixels: a surface the size of an output would
//! otherwise hold a second copy of its picture for as long as it lives, in every plugin that has one. A hash of a tile
//! that differs in a single 8-byte word differs (each step of [`tile_hash`] is a bijection of its state); tiles that
//! differ in several words collide with a chance of 2^-64, and a collision only delays that tile's damage until it next changes.

use super::core::TILE;

/// What the last frame looked like: its size and one hash for each of its tiles.
#[derive(Default)]
pub(crate) struct Tiles {
    size: (usize, usize),
    hashes: Vec<u64>,
}

const MULTIPLIER: u64 = 0x517c_c1b7_2722_0a95;

/// A hash of the pixels of the tile `x0..x1` by `y0..y1` of `now` (`width` pixels a row, RGBA8): four words of a row are
/// folded in at a time, each into a state of its own, so the multiplications of a row do not wait for one another.
fn tile_hash(now: &[u8], width: usize, x0: usize, x1: usize, y0: usize, y1: usize) -> u64 {
    let mut lanes = [0x9e37_79b9_7f4a_7c15_u64; 4];
    let mut tail = 0_u64;
    for y in y0..y1 {
        let row = &now[(y * width + x0) * 4..(y * width + x1) * 4];
        let (groups, remainder) = row.as_chunks::<32>();
        for group in groups {
            let (words, _) = group.as_chunks::<8>();
            for (lane, word) in lanes.iter_mut().zip(words) {
                *lane = (lane.rotate_left(5) ^ u64::from_le_bytes(*word)).wrapping_mul(MULTIPLIER);
            }
        }
        for word in remainder.chunks(8) {
            let mut bytes = [0_u8; 8];
            bytes[..word.len()].copy_from_slice(word);
            tail = (tail.rotate_left(5) ^ u64::from_le_bytes(bytes)).wrapping_mul(MULTIPLIER);
        }
    }
    lanes.iter().fold(tail, |hash, lane| {
        (hash.rotate_left(5) ^ lane).wrapping_mul(MULTIPLIER)
    })
}

/// Compares `now` (`width * height` RGBA8 pixels) with the frame `last` describes, remembers `now` in `last`
/// and returns the changed area as `[x, y, width, height]` rectangles in pixels.
///
/// With `full`, or when `last` is of another size (the first frame, a resize), the whole buffer
/// is the damage.
pub(crate) fn compare(
    last: &mut Tiles,
    now: &[u8],
    width: usize,
    height: usize,
    full: bool,
) -> Vec<[u32; 4]> {
    let tiles_x = width.div_ceil(TILE);
    let tiles_y = height.div_ceil(TILE);
    if full || last.size != (width, height) {
        last.size = (width, height);
        last.hashes.clear();
        last.hashes.reserve(tiles_x * tiles_y);
        for tile_y in 0..tiles_y {
            let (y0, y1) = (tile_y * TILE, ((tile_y + 1) * TILE).min(height));
            for tile_x in 0..tiles_x {
                let (x0, x1) = (tile_x * TILE, ((tile_x + 1) * TILE).min(width));
                last.hashes.push(tile_hash(now, width, x0, x1, y0, y1));
            }
        }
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
                let hash = tile_hash(now, width, x0, x1, y0, y1);
                let slot = &mut last.hashes[tile_y * tiles_x + tile_x];
                let changed = *slot != hash;
                *slot = hash;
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
        let mut last = Tiles::default();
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
        let mut last = Tiles::default();
        let now = frame(200, 130, 7);
        compare(&mut last, &now, 200, 130, true);
        assert!(compare(&mut last, &now, 200, 130, false).is_empty());
    }

    #[test]
    fn a_changed_pixel_damages_its_tile_and_the_edge_tiles_are_cut_to_the_buffer() {
        let (w, h) = (200, 130);
        let mut last = Tiles::default();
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
        let mut last = Tiles::default();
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
