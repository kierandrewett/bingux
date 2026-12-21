//! Turns a picture file into the pixels of one output: decoded, scaled to cover the output's physical size and centred, as
//! premultiplied RGBA8. It runs on a worker thread, never on the plugin's.
//!
//! The cover is the one `Image.PreserveAspectCrop` makes: the picture is scaled by the larger of the two ratios so that it
//! reaches every edge, and what overhangs is cut off equally on both sides. Nothing is letterboxed or stretched, and the
//! picture is never kept larger than the output: it is decoded once, at the output's own pixels.

use std::path::Path;

use image::imageops::{self, FilterType};
use image::{ImageReader, RgbaImage};

/// The longest side of a picture the plugin will take from a file, in pixels. A file that claims more is refused before its pixels
/// are read, so a hostile or broken header cannot ask for gigabytes.
const MOST_SIDE: u32 = 32_768;

/// The most pixels the decoder is allowed to hold for one file: 256 megapixels is 1 GiB of RGBA.
const MOST_PIXELS: u64 = 256 * 1024 * 1024;

/// A decoded picture: premultiplied RGBA8, rows packed at `width * 4`, top left first.
#[derive(Debug, PartialEq, Eq)]
pub struct Decoded {
    /// Width in pixels.
    pub width: u32,
    /// Height in pixels.
    pub height: u32,
    /// `width * height * 4` bytes.
    pub rows: Vec<u8>,
}

/// Why a picture could not be made.
#[derive(Debug)]
pub struct Unreadable(pub String);

impl std::fmt::Display for Unreadable {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

/// Reads the file at `path` and covers a `width` by `height` picture with it.
///
/// # Errors
///
/// The file is missing, is not a PNG, JPEG or WebP picture, is larger than the decoder accepts, or is damaged.
pub fn cover_file(path: &Path, width: u32, height: u32) -> Result<Decoded, Unreadable> {
    let reader = ImageReader::open(path)
        .map_err(|error| Unreadable(format!("{}: {error}", path.display())))?
        .with_guessed_format()
        .map_err(|error| Unreadable(format!("{}: {error}", path.display())))?;
    let (source_width, source_height) = reader
        .into_dimensions()
        .map_err(|error| Unreadable(format!("{}: {error}", path.display())))?;
    if source_width > MOST_SIDE
        || source_height > MOST_SIDE
        || u64::from(source_width) * u64::from(source_height) > MOST_PIXELS
    {
        return Err(Unreadable(format!(
            "{}: {source_width}x{source_height} pixels is more than the shell decodes",
            path.display()
        )));
    }
    let source = ImageReader::open(path)
        .and_then(ImageReader::with_guessed_format)
        .map_err(|error| Unreadable(format!("{}: {error}", path.display())))?
        .decode()
        .map_err(|error| Unreadable(format!("{}: {error}", path.display())))?
        .into_rgba8();
    Ok(cover(&source, width, height))
}

/// `source` scaled to cover `width` by `height` pixels and cropped at the middle. A side of 0 is taken as 1.
pub fn cover(source: &RgbaImage, width: u32, height: u32) -> Decoded {
    let (width, height) = (width.max(1), height.max(1));
    let (source_width, source_height) = source.dimensions();
    let ratio = (f64::from(width) / f64::from(source_width))
        .max(f64::from(height) / f64::from(source_height));
    let scaled_width = ((f64::from(source_width) * ratio).round() as u32).max(width);
    let scaled_height = ((f64::from(source_height) * ratio).round() as u32).max(height);
    let rows = if (scaled_width, scaled_height) == (source_width, source_height) {
        crop(source, width, height)
    } else {
        // A shrink wants a filter that looks at every source pixel it covers; Catmull-Rom does and keeps edges sharp.
        let scaled = imageops::resize(source, scaled_width, scaled_height, FilterType::CatmullRom);
        crop(&scaled, width, height)
    };
    let mut rows = rows;
    premultiply(&mut rows);
    Decoded {
        width,
        height,
        rows,
    }
}

/// The middle `width` by `height` of `from`, as bytes.
fn crop(from: &RgbaImage, width: u32, height: u32) -> Vec<u8> {
    let (from_width, from_height) = from.dimensions();
    let left = (from_width - width) / 2;
    let top = (from_height - height) / 2;
    if (left, top, from_width, from_height) == (0, 0, width, height) {
        return from.as_raw().clone();
    }
    let stride = from_width as usize * 4;
    let row = width as usize * 4;
    let mut rows = Vec::with_capacity(row * height as usize);
    for y in top..top + height {
        let start = y as usize * stride + left as usize * 4;
        rows.extend_from_slice(&from.as_raw()[start..start + row]);
    }
    rows
}

/// Straight RGBA8 to premultiplied, in place: what the compositor's buffers hold.
fn premultiply(rows: &mut [u8]) {
    for pixel in rows.as_chunks_mut::<4>().0 {
        let alpha = u32::from(pixel[3]);
        if alpha == 255 {
            continue;
        }
        for channel in &mut pixel[..3] {
            *channel = ((u32::from(*channel) * alpha + 127) / 255) as u8;
        }
    }
}

#[cfg(test)]
mod tests {
    use image::Rgba;

    use super::*;

    fn pixel(picture: &Decoded, x: u32, y: u32) -> [u8; 4] {
        let at = ((y * picture.width + x) * 4) as usize;
        [
            picture.rows[at],
            picture.rows[at + 1],
            picture.rows[at + 2],
            picture.rows[at + 3],
        ]
    }

    /// A picture whose left half is red and whose right half is blue.
    fn halves(width: u32, height: u32) -> RgbaImage {
        RgbaImage::from_fn(width, height, |x, _| {
            if x < width / 2 {
                Rgba([255, 0, 0, 255])
            } else {
                Rgba([0, 0, 255, 255])
            }
        })
    }

    #[test]
    fn a_picture_of_the_outputs_own_size_is_copied_not_resampled() {
        let source = RgbaImage::from_fn(8, 4, |x, y| Rgba([x as u8 * 30, y as u8 * 60, 7, 255]));
        let picture = cover(&source, 8, 4);
        assert_eq!(picture.rows, *source.as_raw());
    }

    #[test]
    fn a_wider_picture_is_scaled_to_the_height_and_cut_at_both_sides() {
        // 40x10 on a 10x10 output: scaled by 1, the middle 10 columns show, which are red on the left and blue on the right.
        let picture = cover(&halves(40, 10), 10, 10);
        assert_eq!((picture.width, picture.height), (10, 10));
        assert_eq!(pixel(&picture, 0, 5), [255, 0, 0, 255]);
        assert_eq!(pixel(&picture, 4, 5), [255, 0, 0, 255]);
        assert_eq!(pixel(&picture, 5, 5), [0, 0, 255, 255]);
        assert_eq!(pixel(&picture, 9, 5), [0, 0, 255, 255]);
    }

    #[test]
    fn a_taller_picture_is_scaled_to_the_width_and_cut_at_top_and_bottom() {
        let source = RgbaImage::from_fn(10, 40, |_, y| {
            if y < 20 {
                Rgba([255, 0, 0, 255])
            } else {
                Rgba([0, 255, 0, 255])
            }
        });
        let picture = cover(&source, 10, 10);
        assert_eq!(pixel(&picture, 5, 0), [255, 0, 0, 255]);
        assert_eq!(pixel(&picture, 5, 4), [255, 0, 0, 255]);
        assert_eq!(pixel(&picture, 5, 5), [0, 255, 0, 255]);
        assert_eq!(pixel(&picture, 5, 9), [0, 255, 0, 255]);
    }

    #[test]
    fn a_small_picture_is_enlarged_to_reach_every_edge() {
        let picture = cover(&halves(2, 2), 20, 10);
        assert_eq!((picture.width, picture.height), (20, 10));
        assert_eq!(pixel(&picture, 0, 0)[0], 255);
        assert_eq!(pixel(&picture, 19, 9)[2], 255);
        assert!(
            picture.rows.chunks(4).all(|pixel| pixel[3] == 255),
            "no edge is left clear"
        );
    }

    #[test]
    fn translucent_pixels_are_premultiplied() {
        let source = RgbaImage::from_pixel(1, 1, Rgba([200, 100, 50, 128]));
        let picture = cover(&source, 1, 1);
        assert_eq!(pixel(&picture, 0, 0), [100, 50, 25, 128]);
    }

    #[test]
    fn a_file_is_decoded_at_the_outputs_pixels_and_a_bad_one_says_why() {
        let dir = tempfile::tempdir().expect("a directory");
        let good = dir.path().join("a.png");
        halves(64, 36).save(&good).expect("written");
        let picture = cover_file(&good, 32, 18).expect("decoded");
        assert_eq!((picture.width, picture.height), (32, 18));
        assert_eq!(pixel(&picture, 0, 9), [255, 0, 0, 255]);

        let missing = cover_file(&dir.path().join("none.png"), 4, 4).expect_err("missing");
        assert!(missing.0.contains("none.png"), "{missing}");

        let broken = dir.path().join("b.png");
        std::fs::write(&broken, b"not a picture").expect("written");
        let broken = cover_file(&broken, 4, 4).expect_err("not a picture");
        assert!(broken.0.contains("b.png"), "{broken}");
    }

    #[test]
    fn a_header_that_claims_too_much_is_refused_before_the_pixels_are_read() {
        let dir = tempfile::tempdir().expect("a directory");
        let path = dir.path().join("huge.png");
        // A PNG header for 60000x60000, then nothing: the dimensions alone are over the limit.
        let mut bytes = b"\x89PNG\r\n\x1a\n".to_vec();
        bytes.extend_from_slice(&[0, 0, 0, 13]);
        bytes.extend_from_slice(b"IHDR");
        bytes.extend_from_slice(&60_000u32.to_be_bytes());
        bytes.extend_from_slice(&60_000u32.to_be_bytes());
        bytes.extend_from_slice(&[8, 6, 0, 0, 0]);
        bytes.extend_from_slice(&[0, 0, 0, 0]);
        std::fs::write(&path, bytes).expect("written");
        let refused = cover_file(&path, 8, 8).expect_err("too large");
        assert!(
            refused.0.contains("more than the shell decodes") || refused.0.contains("huge.png"),
            "{refused}"
        );
    }
}
