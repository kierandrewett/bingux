//! The small picture formats: ICO, TGA, PNM, XBM and XPM. Each gives its pixel mode, and nothing else; a file that does not open
//! as its format has no facts.

use super::{Facts, ReadAt, Source, le16, le32, png_mode};

fn mode_only(mode: &'static str) -> Facts {
    Facts {
        mode: Some(mode),
        ..Facts::default()
    }
}

/// The mode of the picture an icon file shows, which is its largest image; of equal size, the one with the fewest colours.
pub(super) fn ico(source: &Source) -> Facts {
    read_ico(source).map(mode_only).unwrap_or_default()
}

fn read_ico(source: &Source) -> Option<&'static str> {
    let head = source.read_at(0, 6)?;
    let count = usize::from(le16(&head, 4)?);
    let table = source.read_at(6, count * 16)?;
    // (area, colour depth, offset), in the order the entries are tried.
    let mut entries: Vec<(u32, u32, u32)> = table
        .chunks_exact(16)
        .map(|entry| {
            let width = if entry[0] == 0 {
                256
            } else {
                u32::from(entry[0])
            };
            let height = if entry[1] == 0 {
                256
            } else {
                u32::from(entry[1])
            };
            let bits = u32::from(le16(entry, 6).unwrap_or(0));
            let colour_depth = if bits != 0 {
                bits
            } else if entry[2] != 0 {
                u32::from(entry[2])
                    .next_power_of_two()
                    .trailing_zeros()
                    .max(1)
            } else {
                256
            };
            (width * height, colour_depth, le32(entry, 12).unwrap_or(0))
        })
        .collect();
    entries.sort_by_key(|entry| entry.1);
    entries.sort_by_key(|entry| std::cmp::Reverse(entry.0));
    let offset = u64::from(entries.first()?.2);
    let frame = source.read_at(offset, 8)?;
    if frame == b"\x89PNG\r\n\x1a\n" {
        let header = source.read_at(offset + 8, 25)?;
        return (header.get(4..8)? == b"IHDR")
            .then(|| png_mode(header[16], header[17]))
            .flatten();
    }
    // A bitmap frame: a DIB header the bitmap reader accepts. Its AND mask becomes the alpha channel.
    let header = source.read_at(offset, 16)?;
    let bits = match le32(&header, 0)? {
        12 => le16(&header, 10)?,
        40 | 52 | 56 | 64 | 108 | 124 => le16(&header, 14)?,
        _ => return None,
    };
    matches!(bits, 1 | 4 | 8 | 16 | 24 | 32).then_some("RGBA")
}

/// A Targa file has no signature; its header has to make sense.
pub(super) fn tga(head: &[u8]) -> Facts {
    if head.len() < 18 {
        return Facts::default();
    }
    let (colour_map, kind, depth) = (head[1], head[2], head[16]);
    let (width, height) = (le16(head, 12).unwrap_or(0), le16(head, 14).unwrap_or(0));
    if colour_map > 1 || width == 0 || height == 0 || !matches!(depth, 1 | 8 | 16 | 24 | 32) {
        return Facts::default();
    }
    // Run-length coded images (kind 9 to 11) read as their plain counterparts.
    let supported = matches!(
        (kind & 7, depth),
        (1, 8) | (3, 1) | (3, 8) | (3, 16) | (2, 16) | (2, 24) | (2, 32)
    );
    if !supported || !matches!(kind, 1..=3 | 9..=11) {
        return Facts::default();
    }
    mode_only(match kind {
        3 | 11 => match depth {
            1 => "1",
            16 => "LA",
            _ => "L",
        },
        1 | 9 => {
            if colour_map == 1 {
                "P"
            } else {
                "L"
            }
        }
        _ => {
            if depth == 24 {
                "RGB"
            } else {
                "RGBA"
            }
        }
    })
}

fn pnm_mode(magic: &[u8]) -> Option<&'static str> {
    match magic {
        b"P1" | b"P4" => Some("1"),
        b"P2" | b"P5" => Some("L"),
        b"P3" | b"P6" => Some("RGB"),
        b"Pf" => Some("F"),
        _ => None,
    }
}

fn is_space(byte: u8) -> bool {
    matches!(byte, b' ' | b'\t' | b'\n' | 0x0b | 0x0c | b'\r')
}

/// The magic number: up to six bytes, ended by white space.
fn pnm_magic(head: &[u8]) -> &[u8] {
    let end = head
        .iter()
        .take(6)
        .position(|&byte| is_space(byte))
        .unwrap_or(head.len().min(6));
    &head[..end]
}

pub(super) fn is_pnm_magic(head: &[u8]) -> bool {
    pnm_mode(pnm_magic(head)).is_some()
}

/// The next header word at `at`: white space and `#` comments are skipped, and a word is at most ten bytes.
fn pnm_token(head: &[u8], at: &mut usize) -> Option<String> {
    let mut token = Vec::new();
    while token.len() <= 10 {
        let Some(&byte) = head.get(*at) else {
            break;
        };
        *at += 1;
        if is_space(byte) {
            if token.is_empty() {
                continue;
            }
            break;
        } else if byte == b'#' {
            while head
                .get(*at)
                .is_some_and(|byte| !matches!(byte, b'\r' | b'\n'))
            {
                *at += 1;
            }
            *at += 1;
            continue;
        }
        token.push(byte);
    }
    (!token.is_empty() && token.len() <= 10).then(|| String::from_utf8_lossy(&token).into_owned())
}

pub(super) fn pnm(head: &[u8]) -> Facts {
    let magic = pnm_magic(head);
    let Some(mode) = pnm_mode(magic) else {
        return Facts::default();
    };
    let mut at = magic.len() + 1;
    let number = |at: &mut usize| pnm_token(head, at)?.parse::<i64>().ok();
    if number(&mut at).is_none() || number(&mut at).is_none() {
        return Facts::default();
    }
    match mode {
        "1" => mode_only("1"),
        "F" => match pnm_token(head, &mut at).and_then(|token| token.parse::<f64>().ok()) {
            Some(scale) if scale != 0.0 && scale.is_finite() => mode_only("F"),
            _ => Facts::default(),
        },
        _ => match number(&mut at) {
            Some(maxval) if (1..65536).contains(&maxval) => {
                mode_only(if maxval > 255 && mode == "L" {
                    "I"
                } else {
                    mode
                })
            }
            _ => Facts::default(),
        },
    }
}

/// An X bitmap: two `#define` lines with the size, an optional hot spot, and the `_bits[]` array within the first 512 bytes.
pub(super) fn xbm(head: &[u8]) -> Facts {
    let text = String::from_utf8_lossy(head);
    let mut lines = text
        .trim_start()
        .split(['\r', '\n'])
        .filter(|line| !line.is_empty());
    let defines = |line: Option<&str>, name: &str| {
        let line = line?.strip_prefix("#define")?;
        let rest = line.strip_prefix([' ', '\t'])?;
        let at = rest.rfind(name)?;
        let value = rest[at + name.len()..]
            .strip_prefix([' ', '\t'])?
            .trim_start_matches([' ', '\t']);
        (!value.is_empty() && value.bytes().all(|byte| byte.is_ascii_digit())).then_some(())
    };
    if defines(lines.next(), "_width").is_none()
        || defines(lines.next(), "_height").is_none()
        || !text.contains("_bits[]")
    {
        return Facts::default();
    }
    mode_only("1")
}

/// An X pixmap with one character per pixel, at most 256 colours, each given by a hexadecimal value or as transparent.
pub(super) fn xpm(source: &Source) -> Facts {
    let head = source.head(64 * 1024);
    let text = String::from_utf8_lossy(&head);
    let mut lines = text.lines();
    lines.next();
    let Some(header) = lines.find_map(|line| line.strip_prefix('"')) else {
        return Facts::default();
    };
    let fields: Vec<&str> = header.splitn(5, ' ').collect();
    let number = |index: usize| -> Option<usize> {
        let digits: String = fields
            .get(index)?
            .chars()
            .take_while(char::is_ascii_digit)
            .collect();
        digits.parse().ok()
    };
    let (Some(_), Some(_), Some(colours), Some(per_pixel)) =
        (number(0), number(1), number(2), number(3))
    else {
        return Facts::default();
    };
    if colours > 256 || per_pixel != 1 {
        return Facts::default();
    }
    for _ in 0..colours {
        let Some(line) = lines.next() else {
            return Facts::default();
        };
        let Some(inner) = line.get(2..line.len().saturating_sub(2)) else {
            return Facts::default();
        };
        let words: Vec<&str> = inner.split_whitespace().collect();
        let value = words
            .chunks(2)
            .find(|pair| pair[0] == "c")
            .and_then(|pair| pair.get(1));
        match value {
            Some(&"None") => {}
            Some(value)
                if value.starts_with('#') && i64::from_str_radix(&value[1..], 16).is_ok() => {}
            _ => return Facts::default(),
        }
    }
    mode_only("P")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_portable_map_names_its_mode_by_magic_and_depth() {
        assert_eq!(pnm(b"P6\n# note\n2 2\n255\n").mode, Some("RGB"));
        assert_eq!(pnm(b"P5\n2 2\n65535\n").mode, Some("I"));
        assert_eq!(pnm(b"P4\n2 2\n").mode, Some("1"));
        assert_eq!(pnm(b"P6\n2 2\n0\n").mode, None);
    }

    #[test]
    fn a_targa_header_has_to_make_sense() {
        let mut head = [0u8; 18];
        head[2] = 2;
        head[12] = 4;
        head[14] = 4;
        head[16] = 24;
        assert_eq!(tga(&head).mode, Some("RGB"));
        head[16] = 7;
        assert_eq!(tga(&head).mode, None);
    }

    #[test]
    fn an_x_bitmap_needs_its_size_and_array() {
        let bitmap = b"#define im_width 8\n#define im_height 8\nstatic char im_bits[] = {\n";
        assert_eq!(xbm(bitmap).mode, Some("1"));
        assert_eq!(xbm(b"#define im_width 8\n").mode, None);
    }
}
