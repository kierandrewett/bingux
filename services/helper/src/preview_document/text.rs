//! Small text conversions the previews share: HTML escaping, file URIs, ISO dates, number formats.

use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

/// HTML-escapes `text`; with `quote` the quote characters too.
pub fn escape(text: &str, quote: bool) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' if quote => out.push_str("&quot;"),
            '\'' if quote => out.push_str("&#x27;"),
            c => out.push(c),
        }
    }
    out
}

/// The first `count` characters of `text`.
pub fn head(text: &str, count: usize) -> String {
    text.chars().take(count).collect()
}

/// `file:///...` for an absolute path, with every byte but letters, digits and `_.-~/` percent-encoded.
pub fn file_uri(path: &Path) -> String {
    use std::os::unix::ffi::OsStrExt;
    let mut out = String::from("file://");
    for &byte in path.as_os_str().as_bytes() {
        if byte.is_ascii_alphanumeric() || b"_.-~/".contains(&byte) {
            out.push(char::from(byte));
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

/// Percent-decodes `text` as UTF-8, keeping what is not valid as it is.
pub fn unquote(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%'
            && let Some(code) = text
                .get(index + 1..index + 3)
                .and_then(|hex| u8::from_str_radix(hex, 16).ok())
        {
            out.push(code);
            index += 3;
        } else {
            out.push(bytes[index]);
            index += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// A date as an ISO 8601 string in UTC: `2026-12-30T12:00:00+00:00`, with microseconds when there are some.
pub fn iso_utc(seconds: i64, nanos: u32) -> String {
    let days = seconds.div_euclid(86_400);
    let rest = seconds.rem_euclid(86_400);
    let (year, month, day) = civil_from_days(days);
    let micros = (nanos + 500) / 1000;
    let (rest, micros) = if micros >= 1_000_000 {
        (rest + 1, 0)
    } else {
        (rest, micros)
    };
    let mut out = format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}",
        rest / 3600,
        rest % 3600 / 60,
        rest % 60
    );
    if micros > 0 {
        out.push_str(&format!(".{micros:06}"));
    }
    out.push_str("+00:00");
    out
}

pub fn iso_utc_of(time: SystemTime) -> String {
    match time.duration_since(UNIX_EPOCH) {
        Ok(after) => iso_utc(
            i64::try_from(after.as_secs()).unwrap_or(0),
            after.subsec_nanos(),
        ),
        Err(_) => iso_utc(0, 0),
    }
}

/// The proleptic Gregorian date of a day count since 1970-01-01.
fn civil_from_days(days: i64) -> (i64, i64, i64) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let day_of_era = z.rem_euclid(146_097);
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let shifted_month = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * shifted_month + 2) / 5 + 1;
    let month = if shifted_month < 10 {
        shifted_month + 3
    } else {
        shifted_month - 9
    };
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    (year, month, day)
}

/// A float the way a cell or a fact shows it: `2.0`, `1.5`, `1e+16`.
pub fn float_text(value: f64) -> String {
    if value.is_nan() {
        return "nan".to_owned();
    }
    if value.is_infinite() {
        return if value > 0.0 { "inf" } else { "-inf" }.to_owned();
    }
    let magnitude = value.abs();
    if magnitude != 0.0 && !(1e-4..1e16).contains(&magnitude) {
        let text = format!("{value:e}");
        let (mantissa, exponent) = text.split_once('e').unwrap_or((&text, "0"));
        let exponent: i32 = exponent.parse().unwrap_or(0);
        return format!(
            "{mantissa}e{}{:02}",
            if exponent < 0 { '-' } else { '+' },
            exponent.abs()
        );
    }
    let text = format!("{value}");
    if text.contains('.') {
        text
    } else {
        format!("{text}.0")
    }
}

/// `1234567` as `1,234,567`.
pub fn thousands(value: u64) -> String {
    let digits = value.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index) % 3 == 0 {
            out.push(',');
        }
        out.push(digit);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates_are_iso_in_utc() {
        assert_eq!(iso_utc(0, 0), "1970-01-01T00:00:00+00:00");
        assert_eq!(iso_utc(951_868_800, 0), "2000-03-01T00:00:00+00:00");
        assert_eq!(
            iso_utc(86_401, 250_000_000),
            "1970-01-02T00:00:01.250000+00:00"
        );
        assert_eq!(iso_utc(1, 999_999_600), "1970-01-01T00:00:02+00:00");
    }

    #[test]
    fn a_path_is_a_file_uri() {
        assert_eq!(
            file_uri(Path::new("/tmp/a b/é.txt")),
            "file:///tmp/a%20b/%C3%A9.txt"
        );
        assert_eq!(file_uri(Path::new("/x/y_z-1.~")), "file:///x/y_z-1.~");
    }

    #[test]
    fn percent_escapes_are_decoded_and_stray_percents_kept() {
        assert_eq!(unquote("a%20b%C3%A9"), "a bé");
        assert_eq!(unquote("100%"), "100%");
        assert_eq!(unquote("%zz"), "%zz");
    }

    #[test]
    fn floats_and_counts_read_as_numbers_do() {
        assert_eq!(float_text(2.0), "2.0");
        assert_eq!(float_text(1.5), "1.5");
        assert_eq!(float_text(1e16), "1e+16");
        assert_eq!(float_text(0.00001), "1e-05");
        assert_eq!(thousands(1_234_567), "1,234,567");
        assert_eq!(thousands(12), "12");
    }

    #[test]
    fn text_is_escaped_for_html() {
        assert_eq!(
            escape("a<b & \"c\" 'd'", true),
            "a&lt;b &amp; &quot;c&quot; &#x27;d&#x27;"
        );
        assert_eq!(escape("\"x\"", false), "\"x\"");
    }
}
