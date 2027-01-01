//! The facts a picture carries about itself: colour space, resolution, the date it was taken and its colour profile.
//!
//! Only what is embedded is reported; an absent date or profile is left out, never invented. The structure of PNG, JPEG, GIF,
//! WebP, BMP, TIFF, ICO, ICNS, TGA, PNM, XBM and XPM files is read directly (see [`tiff`] and [`simple`]); a file in any other
//! format has no facts. The colour space is the pixel mode the file declares, named in words where there is a common name.

mod simple;
mod tiff;

use std::fs::File;
use std::io::Read;
use std::os::unix::fs::FileExt;
use std::path::Path;

use serde_json::{Map, Value};

/// The most bytes of one block (a metadata chunk, a profile) that is read.
const MAX_BLOCK: usize = 16 * 1024 * 1024;

/// Random access to the bytes of a file or an in-memory block; a read past the end gives `None`.
pub(super) trait ReadAt {
    fn read_at(&self, offset: u64, len: usize) -> Option<Vec<u8>>;
}

struct Source {
    file: File,
    len: u64,
}

impl Source {
    fn open(path: &Path) -> Option<Self> {
        let file = File::open(path).ok()?;
        let len = file.metadata().ok()?.len();
        Some(Self { file, len })
    }

    /// Up to `len` bytes from the start.
    fn head(&self, len: usize) -> Vec<u8> {
        let len = usize::try_from(self.len).map_or(len, |size| size.min(len));
        self.read_at(0, len).unwrap_or_default()
    }
}

impl ReadAt for Source {
    fn read_at(&self, offset: u64, len: usize) -> Option<Vec<u8>> {
        if len > MAX_BLOCK || offset.checked_add(len as u64)? > self.len {
            return None;
        }
        let mut data = vec![0; len];
        self.file.read_exact_at(&mut data, offset).ok()?;
        Some(data)
    }
}

pub(super) struct Memory<'a>(pub &'a [u8]);

impl ReadAt for Memory<'_> {
    fn read_at(&self, offset: u64, len: usize) -> Option<Vec<u8>> {
        let start = usize::try_from(offset).ok()?;
        self.0
            .get(start..start.checked_add(len)?)
            .map(<[u8]>::to_vec)
    }
}

#[derive(Default)]
pub(super) struct Facts {
    mode: Option<&'static str>,
    dpi: Option<(f64, f64)>,
    icc: Option<Vec<u8>>,
    created: Option<String>,
}

pub fn metadata(path: &Path) -> Value {
    let mut result = Map::new();
    let Some(source) = Source::open(path) else {
        return Value::Object(result);
    };
    let facts = read(&source);
    if let Some(mode) = facts.mode {
        let name = match mode {
            "L" => "Greyscale",
            "LA" => "Greyscale with alpha",
            "RGBA" => "RGB with alpha",
            "P" => "Indexed colour",
            other => other,
        };
        result.insert("colourSpace".to_owned(), Value::String(name.to_owned()));
    }
    if let Some((x, y)) = facts.dpi {
        result.insert(
            "resolution".to_owned(),
            Value::String(format!("{} × {} dpi", dots(x), dots(y))),
        );
    }
    if let Some(date) = facts.created {
        result.insert("contentCreated".to_owned(), Value::String(date));
    }
    if let Some(description) = facts
        .icc
        .as_deref()
        .filter(|profile| !profile.is_empty())
        .and_then(icc_description)
    {
        result.insert("colourProfile".to_owned(), Value::String(description));
    }
    Value::Object(result)
}

/// A resolution as a whole number of dots.
fn dots(value: f64) -> String {
    if value.is_nan() {
        "nan".to_owned()
    } else {
        format!("{value:.0}")
    }
}

fn read(source: &Source) -> Facts {
    let head = source.head(64);
    if head.starts_with(b"\x89PNG\r\n\x1a\n") {
        png(source)
    } else if head.starts_with(&[0xff, 0xd8, 0xff]) {
        jpeg(source)
    } else if head.starts_with(b"GIF87a") || head.starts_with(b"GIF89a") {
        gif(source)
    } else if head.len() >= 16
        && &head[..4] == b"RIFF"
        && &head[8..12] == b"WEBP"
        && matches!(&head[12..16], b"VP8 " | b"VP8X" | b"VP8L")
    {
        webp(source)
    } else if head.starts_with(b"BM") {
        bmp(source)
    } else if head.starts_with(b"II*\0")
        || head.starts_with(b"MM\0*")
        || head.starts_with(b"II+\0")
        || head.starts_with(b"MM\0+")
    {
        tiff::facts(source)
    } else if head.starts_with(b"\0\0\x01\0") {
        simple::ico(source)
    } else if head.starts_with(b"icns") {
        Facts {
            mode: Some("RGBA"),
            ..Facts::default()
        }
    } else if head.starts_with(b"/* XPM */") {
        simple::xpm(source)
    } else if head.starts_with(b"P") && simple::is_pnm_magic(&head) {
        simple::pnm(&source.head(512))
    } else if head.trim_ascii_start().starts_with(b"#define") {
        simple::xbm(&source.head(512))
    } else {
        simple::tga(&head)
    }
}

fn be32(data: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes(data.get(at..at + 4)?.try_into().ok()?))
}

fn le32(data: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(data.get(at..at + 4)?.try_into().ok()?))
}

fn le16(data: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(data.get(at..at + 2)?.try_into().ok()?))
}

fn be16(data: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_be_bytes(data.get(at..at + 2)?.try_into().ok()?))
}

/// The mode of a PNG with this bit depth and colour type.
pub(super) fn png_mode(depth: u8, colour_type: u8) -> Option<&'static str> {
    match (depth, colour_type) {
        (1, 0) => Some("1"),
        (2 | 4 | 8, 0) => Some("L"),
        (16, 0) => Some("I;16"),
        (8 | 16, 2) => Some("RGB"),
        (1 | 2 | 4 | 8, 3) => Some("P"),
        (8, 4) => Some("LA"),
        (16, 4) | (8 | 16, 6) => Some("RGBA"),
        _ => None,
    }
}

fn png(source: &Source) -> Facts {
    /// A PNG has no more chunks than this in practice.
    const MAX_CHUNKS: usize = 100_000;
    let mut facts = Facts::default();
    let mut exif = None;
    let mut text_exif = None;
    let mut at = 8u64;
    for _ in 0..MAX_CHUNKS {
        let Some(head) = source.read_at(at, 8) else {
            break;
        };
        let length = u64::from(be32(&head, 0).unwrap_or(0));
        let body_at = at + 8;
        let body = |limit: u64| {
            (length <= limit)
                .then(|| source.read_at(body_at, length as usize))
                .flatten()
        };
        match &head[4..8] {
            b"IHDR" => {
                let Some(body) = body(64) else {
                    return Facts::default();
                };
                if body.len() < 13 {
                    return Facts::default();
                }
                facts.mode = png_mode(body[8], body[9]);
                if facts.mode.is_none() {
                    return Facts::default();
                }
            }
            b"pHYs" => {
                if let Some(body) = body(64)
                    && body.len() >= 9
                    && body[8] == 1
                    && let (Some(x), Some(y)) = (be32(&body, 0), be32(&body, 4))
                {
                    facts.dpi = Some((f64::from(x) * 0.0254, f64::from(y) * 0.0254));
                }
            }
            b"iCCP" => {
                if let Some(body) = body(MAX_BLOCK as u64)
                    && let Some(end) = body.iter().position(|&byte| byte == 0)
                    && let Some(compressed) = body.get(end + 2..)
                {
                    facts.icc = inflate(compressed);
                }
            }
            b"eXIf" => exif = body(MAX_BLOCK as u64),
            b"tEXt" | b"zTXt" => {
                if text_exif.is_none()
                    && let Some(body) = body(MAX_BLOCK as u64)
                {
                    text_exif = raw_profile_exif(&head[4..8], &body);
                }
            }
            b"IEND" => break,
            _ => {}
        }
        at = body_at + length + 4;
    }
    if let Some(blob) = exif.as_deref().or(text_exif.as_deref()) {
        facts.created = tiff::exif_created(blob.strip_prefix(b"Exif\0\0").unwrap_or(blob));
    }
    facts
}

fn inflate(compressed: &[u8]) -> Option<Vec<u8>> {
    let mut data = Vec::new();
    flate2::read::ZlibDecoder::new(compressed)
        .take(4 * MAX_BLOCK as u64)
        .read_to_end(&mut data)
        .ok()?;
    Some(data)
}

/// The EXIF block of a PNG that keeps it as a hexadecimal text profile.
fn raw_profile_exif(kind: &[u8], body: &[u8]) -> Option<Vec<u8>> {
    let keyword_end = body.iter().position(|&byte| byte == 0)?;
    if &body[..keyword_end] != b"Raw profile type exif" {
        return None;
    }
    let text = if kind == b"zTXt" {
        inflate(body.get(keyword_end + 2..)?)?
    } else {
        body.get(keyword_end + 1..)?.to_vec()
    };
    let text = String::from_utf8(text).ok()?;
    // The profile is a name line, a length line, then the hexadecimal digits in lines.
    let digits: String = text.split('\n').skip(3).collect();
    let digits = digits.as_bytes();
    if digits.len() % 2 != 0 {
        return None;
    }
    digits
        .chunks_exact(2)
        .map(|pair| u8::from_str_radix(std::str::from_utf8(pair).ok()?, 16).ok())
        .collect()
}

fn jpeg(source: &Source) -> Facts {
    let mut facts = Facts::default();
    let mut profile_parts: Vec<Vec<u8>> = Vec::new();
    let mut exif: Option<Vec<u8>> = None;
    let mut at = 2u64;
    let mut seen_frame = false;
    while let Some(head) = source.read_at(at, 4) {
        if head[0] != 0xff {
            break;
        }
        let marker = head[1];
        if marker == 0xff {
            at += 1;
            continue;
        }
        if marker == 0xda || marker == 0xd9 {
            break;
        }
        // Markers without a length: restart markers and the temporary one.
        if marker == 0x01 || (0xd0..=0xd7).contains(&marker) {
            at += 2;
            continue;
        }
        let length = u64::from(u16::from_be_bytes([head[2], head[3]]));
        if length < 2 {
            break;
        }
        let Some(body) = source.read_at(at + 4, length as usize - 2) else {
            break;
        };
        match marker {
            0xe0 if body.starts_with(b"JFIF") && body.len() >= 12 => {
                let (x, y) = (
                    f64::from(be16(&body, 8).unwrap_or(0)),
                    f64::from(be16(&body, 10).unwrap_or(0)),
                );
                match body[7] {
                    1 => facts.dpi = Some((x, y)),
                    2 => facts.dpi = Some((x * 2.54, y * 2.54)),
                    _ => {}
                }
            }
            0xe1 if body.starts_with(b"Exif\0\0") && exif.is_none() => {
                exif = Some(body[6..].to_vec())
            }
            0xe2 if !seen_frame && body.starts_with(b"ICC_PROFILE\0") && body.len() >= 14 => {
                profile_parts.push(body)
            }
            0xc0..=0xcf if !matches!(marker, 0xc4 | 0xc8 | 0xcc) && body.len() >= 6 => {
                if !seen_frame {
                    facts.mode = match body[5] {
                        1 => Some("L"),
                        3 => Some("RGB"),
                        4 => Some("CMYK"),
                        _ => return Facts::default(),
                    };
                }
                seen_frame = true;
            }
            _ => {}
        }
        at += 2 + length;
    }
    if !profile_parts.is_empty() {
        profile_parts.sort();
        if usize::from(profile_parts[0][13]) == profile_parts.len() {
            facts.icc = Some(
                profile_parts
                    .iter()
                    .flat_map(|part| part[14..].iter().copied())
                    .collect(),
            );
        }
    }
    if let Some(blob) = &exif {
        if facts.dpi.is_none() {
            facts.dpi = Some(tiff::exif_resolution(blob));
        }
        facts.created = tiff::exif_created(blob);
    }
    facts
}

fn webp(source: &Source) -> Facts {
    /// An animated file holds one chunk per frame.
    const MAX_CHUNKS: usize = 100_000;
    let mut facts = Facts {
        mode: Some("RGB"),
        ..Facts::default()
    };
    let mut exif = None;
    let mut at = 12u64;
    for _ in 0..MAX_CHUNKS {
        let Some(head) = source.read_at(at, 8) else {
            break;
        };
        let length = u64::from(le32(&head, 4).unwrap_or(0));
        let body_at = at + 8;
        let body = |limit: u64| {
            (length <= limit)
                .then(|| source.read_at(body_at, length as usize))
                .flatten()
        };
        match &head[..4] {
            b"VP8X" => {
                if body(64).is_some_and(|body| body.first().is_some_and(|flags| flags & 0x10 != 0))
                {
                    facts.mode = Some("RGBA");
                }
            }
            b"VP8L" => {
                if body(64).is_some_and(|body| body.len() >= 5 && body[4] & 0x10 != 0) {
                    facts.mode = Some("RGBA");
                }
            }
            b"ICCP" => facts.icc = body(MAX_BLOCK as u64),
            b"EXIF" => exif = body(MAX_BLOCK as u64),
            _ => {}
        }
        at = body_at + length + (length & 1);
    }
    if let Some(blob) = exif
        .as_deref()
        .map(|blob| blob.strip_prefix(b"Exif\0\0").unwrap_or(blob))
    {
        facts.created = tiff::exif_created(blob);
    }
    facts
}

/// Whether a GIF colour table is anything but the greyscale ramp that an image without a palette implies.
fn palette_needed(table: &[u8]) -> bool {
    table
        .chunks_exact(3)
        .enumerate()
        .any(|(index, rgb)| !(rgb[0] == rgb[1] && rgb[1] == rgb[2] && usize::from(rgb[0]) == index))
}

fn gif(source: &Source) -> Facts {
    let Some(head) = source.read_at(0, 13) else {
        return Facts::default();
    };
    let mut at = 13u64;
    let mut global = false;
    if head[10] & 0x80 != 0 {
        let size = 3usize << ((head[10] & 7) + 1);
        let Some(table) = source.read_at(at, size) else {
            return Facts::default();
        };
        global = palette_needed(&table);
        at += size as u64;
    }
    let mut local = None;
    loop {
        let Some(block) = source.read_at(at, 1) else {
            return Facts::default();
        };
        match block[0] {
            0x21 => {
                at += 2;
                loop {
                    let Some(size) = source.read_at(at, 1) else {
                        return Facts::default();
                    };
                    at += 1 + u64::from(size[0]);
                    if size[0] == 0 {
                        break;
                    }
                }
            }
            0x2c => {
                let Some(descriptor) = source.read_at(at + 1, 9) else {
                    return Facts::default();
                };
                if descriptor[8] & 0x80 != 0 {
                    let size = 3usize << ((descriptor[8] & 7) + 1);
                    let Some(table) = source.read_at(at + 10, size) else {
                        return Facts::default();
                    };
                    local = Some(palette_needed(&table));
                }
                break;
            }
            _ => return Facts::default(),
        }
    }
    Facts {
        mode: Some(if local.unwrap_or(global) { "P" } else { "L" }),
        ..Facts::default()
    }
}

fn bmp(source: &Source) -> Facts {
    read_bmp(source).unwrap_or_default()
}

fn read_bmp(source: &Source) -> Option<Facts> {
    let header_size = le32(&source.read_at(14, 4)?, 0)? as usize;
    let header = source.read_at(18, header_size.checked_sub(4)?)?;
    let mut facts = Facts::default();
    let (bits, compression, colours, padding);
    match header_size {
        12 => {
            bits = u32::from(le16(&header, 6)?);
            compression = 0;
            colours = 0;
            padding = 3;
        }
        40 | 52 | 56 | 64 | 108 | 124 => {
            bits = u32::from(le16(&header, 10)?);
            compression = le32(&header, 12)?;
            colours = le32(&header, 28)?;
            padding = 4;
            facts.dpi = Some((
                f64::from(le32(&header, 20)?) / 39.3701,
                f64::from(le32(&header, 24)?) / 39.3701,
            ));
        }
        _ => return None,
    }
    let colours = if colours == 0 {
        1u64 << bits.min(40)
    } else {
        u64::from(colours)
    };
    let mut mode = match bits {
        1 | 4 | 8 => "P",
        16 | 24 | 32 => "RGB",
        _ => return None,
    };
    let mut palette_at = 14 + header_size as u64;
    match compression {
        3 => {
            let (red, green, blue, alpha) = if header_size >= 52 {
                (
                    le32(&header, 36)?,
                    le32(&header, 40)?,
                    le32(&header, 44)?,
                    if header_size >= 56 {
                        le32(&header, 48)?
                    } else {
                        0
                    },
                )
            } else {
                let masks = source.read_at(palette_at, 12)?;
                palette_at += 12;
                (le32(&masks, 0)?, le32(&masks, 4)?, le32(&masks, 8)?, 0)
            };
            match bits {
                32 => {
                    // Layouts the reader supports; the ones with an alpha mask are shown as RGB with alpha.
                    const WITH_ALPHA: [(u32, u32, u32, u32); 5] = [
                        (0xff00_0000, 0x00ff_0000, 0x0000_ff00, 0xff),
                        (0xff, 0xff00, 0x00ff_0000, 0xff00_0000),
                        (0x00ff_0000, 0xff00, 0xff, 0xff00_0000),
                        (0xff00_0000, 0xff00, 0xff, 0x00ff_0000),
                        (0, 0, 0, 0),
                    ];
                    const WITHOUT_ALPHA: [(u32, u32, u32, u32); 3] = [
                        (0x00ff_0000, 0xff00, 0xff, 0),
                        (0xff00_0000, 0x00ff_0000, 0xff00, 0),
                        (0xff00_0000, 0xff00, 0xff, 0),
                    ];
                    let layout = (red, green, blue, alpha);
                    if WITH_ALPHA.contains(&layout) {
                        mode = "RGBA";
                    } else if !WITHOUT_ALPHA.contains(&layout) {
                        return None;
                    }
                }
                24 if (red, green, blue) == (0x00ff_0000, 0xff00, 0xff) => {}
                16 if matches!(
                    (red, green, blue),
                    (0xf800, 0x07e0, 0x1f) | (0x7c00, 0x03e0, 0x1f)
                ) => {}
                _ => return None,
            }
        }
        0..=2 => {}
        _ => return None,
    }
    if mode == "P" {
        if colours == 0 || colours > 65536 {
            return None;
        }
        let palette = source.read_at(palette_at, padding * colours as usize)?;
        let grey = (0..colours as usize).all(|index| {
            let value = if colours == 2 { [0, 255][index] } else { index };
            palette[index * padding..index * padding + 3]
                .iter()
                .all(|&channel| usize::from(channel) == value)
        });
        if colours > 256 && !grey {
            // Palette indices past 255 cannot be named by one byte.
            return None;
        }
        mode = match (grey, colours) {
            (true, 2) => "1",
            (true, _) => "L",
            _ => "P",
        };
    }
    facts.mode = Some(mode);
    Some(facts)
}

/// `2024:05:01 10:20:30` as `2024-05-01T10:20:30`: the way a camera writes the date, with a real calendar date and time of day.
pub(super) fn exif_date(text: &str) -> Option<String> {
    /// A one- or two-digit number of at most `max`, at least `min`: two digits when both are digits and the pair is in range.
    fn number(rest: &mut &str, min: u32, max: u32) -> Option<u32> {
        let digits: Vec<u32> = rest
            .chars()
            .take(2)
            .map_while(|character| character.to_digit(10))
            .collect();
        let (count, value) = match *digits.as_slice() {
            [first, second] if (min..=max).contains(&(first * 10 + second)) => {
                (2, first * 10 + second)
            }
            [first, ..] if (min..=max).contains(&first) => (1, first),
            _ => return None,
        };
        *rest = &rest[count..];
        Some(value)
    }
    fn colon(rest: &mut &str) -> Option<()> {
        *rest = rest.strip_prefix(':')?;
        Some(())
    }
    let mut rest = text;
    let year_text = rest.get(..4)?;
    if !year_text.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    let year: u32 = year_text.parse().ok()?;
    rest = &rest[4..];
    colon(&mut rest)?;
    let month = number(&mut rest, 1, 12)?;
    colon(&mut rest)?;
    // A day may be written with a leading space.
    let day = if let Some(after) = rest.strip_prefix(' ') {
        rest = after;
        number(&mut rest, 1, 9)?
    } else {
        number(&mut rest, 1, 31)?
    };
    let spaced = rest.trim_start();
    if spaced.len() == rest.len() {
        return None;
    }
    rest = spaced;
    let hour = number(&mut rest, 0, 23)?;
    colon(&mut rest)?;
    let minute = number(&mut rest, 0, 59)?;
    colon(&mut rest)?;
    let second = number(&mut rest, 0, 61)?;
    if !rest.is_empty() {
        return None;
    }
    let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    let days = match month {
        2 if leap => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    };
    (year >= 1 && day <= days && second <= 59)
        .then(|| format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}"))
}

/// The description of an ICC profile: its `desc` tag. A profile that opens but names itself nothing has an empty description;
/// a block that is not a profile has none.
fn icc_description(profile: &[u8]) -> Option<String> {
    if profile.get(36..40)? != b"acsp" {
        return None;
    }
    let count = be32(profile, 128)? as usize;
    if count > 100 {
        return None;
    }
    for index in 0..count {
        let entry = 132 + index * 12;
        if profile.get(entry..entry + 4)? != b"desc" {
            continue;
        }
        let (offset, size) = (
            be32(profile, entry + 4)? as usize,
            be32(profile, entry + 8)? as usize,
        );
        let Some(tag) = profile.get(offset..offset.checked_add(size)?) else {
            return Some(String::new());
        };
        let text = match tag.get(..4) {
            Some(b"desc") => {
                let length = be32(tag, 8).unwrap_or(0) as usize;
                tag.get(12..12 + length).map(|bytes| {
                    String::from_utf8_lossy(
                        bytes.split(|&byte| byte == 0).next().unwrap_or_default(),
                    )
                    .into_owned()
                })
            }
            Some(b"mluc") => mluc_text(tag),
            _ => None,
        };
        return Some(text.unwrap_or_default().trim().to_owned());
    }
    Some(String::new())
}

/// The English text of a multi-localised string: `en` with country `US`, else any `en`, else the first.
fn mluc_text(tag: &[u8]) -> Option<String> {
    let records = be32(tag, 8)? as usize;
    let size = be32(tag, 12)? as usize;
    let mut chosen: Option<(usize, usize, u8)> = None;
    for record in 0..records.min(64) {
        let at = 16 + record * size;
        let (language, country) = (tag.get(at..at + 2)?, tag.get(at + 2..at + 4)?);
        let rank = match (language == b"en", country == b"US") {
            (true, true) => 2,
            (true, false) => 1,
            _ => 0,
        };
        if chosen.is_none_or(|(_, _, best)| rank > best) {
            chosen = Some((
                be32(tag, at + 4)? as usize,
                be32(tag, at + 8)? as usize,
                rank,
            ));
        }
    }
    let (length, offset, _) = chosen?;
    let units: Vec<u16> = tag
        .get(offset..offset.checked_add(length)?)?
        .chunks_exact(2)
        .map(|pair| u16::from_be_bytes([pair[0], pair[1]]))
        .collect();
    Some(String::from_utf16_lossy(&units))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn png_with(colour_type: u8, extra: &[u8]) -> Vec<u8> {
        let mut data = b"\x89PNG\r\n\x1a\n".to_vec();
        let ihdr = vec![0, 0, 0, 1, 0, 0, 0, 1, 8, colour_type, 0, 0, 0];
        let chunk = |kind: &[u8], body: &[u8]| {
            let mut out = (body.len() as u32).to_be_bytes().to_vec();
            out.extend_from_slice(kind);
            out.extend_from_slice(body);
            out.extend_from_slice(&[0; 4]);
            out
        };
        data.extend(chunk(b"IHDR", &ihdr));
        data.extend_from_slice(extra);
        data.extend(chunk(b"IEND", &[]));
        data
    }

    fn facts_of(data: &[u8]) -> Facts {
        let dir = tempfile::tempdir().expect("a temporary directory");
        let path = dir.path().join("picture");
        std::fs::write(&path, data).expect("a file");
        read(&Source::open(&path).expect("the file opens"))
    }

    #[test]
    fn a_png_header_gives_the_colour_space_and_resolution() {
        let mut phys = (11811u32).to_be_bytes().to_vec();
        phys.extend((11811u32).to_be_bytes());
        phys.push(1);
        let mut chunk = (9u32).to_be_bytes().to_vec();
        chunk.extend_from_slice(b"pHYs");
        chunk.extend(&phys);
        chunk.extend([0; 4]);
        let facts = facts_of(&png_with(6, &chunk));
        assert_eq!(facts.mode, Some("RGBA"));
        let (x, _) = facts.dpi.expect("a resolution");
        assert_eq!(format!("{x:.0}"), "300");
        assert_eq!(facts_of(&png_with(4, &[])).mode, Some("LA"));
        assert_eq!(facts_of(&png_with(3, &[])).mode, Some("P"));
    }

    #[test]
    fn an_exif_date_is_iso_and_a_bad_one_is_left_out() {
        assert_eq!(
            exif_date("2024:05:01 10:20:30").as_deref(),
            Some("2024-05-01T10:20:30")
        );
        assert_eq!(
            exif_date("2024:5:1 1:2:3").as_deref(),
            Some("2024-05-01T01:02:03")
        );
        assert_eq!(exif_date("0000:00:00 00:00:00"), None);
        assert_eq!(exif_date("2023:02:29 10:20:30"), None);
        assert_eq!(exif_date("2024:02:29 10:20:60"), None);
        assert_eq!(exif_date("2024:05:01 10:20:30 "), None);
        assert_eq!(exif_date("garbage"), None);
    }

    #[test]
    fn a_profile_description_is_read_from_both_tag_types() {
        let mut profile = vec![0u8; 128];
        profile[36..40].copy_from_slice(b"acsp");
        profile.extend(1u32.to_be_bytes());
        profile.extend(b"desc");
        profile.extend(144u32.to_be_bytes());
        let mut tag = b"desc\0\0\0\0".to_vec();
        tag.extend(6u32.to_be_bytes());
        tag.extend(b"sRGB\0\0");
        profile.extend((tag.len() as u32).to_be_bytes());
        profile.extend(&tag);
        assert_eq!(icc_description(&profile).as_deref(), Some("sRGB"));
        assert_eq!(icc_description(&[0; 200]), None);
    }

    #[test]
    fn a_tiff_gives_its_colour_space_and_resolution() {
        fn short(tag: u16, value: u16) -> Vec<u8> {
            let mut entry = tag.to_le_bytes().to_vec();
            entry.extend([3, 0, 1, 0, 0, 0]);
            entry.extend(value.to_le_bytes());
            entry.extend([0, 0]);
            entry
        }
        fn pointer(tag: u16, kind: u16, count: u32, offset: u32) -> Vec<u8> {
            let mut entry = tag.to_le_bytes().to_vec();
            entry.extend(kind.to_le_bytes());
            entry.extend(count.to_le_bytes());
            entry.extend(offset.to_le_bytes());
            entry
        }
        let mut data = b"II*\0\x08\0\0\0\x08\0".to_vec();
        for entry in [
            short(256, 2),
            short(257, 2),
            pointer(258, 3, 3, 110),
            short(262, 2),
            short(277, 3),
            pointer(282, 5, 1, 116),
            pointer(283, 5, 1, 124),
            short(296, 3),
        ] {
            data.extend(entry);
        }
        data.extend([0; 4]);
        for value in [8u16, 8, 8] {
            data.extend(value.to_le_bytes());
        }
        for (numerator, denominator) in [(100u32, 1u32), (50, 1)] {
            data.extend(numerator.to_le_bytes());
            data.extend(denominator.to_le_bytes());
        }
        let facts = facts_of(&data);
        assert_eq!(facts.mode, Some("RGB"));
        assert_eq!(facts.dpi, Some((254.0, 127.0)));
    }
}
