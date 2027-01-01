//! A file on the desktop is drawn as the Files app draws it in its icon view: the same pixels.
//!
//! The same two entries are shown by the file view as a grid (the Files app's icon view, 64 px icons) and arranged on a desktop
//! with the cells the grid would give them. The tiles are the one component, so what each draws in a rectangle that holds the
//! first line of tiles must be equal, byte for byte, at the scales a shell uses.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use bingux_files::{Entry, Kind, Listing, Selection};
use freya::prelude::*;

use super::arrange::Arrangement;
use super::view::FileView;
use crate::embed::{Appearance, EmbedRoot};

const WIDTH: f32 = 360.0;
const HEIGHT: f32 = 200.0;
/// The first line of tiles, with the gap above and below it: 8 + the tile's height + 8 (`Metrics::tile_height` is 120 at 64 px).
const LINE: f32 = 8.0 + 120.0 + 8.0;

#[derive(PartialEq, Clone)]
struct Scene {
    arranged: bool,
}

impl Component for Scene {
    fn render(&self) -> impl IntoElement {
        let mut listing = Listing::new("/desk");
        for (name, kind) in [("Projects", Kind::Directory), ("notes.txt", Kind::File)] {
            listing.entries.push(Entry::named(
                std::path::PathBuf::from("/desk").join(name),
                name.to_owned(),
                kind,
                false,
                false,
            ));
        }
        listing.complete = true;
        let level = use_state(|| 64_u16);
        let selection = use_state(Selection::default);
        let mut view = FileView::new(Arc::new(listing), Arc::new(vec![0, 1]), selection)
            .icon_px(level)
            .thumbnails(false);
        if self.arranged {
            let cells = BTreeMap::from([
                ("Projects".to_owned(), (0, 0)),
                ("notes.txt".to_owned(), (1, 0)),
            ]);
            view = view.arranged(Arrangement::new(Arc::new(cells)));
        }
        view.into_element()
    }
}

/// The pixels the scene draws once it has settled, with the width of a row in pixels.
fn draw(arranged: bool, scale: f64) -> (Vec<u8>, usize) {
    let mut root = EmbedRoot::new(
        move || Scene { arranged }.into_element(),
        (WIDTH, HEIGHT),
        scale,
        Appearance {
            reduced_motion: true,
            ..Appearance::default()
        },
    );
    let mut pixels = vec![0_u8; root.pixel_buffer_len()];
    let end = Instant::now() + Duration::from_secs(60);
    let mut whole = 0;
    while whole < 4 && Instant::now() < end {
        root.tick(Instant::now());
        root.render(&mut pixels);
        whole = if root.is_whole() { whole + 1 } else { 0 };
        std::thread::sleep(Duration::from_millis(16));
    }
    assert!(whole >= 4, "the scene settled");
    (pixels, (f64::from(WIDTH) * scale).ceil() as usize)
}

fn first_line(pixels: &[u8], row: usize, scale: f64) -> Vec<u8> {
    let lines = (f64::from(LINE) * scale).ceil() as usize;
    pixels[..lines * row * 4].to_vec()
}

#[test]
fn a_tile_on_the_desktop_is_the_pixels_of_the_same_tile_in_the_icon_view() {
    for scale in [1.0, 2.0] {
        let (grid, row) = draw(false, scale);
        let (desktop, _) = draw(true, scale);
        let grid_line = first_line(&grid, row, scale);
        assert!(
            grid_line.iter().any(|byte| *byte != 0),
            "the icon view drew something in the first line at {scale}x"
        );
        assert!(
            grid_line == first_line(&desktop, row, scale),
            "the first line of tiles differs between the icon view and the desktop at {scale}x"
        );
    }
}
