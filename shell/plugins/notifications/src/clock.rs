//! Local time as the card writes it (`Qt.formatDateTime(receivedAt, "HH:mm")`).

use time::{OffsetDateTime, UtcOffset, macros::format_description};

fn local(ms: i64) -> OffsetDateTime {
    let at = OffsetDateTime::from_unix_timestamp(ms.div_euclid(1000))
        .unwrap_or(OffsetDateTime::UNIX_EPOCH);
    match UtcOffset::current_local_offset() {
        Ok(offset) => at.to_offset(offset),
        Err(_) => at,
    }
}

/// `17:00`.
pub fn hours_minutes(ms: i64) -> String {
    local(ms)
        .format(format_description!("[hour]:[minute]"))
        .unwrap_or_default()
}

/// `Sat 20 Dec, 17:00`.
pub fn spoken(ms: i64) -> String {
    local(ms)
        .format(format_description!(
            "[weekday repr:short] [day padding:none] [month repr:short], [hour]:[minute]"
        ))
        .unwrap_or_default()
}

/// Unix milliseconds now.
pub fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(0))
}
