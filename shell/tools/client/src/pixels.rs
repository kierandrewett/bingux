//! Pictures: a captured frame, the crop a region asks for, and the files a screenshot is saved as.

use std::fs::File;
use std::io::BufWriter;
use std::path::Path;

use crate::request::{Format, Quality, Rect, Screen};

/// A picture as the compositor wrote it: four bytes a pixel in the order `B G R X` (`wl_shm` `xrgb8888` on a little-endian
/// machine), rows with no padding.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Frame {
    pub width: u32,
    pub height: u32,
    pub bgrx: Vec<u8>,
}

/// The margins of a crop, in pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Crop {
    pub left: u32,
    pub top: u32,
    pub right: u32,
    pub bottom: u32,
}

/// Where `region` (in the layout's logical pixels) is in a picture of `screen` that is `width` by `height` pixels: the QML worker's
/// `region_crop`, so a picture of an output at any scale is cut where the selector drew the border.
pub fn region_crop(region: Rect, screen: &Screen, width: u32, height: u32) -> Result<Crop, String> {
    if screen.width <= 0.0 || screen.height <= 0.0 {
        return Err("The output has no size".to_owned());
    }
    let x = region.x - screen.x;
    let y = region.y - screen.y;
    if x < 0.0
        || y < 0.0
        || screen.width - x - region.width < 0.0
        || screen.height - y - region.height < 0.0
    {
        return Err("The region is not on the output it was selected on".to_owned());
    }
    let (w, h) = (f64::from(width), f64::from(height));
    let left = (x * w / screen.width).round();
    let top = (y * h / screen.height).round();
    let right = w - ((x + region.width) * w / screen.width).round();
    let bottom = h - ((y + region.height) * h / screen.height).round();
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let crop = Crop {
        left: left as u32,
        top: top as u32,
        right: right.max(0.0) as u32,
        bottom: bottom.max(0.0) as u32,
    };
    if crop.left + crop.right >= width || crop.top + crop.bottom >= height {
        return Err("The region is empty".to_owned());
    }
    Ok(crop)
}

impl Frame {
    /// The picture inside `crop`.
    pub fn cropped(&self, crop: Crop) -> Frame {
        let width = self.width - crop.left - crop.right;
        let height = self.height - crop.top - crop.bottom;
        let stride = self.width as usize * 4;
        let row = width as usize * 4;
        let mut bgrx = Vec::with_capacity(row * height as usize);
        for y in 0..height as usize {
            let start = (crop.top as usize + y) * stride + crop.left as usize * 4;
            bgrx.extend_from_slice(&self.bgrx[start..start + row]);
        }
        Frame {
            width,
            height,
            bgrx,
        }
    }

    /// The picture on a black canvas of `width` by `height`, cut or padded at the bottom right: a window that was resized
    /// while it was recorded keeps the size the video started with.
    pub fn fitted(&self, width: u32, height: u32) -> Frame {
        if (self.width, self.height) == (width, height) {
            return self.clone();
        }
        let mut bgrx = vec![0_u8; width as usize * height as usize * 4];
        let copy = self.width.min(width) as usize * 4;
        for y in 0..self.height.min(height) as usize {
            let from = y * self.width as usize * 4;
            let to = y * width as usize * 4;
            bgrx[to..to + copy].copy_from_slice(&self.bgrx[from..from + copy]);
        }
        Frame {
            width,
            height,
            bgrx,
        }
    }

    /// The picture as the output shows it, when the compositor applied `transform` (a `wl_output.transform`: 1 to 3 are the turns of
    /// 90, 180 and 270 degrees counter-clockwise, 4 is a flip about the vertical axis, 5 to 7 the flip and then the same turns) to
    /// the contents of the buffer (`ext_image_copy_capture_frame_v1.transform`): the transform is undone. A turn of 90 or 270 swaps
    /// the picture's width and height. A value that is none of the eight leaves the picture as it is.
    pub fn untransformed(&self, transform: u32) -> Frame {
        if transform == 0 || transform > 7 {
            return self.clone();
        }
        let (width, height) = if transform & 1 == 1 {
            (self.height as usize, self.width as usize)
        } else {
            (self.width as usize, self.height as usize)
        };
        let stride = self.width as usize;
        let mut bgrx = Vec::with_capacity(width * height * 4);
        for y in 0..height {
            for x in 0..width {
                // Where the pixel of the output at (x, y) is in the buffer.
                let (from_x, from_y) = match transform {
                    1 => (y, width - 1 - x),
                    2 => (width - 1 - x, height - 1 - y),
                    3 => (height - 1 - y, x),
                    4 => (width - 1 - x, y),
                    5 => (y, x),
                    6 => (x, height - 1 - y),
                    _ => (height - 1 - y, width - 1 - x),
                };
                let at = (from_y * stride + from_x) * 4;
                bgrx.extend_from_slice(&self.bgrx[at..at + 4]);
            }
        }
        Frame {
            width: width as u32,
            height: height as u32,
            bgrx,
        }
    }

    /// A black canvas of `width` by `height`.
    pub fn black(width: u32, height: u32) -> Frame {
        Frame {
            width,
            height,
            bgrx: vec![0; width as usize * height as usize * 4],
        }
    }

    /// Puts `other` on this picture with its top left at `(x, y)`, cut where it passes the edges.
    pub fn paste(&mut self, other: &Frame, x: u32, y: u32) {
        if x >= self.width || y >= self.height {
            return;
        }
        let columns = other.width.min(self.width - x) as usize * 4;
        for row in 0..other.height.min(self.height - y) as usize {
            let from = row * other.width as usize * 4;
            let to = ((y as usize + row) * self.width as usize + x as usize) * 4;
            self.bgrx[to..to + columns].copy_from_slice(&other.bgrx[from..from + columns]);
        }
    }

    fn rgb(&self) -> Vec<u8> {
        let mut rgb = Vec::with_capacity(self.width as usize * self.height as usize * 3);
        for pixel in self.bgrx.as_chunks::<4>().0 {
            rgb.extend_from_slice(&[pixel[2], pixel[1], pixel[0]]);
        }
        rgb
    }

    fn from_rgb(width: u32, height: u32, rgb: &[u8]) -> Frame {
        let mut bgrx = Vec::with_capacity(rgb.len() / 3 * 4);
        for pixel in rgb.as_chunks::<3>().0 {
            bgrx.extend_from_slice(&[pixel[2], pixel[1], pixel[0], 255]);
        }
        Frame {
            width,
            height,
            bgrx,
        }
    }

    /// Writes the picture as a PNG. `fast` trades size for time, for the frozen pictures that live a few seconds.
    pub fn save_png(&self, path: &Path, fast: bool) -> Result<(), String> {
        let file = File::create(path)
            .map_err(|error| format!("Could not write {}: {error}", path.display()))?;
        let mut encoder = png::Encoder::new(BufWriter::new(file), self.width, self.height);
        encoder.set_color(png::ColorType::Rgb);
        encoder.set_depth(png::BitDepth::Eight);
        encoder.set_compression(if fast {
            png::Compression::Fast
        } else {
            png::Compression::Balanced
        });
        let mut writer = encoder
            .write_header()
            .map_err(|error| format!("Could not encode the picture: {error}"))?;
        writer
            .write_image_data(&self.rgb())
            .map_err(|error| format!("Could not encode the picture: {error}"))?;
        writer
            .finish()
            .map_err(|error| format!("Could not encode the picture: {error}"))
    }

    /// Writes the picture as a JPEG.
    pub fn save_jpeg(&self, path: &Path, quality: u8) -> Result<(), String> {
        let to = |value: u32| {
            u16::try_from(value).map_err(|_| "The picture is too large for a JPEG".to_owned())
        };
        jpeg_encoder::Encoder::new_file(path, quality)
            .map_err(|error| format!("Could not write {}: {error}", path.display()))?
            .encode(
                &self.rgb(),
                to(self.width)?,
                to(self.height)?,
                jpeg_encoder::ColorType::Rgb,
            )
            .map_err(|error| format!("Could not encode the picture: {error}"))
    }

    /// Writes the picture as the format asks.
    pub fn save(&self, path: &Path, format: Format, quality: Quality) -> Result<(), String> {
        match format {
            Format::Png => self.save_png(path, false),
            Format::Jpeg => self.save_jpeg(path, quality.jpeg()),
        }
    }

    /// Reads a PNG written by [`Frame::save_png`] (or any 8-bit RGB or RGBA one).
    pub fn load_png(path: &Path) -> Result<Frame, String> {
        let file = File::open(path)
            .map_err(|error| format!("Could not read {}: {error}", path.display()))?;
        let mut reader = png::Decoder::new(std::io::BufReader::new(file))
            .read_info()
            .map_err(|error| format!("Could not read {}: {error}", path.display()))?;
        let mut buffer = vec![
            0;
            reader
                .output_buffer_size()
                .ok_or("The picture is too large")?
        ];
        let info = reader
            .next_frame(&mut buffer)
            .map_err(|error| format!("Could not read {}: {error}", path.display()))?;
        if info.bit_depth != png::BitDepth::Eight {
            return Err(format!("{} is not an 8-bit picture", path.display()));
        }
        let data = &buffer[..info.buffer_size()];
        match info.color_type {
            png::ColorType::Rgb => Ok(Frame::from_rgb(info.width, info.height, data)),
            png::ColorType::Rgba => {
                let mut bgrx = Vec::with_capacity(data.len());
                for pixel in data.as_chunks::<4>().0 {
                    bgrx.extend_from_slice(&[pixel[2], pixel[1], pixel[0], 255]);
                }
                Ok(Frame {
                    width: info.width,
                    height: info.height,
                    bgrx,
                })
            }
            _ => Err(format!("{} is not an RGB picture", path.display())),
        }
    }
}

/// The size of a video of a `width` by `height` source with at most `maximum` rows (0 is no limit), both even
/// (`capture_backend.py:video_size`).
pub fn video_size(width: u32, height: u32, maximum: u32) -> (u32, u32) {
    let factor = if maximum > 0 && maximum < height {
        f64::from(maximum) / f64::from(height)
    } else {
        1.0
    };
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let even = |value: u32| (((f64::from(value) * factor) as u32) / 2 * 2).max(2);
    (even(width), even(height))
}

/// The bitrate in kbit/s that keeps a video's quality when it has more pixels or frames
/// (`capture_backend.py:bitrate`).
pub fn bitrate(quality: Quality, width: u32, height: u32, fps: u32) -> u32 {
    let base = f64::from(quality.base_bitrate());
    let scaled =
        base * f64::from(width) * f64::from(height) / (1920.0 * 1080.0) * f64::from(fps) / 30.0;
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let kbps = scaled.round() as u32;
    kbps.clamp(500, 60000)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A picture whose pixel at (x, y) says which it is.
    fn numbered(width: u32, height: u32) -> Frame {
        let mut bgrx = Vec::new();
        for y in 0..height {
            for x in 0..width {
                bgrx.extend_from_slice(&[(y * width + x) as u8, 0, 0, 0]);
            }
        }
        Frame {
            width,
            height,
            bgrx,
        }
    }

    /// The picture turned a quarter turn counter-clockwise: its top right corner is the new top left.
    fn turned(frame: &Frame) -> Frame {
        let (width, height) = (frame.height as usize, frame.width as usize);
        let mut bgrx = Vec::new();
        for y in 0..height {
            for x in 0..width {
                let at = (x * frame.width as usize + (frame.width as usize - 1 - y)) * 4;
                bgrx.extend_from_slice(&frame.bgrx[at..at + 4]);
            }
        }
        Frame {
            width: width as u32,
            height: height as u32,
            bgrx,
        }
    }

    /// The picture mirrored left to right.
    fn flipped(frame: &Frame) -> Frame {
        let mut bgrx = Vec::new();
        for y in 0..frame.height as usize {
            for x in (0..frame.width as usize).rev() {
                let at = (y * frame.width as usize + x) * 4;
                bgrx.extend_from_slice(&frame.bgrx[at..at + 4]);
            }
        }
        Frame {
            width: frame.width,
            height: frame.height,
            bgrx,
        }
    }

    #[test]
    fn a_transform_the_compositor_applied_is_undone_for_each_of_the_eight() {
        let shown = numbered(3, 2);
        // `wl_output.transform`: the turns are counter-clockwise, and the flipped ones flip first and then turn.
        let apply = |transform: u32| {
            let base = if transform >= 4 {
                flipped(&shown)
            } else {
                shown.clone()
            };
            (0..transform % 4).fold(base, |picture, _| turned(&picture))
        };
        for transform in 0..8 {
            let buffer = apply(transform);
            assert_eq!(
                buffer.untransformed(transform),
                shown,
                "transform {transform}"
            );
        }
        assert_eq!(apply(1).width, 2, "a quarter turn swaps the sides");
        assert_eq!(
            shown.untransformed(9),
            shown,
            "an unknown value is left alone"
        );
    }

    fn screen() -> Screen {
        Screen {
            name: "A".to_owned(),
            x: 1920.0,
            y: 0.0,
            width: 1920.0,
            height: 1080.0,
        }
    }

    fn gradient(width: u32, height: u32) -> Frame {
        let mut bgrx = Vec::new();
        for y in 0..height {
            for x in 0..width {
                bgrx.extend_from_slice(&[
                    (x % 256) as u8,
                    (y % 256) as u8,
                    ((x + y) % 256) as u8,
                    255,
                ]);
            }
        }
        Frame {
            width,
            height,
            bgrx,
        }
    }

    #[test]
    fn a_region_of_an_output_further_right_is_found_by_its_own_corner() {
        let region = Rect {
            x: 2304.0,
            y: 216.0,
            width: 1152.0,
            height: 540.0,
        };
        let crop = region_crop(region, &screen(), 1920, 1080).unwrap();
        assert_eq!(
            crop,
            Crop {
                left: 384,
                top: 216,
                right: 1920 - 384 - 1152,
                bottom: 1080 - 216 - 540
            }
        );
    }

    #[test]
    fn a_picture_at_twice_the_scale_is_cut_at_twice_the_numbers() {
        let region = Rect {
            x: 1930.0,
            y: 10.0,
            width: 100.0,
            height: 50.5,
        };
        let crop = region_crop(region, &screen(), 3840, 2160).unwrap();
        assert_eq!((crop.left, crop.top), (20, 20));
        assert_eq!(3840 - crop.left - crop.right, 200);
        assert_eq!(2160 - crop.top - crop.bottom, 101);
    }

    #[test]
    fn a_region_outside_its_output_is_refused() {
        let region = Rect {
            x: 1900.0,
            y: 0.0,
            width: 100.0,
            height: 100.0,
        };
        assert!(region_crop(region, &screen(), 1920, 1080).is_err());
        let region = Rect {
            x: 3800.0,
            y: 0.0,
            width: 100.0,
            height: 100.0,
        };
        assert!(region_crop(region, &screen(), 1920, 1080).is_err());
    }

    #[test]
    fn a_crop_keeps_the_pixels_it_names() {
        let frame = gradient(40, 30);
        let part = frame.cropped(Crop {
            left: 5,
            top: 7,
            right: 10,
            bottom: 3,
        });
        assert_eq!((part.width, part.height), (25, 20));
        assert_eq!(&part.bgrx[..4], &[5, 7, 12, 255]);
        let last = part.bgrx.len() - 4;
        assert_eq!(&part.bgrx[last..], &[29, 26, 55, 255]);
    }

    #[test]
    fn pictures_are_pasted_where_their_outputs_are_and_cut_at_the_edge() {
        let mut canvas = Frame::black(6, 3);
        canvas.paste(&gradient(4, 3), 0, 0);
        canvas.paste(&gradient(4, 3), 4, 0);
        assert_eq!(&canvas.bgrx[..4], &gradient(4, 3).bgrx[..4]);
        let at = 4 * 4;
        assert_eq!(
            &canvas.bgrx[at..at + 4],
            &gradient(4, 3).bgrx[..4],
            "the second begins at column 4"
        );
        canvas.paste(&gradient(2, 2), 9, 0);
        assert_eq!(canvas.bgrx.len(), 6 * 3 * 4);
    }

    #[test]
    fn a_fitted_picture_is_cut_or_padded_at_the_bottom_right() {
        let frame = gradient(4, 4);
        let bigger = frame.fitted(6, 5);
        assert_eq!(&bigger.bgrx[..4], &frame.bgrx[..4]);
        assert_eq!(&bigger.bgrx[4 * 4..4 * 4 + 4], &[0, 0, 0, 0]);
        let smaller = frame.fitted(2, 2);
        assert_eq!(
            smaller.bgrx,
            frame
                .cropped(Crop {
                    left: 0,
                    top: 0,
                    right: 2,
                    bottom: 2
                })
                .bgrx
        );
    }

    #[test]
    fn a_png_comes_back_with_the_pixels_it_was_given() {
        let frame = gradient(33, 17);
        let path =
            std::env::temp_dir().join(format!("bingux-capture-test-{}.png", std::process::id()));
        frame.save_png(&path, false).unwrap();
        let back = Frame::load_png(&path).unwrap();
        std::fs::remove_file(&path).unwrap();
        assert_eq!(back, frame);
    }

    #[test]
    fn a_jpeg_is_written_at_the_size_of_the_picture() {
        let frame = gradient(64, 48);
        let path =
            std::env::temp_dir().join(format!("bingux-capture-test-{}.jpg", std::process::id()));
        frame.save_jpeg(&path, 90).unwrap();
        let bytes = std::fs::read(&path).unwrap();
        std::fs::remove_file(&path).unwrap();
        assert_eq!(&bytes[..2], &[0xff, 0xd8], "a JPEG starts with its marker");
    }

    #[test]
    fn video_sizes_are_even_and_bounded_by_the_height() {
        assert_eq!(video_size(1920, 1080, 1080), (1920, 1080));
        assert_eq!(video_size(2560, 1440, 1080), (1920, 1080));
        assert_eq!(video_size(3840, 2160, 0), (3840, 2160));
        assert_eq!(video_size(1001, 601, 0), (1000, 600));
        assert_eq!(video_size(1, 1, 0), (2, 2));
    }

    #[test]
    fn the_bitrate_follows_the_pixels_and_the_frame_rate() {
        assert_eq!(bitrate(Quality::Balanced, 1920, 1080, 30), 6000);
        assert_eq!(bitrate(Quality::Balanced, 1920, 1080, 60), 12000);
        assert_eq!(bitrate(Quality::Compact, 640, 360, 15), 500);
        assert_eq!(bitrate(Quality::High, 7680, 4320, 60), 60000);
    }
}
