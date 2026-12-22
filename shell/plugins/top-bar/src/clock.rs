//! The clock: what the pill writes and when it next changes (`shell.qml:394-415`, `clockTimer`).

use bingux_ui::format::{Date, DatePart, Length, Moment, Zone};
use bingux_ui::locale::{Category, Locale};

use crate::model::Clock;

/// `ddd d MMM`: the short weekday, the day and the short month, in the order Qt writes them whatever the locale, with the
/// names of the person's locale.
pub fn date_text(moment: Moment, locale: &Locale) -> String {
    let part = |part: DatePart, length: Length| {
        Date::new(moment)
            .zone(Zone::Local)
            .locale(locale)
            .part(part)
            .length(length)
            .format()
    };
    format!(
        "{} {} {}",
        part(DatePart::Weekday, Length::Medium),
        part(DatePart::Day, Length::Medium),
        part(DatePart::Month, Length::Medium)
    )
}

/// `hh:mm`, or `hh:mm:ss`: a fixed 24-hour pattern in every locale.
pub fn time_text(moment: Moment, seconds: bool) -> String {
    let civil = Zone::Local.civil(moment);
    if seconds {
        format!("{:02}:{:02}:{:02}", civil.hour, civil.minute, civil.second)
    } else {
        format!("{:02}:{:02}", civil.hour, civil.minute)
    }
}

/// What the pill shows at `now` (milliseconds since the epoch).
pub fn read(now_ms: i64, seconds: bool) -> Clock {
    let moment = Moment::from_unix_millis(now_ms);
    let locale = Locale::for_category(Category::Time);
    Clock {
        date: date_text(moment, &locale),
        time: time_text(moment, seconds),
        stamp_ms: now_ms,
    }
}

/// How long until the clock is read again: every second with seconds, else just after the next minute (`60020 - now % 60000`).
pub fn next_tick_ms(now_ms: i64, seconds: bool) -> u32 {
    if seconds {
        1000
    } else {
        u32::try_from(60_020 - now_ms.rem_euclid(60_000)).unwrap_or(60_020)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_clock_wakes_just_after_each_minute_or_every_second() {
        assert_eq!(next_tick_ms(0, false), 60_020);
        assert_eq!(next_tick_ms(59_990, false), 30);
        assert_eq!(next_tick_ms(1_000, true), 1000);
        assert_eq!(next_tick_ms(-1, false), 21, "before the epoch too");
    }

    #[test]
    fn the_time_is_always_two_digits_a_part_on_a_24_hour_clock() {
        let moment = Moment::from_unix(3600 * 9 + 60 * 5 + 7);
        let text = time_text(moment, false);
        assert_eq!(text.len(), 5);
        assert_eq!(&text[2..3], ":");
        assert_eq!(time_text(moment, true).len(), 8);
    }

    #[test]
    fn the_date_is_the_weekday_the_day_and_the_month() {
        let locale = Locale::parse("en-GB").expect("a locale");
        let text = date_text(Moment::from_unix(1_766_231_400), &locale);
        let words: Vec<&str> = text.split(' ').collect();
        assert_eq!(words.len(), 3, "{text}");
        assert!(words[1].parse::<u8>().is_ok(), "{text}");
    }
}
