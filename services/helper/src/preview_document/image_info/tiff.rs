//! TIFF structure: the directory reader the picture facts use for TIFF files themselves and for the EXIF blocks of JPEG, PNG and
//! WebP, and the colour-space rules of TIFF files.
//!
//! The pixel-mode table follows the layouts that image libraries commonly name: the file's byte order, photometric interpretation, sample
//! format, fill order, bits per sample and extra samples decide the mode, and a combination that is not in it has no colour space.

use super::{Facts, Memory, ReadAt, exif_date};

/// One directory entry: the value is in `field` when it fits there, and at the offset `field` holds when it does not.
pub(super) struct Entry {
    tag: u16,
    kind: u16,
    count: u64,
    field: [u8; 8],
}

pub(super) struct Tiff<'a> {
    source: &'a dyn ReadAt,
    big: bool,
    little_endian: bool,
    pub first: u64,
}

/// A directory this large is not a picture's.
const MAX_ENTRIES: u64 = 65_535;

impl<'a> Tiff<'a> {
    pub fn open(source: &'a dyn ReadAt) -> Option<Self> {
        let head = source.read_at(0, 8)?;
        let little_endian = match &head[..2] {
            b"II" => true,
            b"MM" => false,
            _ => return None,
        };
        let mut tiff = Self {
            source,
            big: false,
            little_endian,
            first: 0,
        };
        match tiff.u16(&head[2..4]) {
            42 => tiff.first = u64::from(tiff.u32(&head[4..8])),
            43 => {
                let more = source.read_at(0, 16)?;
                if tiff.u16(&more[4..6]) != 8 {
                    return None;
                }
                tiff.big = true;
                tiff.first = tiff.u64(&more[8..16]);
            }
            _ => return None,
        }
        Some(tiff)
    }

    fn u16(&self, bytes: &[u8]) -> u16 {
        let bytes = [bytes[0], bytes[1]];
        if self.little_endian {
            u16::from_le_bytes(bytes)
        } else {
            u16::from_be_bytes(bytes)
        }
    }

    fn u32(&self, bytes: &[u8]) -> u32 {
        let bytes = [bytes[0], bytes[1], bytes[2], bytes[3]];
        if self.little_endian {
            u32::from_le_bytes(bytes)
        } else {
            u32::from_be_bytes(bytes)
        }
    }

    fn u64(&self, bytes: &[u8]) -> u64 {
        let bytes: [u8; 8] = bytes[..8].try_into().expect("eight bytes");
        if self.little_endian {
            u64::from_le_bytes(bytes)
        } else {
            u64::from_be_bytes(bytes)
        }
    }

    /// The entries of the directory at `offset`.
    pub fn entries(&self, offset: u64) -> Option<Vec<Entry>> {
        let (count_size, entry_size) = if self.big { (8, 20) } else { (2, 12) };
        let head = self.source.read_at(offset, count_size)?;
        let count = if self.big {
            self.u64(&head)
        } else {
            u64::from(self.u16(&head))
        };
        if count > MAX_ENTRIES {
            return None;
        }
        let table = self.source.read_at(
            offset.checked_add(count_size as u64)?,
            count as usize * entry_size,
        )?;
        Some(
            table
                .chunks_exact(entry_size)
                .map(|raw| {
                    let mut field = [0u8; 8];
                    let (count, value) = if self.big {
                        (self.u64(&raw[4..12]), &raw[12..20])
                    } else {
                        (u64::from(self.u32(&raw[4..8])), &raw[8..12])
                    };
                    field[..value.len()].copy_from_slice(value);
                    Entry {
                        tag: self.u16(&raw[0..2]),
                        kind: self.u16(&raw[2..4]),
                        count,
                        field,
                    }
                })
                .collect(),
        )
    }

    fn unit(kind: u16) -> usize {
        match kind {
            1 | 2 | 6 | 7 => 1,
            3 | 8 => 2,
            4 | 9 | 11 | 13 => 4,
            5 | 10 | 12 | 16 | 17 | 18 => 8,
            _ => 0,
        }
    }

    /// The value of `entry` as it lies in the file.
    fn raw(&self, entry: &Entry) -> Option<Vec<u8>> {
        let total =
            usize::try_from(entry.count.checked_mul(Self::unit(entry.kind) as u64)?).ok()?;
        if total == 0 {
            return None;
        }
        if total <= if self.big { 8 } else { 4 } {
            return Some(entry.field[..total].to_vec());
        }
        let offset = if self.big {
            self.u64(&entry.field)
        } else {
            u64::from(self.u32(&entry.field))
        };
        self.source.read_at(offset, total)
    }

    /// The whole numbers of an integer entry.
    fn numbers(&self, entry: &Entry) -> Option<Vec<u64>> {
        let size = match entry.kind {
            1 => 1,
            3 => 2,
            4 | 13 => 4,
            16 => 8,
            _ => return None,
        };
        let raw = self.raw(entry)?;
        Some(
            raw.chunks_exact(size)
                .map(|bytes| match size {
                    1 => u64::from(bytes[0]),
                    2 => u64::from(self.u16(bytes)),
                    4 => u64::from(self.u32(bytes)),
                    _ => self.u64(bytes),
                })
                .collect(),
        )
    }

    /// The first number of a rational or integer entry; a rational with a zero denominator is not a number.
    fn rational(&self, entry: &Entry) -> Option<f64> {
        if entry.kind == 5 {
            let raw = self.raw(entry)?;
            let (numerator, denominator) = (self.u32(&raw[..4]), self.u32(&raw[4..8]));
            return Some(if denominator == 0 {
                f64::NAN
            } else {
                f64::from(numerator) / f64::from(denominator)
            });
        }
        self.numbers(entry)?.first().map(|&value| value as f64)
    }

    fn ascii(&self, entry: &Entry) -> Option<String> {
        if entry.kind != 2 {
            return None;
        }
        let raw = self.raw(entry)?;
        let text = raw.split(|&byte| byte == 0).next()?;
        Some(String::from_utf8_lossy(text).into_owned())
    }

    /// `DateTimeOriginal` from the EXIF directory that the directory `entries` points to.
    fn created(&self, entries: &[Entry]) -> Option<String> {
        let pointer = *self.numbers(find(entries, 34665)?)?.first()?;
        let exif = self.entries(pointer)?;
        exif_date(&self.ascii(find(&exif, 36867)?)?)
    }
}

fn find(entries: &[Entry], tag: u16) -> Option<&Entry> {
    entries.iter().find(|entry| entry.tag == tag)
}

/// The shooting date of an EXIF block (a TIFF structure, without the `Exif\0\0` prefix).
pub(super) fn exif_created(blob: &[u8]) -> Option<String> {
    let memory = Memory(blob);
    let tiff = Tiff::open(&memory)?;
    let entries = tiff.entries(tiff.first)?;
    tiff.created(&entries)
}

/// The resolution of a JPEG whose JFIF header gives none: the EXIF horizontal resolution for both directions, in dots per inch,
/// or 72 when the block has no usable one.
pub(super) fn exif_resolution(blob: &[u8]) -> (f64, f64) {
    let usable = || {
        let memory = Memory(blob);
        let tiff = Tiff::open(&memory)?;
        let entries = tiff.entries(tiff.first)?;
        let unit = *tiff.numbers(find(&entries, 0x0128)?)?.first()?;
        let mut dpi = tiff.rational(find(&entries, 0x011A)?)?;
        if dpi.is_nan() {
            return None;
        }
        if unit == 3 {
            dpi *= 2.54;
        }
        Some((dpi, dpi))
    };
    usable().unwrap_or((72.0, 72.0))
}

/// The registered TIFF compression schemes.
fn known_compression(code: u64) -> bool {
    matches!(
        code,
        1..=8 | 32771 | 32773 | 32809 | 32946 | 34676 | 34677 | 34925 | 50000 | 50001
    )
}

/// More samples per pixel than this are refused.
const MAX_SAMPLES_PER_PIXEL: u64 = 6;

pub(super) fn facts(source: &dyn ReadAt) -> Facts {
    read(source).unwrap_or_default()
}

fn read(source: &dyn ReadAt) -> Option<Facts> {
    let tiff = Tiff::open(source)?;
    let entries = tiff.entries(tiff.first)?;
    let numbers = |tag| find(&entries, tag).and_then(|entry| tiff.numbers(entry));
    let first = |tag| numbers(tag).and_then(|values| values.first().copied());

    let compression = first(259).unwrap_or(1);
    if !known_compression(compression) {
        return None;
    }
    // The size tags must be there.
    find(&entries, 256)?;
    find(&entries, 257)?;
    let mut photo = first(262).unwrap_or(0);
    if compression == 6 {
        photo = 6;
    }
    let fill_order = first(266).unwrap_or(1);
    let mut sample_format = numbers(339).unwrap_or_else(|| vec![1]);
    if sample_format.len() > 1 && sample_format.iter().all(|&value| value == 1) {
        sample_format = vec![1];
    }
    let mut bits = numbers(258).unwrap_or_else(|| vec![1]);
    let extra = numbers(338).unwrap_or_default();
    let samples = first(277).unwrap_or(if compression == 6 && matches!(photo, 2 | 6) {
        3
    } else {
        1
    });
    if samples > MAX_SAMPLES_PER_PIXEL {
        return None;
    }
    let samples = samples as usize;
    if samples < bits.len() {
        bits.truncate(samples);
    } else if samples > bits.len() && bits.len() == 1 {
        bits = vec![bits[0]; samples];
    }
    if bits.len() != samples {
        return None;
    }
    let mode = pixel_mode(
        !tiff.little_endian,
        photo,
        &sample_format,
        fill_order,
        &bits,
        &extra,
    )?;

    let mut facts = Facts {
        mode: Some(mode),
        ..Facts::default()
    };
    let resolution = |tag| find(&entries, tag).map_or(Some(1.0), |entry| tiff.rational(entry));
    if let (Some(x), Some(y)) = (resolution(282), resolution(283))
        && x != 0.0
        && y != 0.0
    {
        facts.dpi = match first(296) {
            Some(2) | None => Some((x, y)),
            Some(3) => Some((x * 2.54, y * 2.54)),
            Some(_) => None,
        };
    }
    facts.icc = find(&entries, 34675).and_then(|entry| tiff.raw(entry));
    facts.created = tiff.created(&entries);
    Some(facts)
}

/// `(byte order, photometric, sample format, fill order, bits per sample, extra samples, mode)`; the byte order is `I` (little
/// endian), `M` (big endian) or `*` (either).
type Row = (
    u8,
    u64,
    &'static [u64],
    u64,
    &'static [u64],
    &'static [u64],
    &'static str,
);

fn pixel_mode(
    big_endian: bool,
    photo: u64,
    format: &[u64],
    fill: u64,
    bits: &[u64],
    extra: &[u64],
) -> Option<&'static str> {
    let order = if big_endian { b'M' } else { b'I' };
    PIXEL_MODES
        .iter()
        .find(|row| {
            (row.0 == b'*' || row.0 == order)
                && row.1 == photo
                && row.2 == format
                && row.3 == fill
                && row.4 == bits
                && row.5 == extra
        })
        .map(|row| row.6)
}

const PIXEL_MODES: &[Row] = &[
    (b'*', 0, &[1], 1, &[1], &[], "1"),
    (b'*', 0, &[1], 2, &[1], &[], "1"),
    (b'*', 1, &[1], 1, &[1], &[], "1"),
    (b'*', 1, &[1], 2, &[1], &[], "1"),
    (b'*', 0, &[1], 1, &[2], &[], "L"),
    (b'*', 0, &[1], 2, &[2], &[], "L"),
    (b'*', 1, &[1], 1, &[2], &[], "L"),
    (b'*', 1, &[1], 2, &[2], &[], "L"),
    (b'*', 0, &[1], 1, &[4], &[], "L"),
    (b'*', 0, &[1], 2, &[4], &[], "L"),
    (b'*', 1, &[1], 1, &[4], &[], "L"),
    (b'*', 1, &[1], 2, &[4], &[], "L"),
    (b'*', 0, &[1], 1, &[8], &[], "L"),
    (b'*', 0, &[1], 2, &[8], &[], "L"),
    (b'*', 1, &[1], 1, &[8], &[], "L"),
    (b'*', 1, &[2], 1, &[8], &[], "L"),
    (b'*', 1, &[1], 2, &[8], &[], "L"),
    (b'I', 1, &[1], 1, &[12], &[], "I;16"),
    (b'I', 0, &[1], 1, &[16], &[], "I;16"),
    (b'I', 1, &[1], 1, &[16], &[], "I;16"),
    (b'M', 1, &[1], 1, &[16], &[], "I;16B"),
    (b'I', 1, &[1], 2, &[16], &[], "I;16"),
    (b'*', 1, &[2], 1, &[16], &[], "I"),
    (b'*', 0, &[3], 1, &[32], &[], "F"),
    (b'I', 1, &[1], 1, &[32], &[], "I"),
    (b'*', 1, &[2], 1, &[32], &[], "I"),
    (b'*', 1, &[3], 1, &[32], &[], "F"),
    (b'*', 1, &[1], 1, &[8, 8], &[2], "LA"),
    (b'*', 2, &[1], 1, &[8, 8, 8], &[], "RGB"),
    (b'*', 2, &[1], 2, &[8, 8, 8], &[], "RGB"),
    (b'*', 2, &[1], 1, &[8, 8, 8, 8], &[], "RGBA"),
    (b'*', 2, &[1], 1, &[8, 8, 8, 8], &[0], "RGB"),
    (b'*', 2, &[1], 1, &[8, 8, 8, 8, 8], &[0, 0], "RGB"),
    (b'*', 2, &[1], 1, &[8, 8, 8, 8, 8, 8], &[0, 0, 0], "RGB"),
    (b'*', 2, &[1], 1, &[8, 8, 8, 8], &[1], "RGBA"),
    (b'*', 2, &[1], 1, &[8, 8, 8, 8, 8], &[1, 0], "RGBA"),
    (b'*', 2, &[1], 1, &[8, 8, 8, 8, 8, 8], &[1, 0, 0], "RGBA"),
    (b'*', 2, &[1], 1, &[8, 8, 8, 8], &[2], "RGBA"),
    (b'*', 2, &[1], 1, &[8, 8, 8, 8, 8], &[2, 0], "RGBA"),
    (b'*', 2, &[1], 1, &[8, 8, 8, 8, 8, 8], &[2, 0, 0], "RGBA"),
    (b'*', 2, &[1], 1, &[8, 8, 8, 8], &[999], "RGBA"),
    (b'*', 2, &[1], 1, &[16, 16, 16], &[], "RGB"),
    (b'*', 2, &[1], 1, &[16, 16, 16, 16], &[], "RGBA"),
    (b'*', 2, &[1], 1, &[16, 16, 16, 16], &[0], "RGB"),
    (b'*', 2, &[1], 1, &[16, 16, 16, 16], &[1], "RGBA"),
    (b'*', 2, &[1], 1, &[16, 16, 16, 16], &[2], "RGBA"),
    (b'*', 3, &[1], 1, &[1], &[], "P"),
    (b'*', 3, &[1], 2, &[1], &[], "P"),
    (b'*', 3, &[1], 1, &[2], &[], "P"),
    (b'*', 3, &[1], 2, &[2], &[], "P"),
    (b'*', 3, &[1], 1, &[4], &[], "P"),
    (b'*', 3, &[1], 2, &[4], &[], "P"),
    (b'*', 3, &[1], 1, &[8], &[], "P"),
    (b'I', 3, &[1], 1, &[8, 8], &[0], "P"),
    (b'*', 3, &[1], 1, &[8, 8], &[2], "PA"),
    (b'*', 3, &[1], 2, &[8], &[], "P"),
    (b'*', 5, &[1], 1, &[8, 8, 8, 8], &[], "CMYK"),
    (b'*', 5, &[1], 1, &[8, 8, 8, 8, 8], &[0], "CMYK"),
    (b'*', 5, &[1], 1, &[8, 8, 8, 8, 8, 8], &[0, 0], "CMYK"),
    (b'*', 5, &[1], 1, &[16, 16, 16, 16], &[], "CMYK"),
    (b'*', 6, &[1], 1, &[8], &[], "L"),
    (b'*', 6, &[1], 1, &[8, 8, 8], &[], "RGB"),
    (b'*', 8, &[1], 1, &[8, 8, 8], &[], "LAB"),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_mode_follows_the_pixel_layout() {
        assert_eq!(pixel_mode(false, 2, &[1], 1, &[8, 8, 8], &[]), Some("RGB"));
        assert_eq!(
            pixel_mode(true, 2, &[1], 1, &[8, 8, 8, 8], &[2]),
            Some("RGBA")
        );
        assert_eq!(pixel_mode(false, 1, &[1], 1, &[16], &[]), Some("I;16"));
        assert_eq!(pixel_mode(true, 1, &[1], 1, &[16], &[]), Some("I;16B"));
        assert_eq!(pixel_mode(false, 1, &[1], 1, &[7], &[]), None);
    }

    #[test]
    fn a_missing_or_zero_denominator_is_not_a_resolution() {
        let blob = |numerator: u32, denominator: u32| {
            let mut data = b"II*\0\x08\0\0\0\x02\0".to_vec();
            data.extend([0x1a, 0x01, 5, 0, 1, 0, 0, 0, 0x26, 0, 0, 0]);
            data.extend([0x28, 0x01, 3, 0, 1, 0, 0, 0, 3, 0, 0, 0]);
            data.extend([0; 4]);
            data.extend(numerator.to_le_bytes());
            data.extend(denominator.to_le_bytes());
            data
        };
        assert_eq!(exif_resolution(&blob(100, 1)), (254.0, 254.0));
        assert_eq!(exif_resolution(&blob(0, 0)), (72.0, 72.0));
        assert_eq!(
            exif_resolution(b"II*\0\x08\0\0\0\0\0\0\0\0\0"),
            (72.0, 72.0)
        );
    }
}
