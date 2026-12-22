//! The clock face of the lock screen (`AuthClock.qml`): the date as `ddd d MMM`, the time as `HH:mm`, or on a 12 hour clock the
//! hour without a leading zero and the period beside it.

use std::time::Duration;

use bingux_ui::desktop::ClockFace;
use bingux_ui::format::{Civil, Date, DatePart, HourCycle, Moment, Time, TimePrecision, Zone};

/// Whether the locale writes times on a 12 hour clock: whether 13:05 comes out without a 13 in it (`AuthTheme.qml:28`).
pub fn twelve_hour() -> bool {
    !Time::of_day(13, 5, 0)
        .precision(TimePrecision::Minutes)
        .hour_cycle(HourCycle::Locale)
        .format()
        .contains("13")
}

/// The face at `moment` on the system's clock.
pub fn face(moment: Moment, twelve: bool) -> ClockFace {
    let civil = Zone::Local.civil(moment);
    face_at(moment, civil, twelve)
}

fn face_at(moment: Moment, civil: Civil, twelve: bool) -> ClockFace {
    let date = Date::new(moment)
        .part(DatePart::DayMonth)
        .weekday()
        .medium()
        .format();
    if !twelve {
        return ClockFace {
            date,
            time: format!("{:02}:{:02}", civil.hour, civil.minute),
            period: None,
        };
    }
    let hour = match civil.hour % 12 {
        0 => 12,
        hour => hour,
    };
    // The period is what the locale writes around the digits of a 12 hour time: "PM", "pm", or a word in another language.
    let written = Time::of_day(civil.hour, civil.minute, 0)
        .precision(TimePrecision::Minutes)
        .hour_cycle(HourCycle::Hours12)
        .format();
    let period: String = written
        .chars()
        .filter(|character| !character.is_ascii_digit() && *character != ':')
        .collect::<String>()
        .trim()
        .to_owned();
    ClockFace {
        date,
        time: format!("{hour}:{:02}", civil.minute),
        period: (!period.is_empty()).then_some(period),
    }
}

/// How long until the clock's minute changes: the next time the face needs drawing.
pub fn until_next_minute(moment: Moment) -> Duration {
    let into = moment.unix_seconds().rem_euclid(60) as u64;
    Duration::from_secs(60 - into)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_next_minute_is_never_more_than_a_minute_away() {
        assert_eq!(
            until_next_minute(Moment::from_unix(0)),
            Duration::from_secs(60)
        );
        assert_eq!(
            until_next_minute(Moment::from_unix(59)),
            Duration::from_secs(1)
        );
        assert_eq!(
            until_next_minute(Moment::from_unix(61)),
            Duration::from_secs(59)
        );
    }

    #[test]
    fn a_24_hour_face_pads_the_hour() {
        let moment = Zone::Utc
            .moment_of(Civil {
                year: 2026,
                month: 12,
                day: 20,
                hour: 7,
                minute: 4,
                second: 0,
                nanosecond: 0,
            })
            .expect("a moment");
        let civil = Zone::Utc.civil(moment);
        let face = face_at(moment, civil, false);
        assert_eq!(face.time, "07:04");
        assert_eq!(face.period, None);
        assert!(!face.date.is_empty());
    }

    #[test]
    fn a_12_hour_face_has_no_leading_zero_and_a_period() {
        let moment = Moment::from_unix(1_766_300_000);
        let civil = Civil {
            year: 2026,
            month: 12,
            day: 21,
            hour: 0,
            minute: 5,
            second: 0,
            nanosecond: 0,
        };
        let face = face_at(moment, civil, true);
        assert_eq!(face.time, "12:05");
        assert!(face.period.is_some_and(|period| !period.is_empty()));
    }
}
