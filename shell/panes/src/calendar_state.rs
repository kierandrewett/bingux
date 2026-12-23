//! What the calendar popup shows and how its navigation moves (`CalendarPopup.qml`), with no drawing: the day that is
//! selected, the month on show, the level of the period picker and the events of the range.

use bingux_ui::calendar::Date;
use bingux_ui::format::{Civil, Moment, Zone};

use crate::calendar::Event;

/// What the event source says about itself.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Source {
    /// The calendar service has calendars.
    pub available: bool,
    /// A range was asked for and has not come back.
    pub loading: bool,
    /// The last request failed or the service is gone.
    pub error: bool,
}

/// The calendar popup's state.
#[derive(Clone, Debug, PartialEq)]
pub struct View {
    pub today: Date,
    pub selected: Date,
    /// A day the pointer chose: it keeps a ring while it is the one selected (`highlightedDate`).
    pub highlighted: Option<Date>,
    /// 0 days, 1 months of a year, 2 years of a decade, 3 decades of a century.
    pub level: u8,
    pub browse_year: i32,
    pub events: Vec<Event>,
    pub source: Source,
}

fn today_of(now_ms: i64) -> Date {
    let civil = Zone::Local.civil(Moment::from_unix_millis(now_ms));
    Date {
        year: civil.year,
        month: civil.month,
        day: civil.day,
    }
}

/// The local date of a moment in Unix seconds.
pub fn date_of(seconds: i64) -> Date {
    today_of(seconds * 1000)
}

/// The start of `date` in the local zone, in Unix seconds.
pub fn day_start(date: Date) -> i64 {
    Zone::Local
        .moment_of(Civil::date(date.year, date.month, date.day))
        .map_or_else(|| date.days() * 86_400, |moment| moment.unix_seconds())
}

impl View {
    /// The state of a popup opened at `now_ms`: today selected, the days on show.
    pub fn opened(now_ms: i64, source: Source) -> Self {
        let today = today_of(now_ms);
        Self {
            today,
            selected: today,
            highlighted: None,
            level: 0,
            browse_year: today.year,
            events: Vec::new(),
            source,
        }
    }

    /// The day changed under an open view: today moves, and what was chosen stays. `true` when it moved.
    pub fn roll_over(&mut self, now_ms: i64) -> bool {
        let today = today_of(now_ms);
        let moved = today != self.today;
        self.today = today;
        moved
    }

    /// The first of the month on show.
    pub fn month(&self) -> Date {
        self.selected.first_of_month()
    }

    /// The range of events the month needs: from day -6 of the month to day 8 of the next (`rangeStart`, `rangeEnd`), in Unix
    /// seconds.
    pub fn range(&self) -> (i64, i64) {
        let first = self.month();
        (
            day_start(first.add_days(-7)),
            day_start(first.add_months(1).add_days(7)),
        )
    }

    pub fn select(&mut self, date: Date) {
        self.selected = date;
    }

    /// A day was clicked.
    pub fn choose(&mut self, date: Date) {
        self.highlighted = Some(date);
        self.select(date);
    }

    /// The month `amount` months on, on the same day or the last one (`shiftMonth`).
    pub fn shift_month(&mut self, amount: i32) {
        let next = self.month().add_months(amount);
        let day = self.selected.day.min(next.days_in_month());
        self.select(Date { day, ..next });
    }

    pub fn change_period(&mut self, level: u8, year: i32) {
        if level == self.level && (level == 0 || year == self.browse_year) {
            self.browse_year = year;
            return;
        }
        self.level = level;
        self.browse_year = year;
    }

    /// Escape or the heading: one level back toward the days.
    pub fn back(&mut self) {
        self.change_period(self.level.saturating_sub(1), self.browse_year);
    }

    /// The heading was pressed: the next broader period.
    pub fn broaden(&mut self) {
        let year = if self.level == 0 {
            self.selected.year
        } else {
            self.browse_year
        };
        self.change_period((self.level + 1).min(3), year);
    }

    /// An arrow or a page key: the next or the previous period of the level on show.
    pub fn shift_period(&mut self, direction: i32) {
        if self.level == 0 {
            self.shift_month(direction);
        } else {
            let step = match self.level {
                1 => 1,
                2 => 10,
                _ => 100,
            };
            let year = (self.browse_year + direction * step).clamp(1, 9999);
            self.change_period(self.level, year);
        }
    }

    /// A cell of the period picker was chosen (`choosePeriod`).
    pub fn choose_period(&mut self, year: i32, month: u8) {
        if self.level == 1 {
            let first = Date {
                year,
                month: month + 1,
                day: 1,
            };
            let day = self.selected.day.min(first.days_in_month());
            self.change_period(0, year);
            self.select(Date { day, ..first });
        } else {
            self.change_period(self.level - 1, year);
        }
    }

    /// The Today button.
    pub fn go_today(&mut self) {
        self.change_period(0, self.today.year);
        self.select(self.today);
    }

    /// The heading of the period on show.
    pub fn title(&self, month_name: &str) -> String {
        match self.level {
            0 => format!("{month_name} {}", self.selected.year),
            1 => self.browse_year.to_string(),
            2 => {
                let start = self.browse_year.div_euclid(10) * 10;
                format!("{start}\u{2013}{}", start + 9)
            }
            _ => {
                let start = self.browse_year.div_euclid(100) * 100;
                format!("{start}\u{2013}{}", start + 99)
            }
        }
    }

    /// The events that touch `day`.
    pub fn on_day(&self, day: Date) -> Vec<Event> {
        let start = day_start(day);
        let end = day_start(day.add_days(1));
        self.events
            .iter()
            .filter(|event| event.start < end && event.end.max(event.start + 1) > start)
            .cloned()
            .collect()
    }

    /// Whether the Today button is enabled.
    pub fn away_from_today(&self) -> bool {
        self.level > 0 || self.selected != self.today
    }
}

/// `eventTime`: "All day", or the clock times of the part of the event that falls on `day`.
pub fn event_time(event: &Event, day: Date) -> String {
    let (start_of_day, end_of_day) = (day_start(day), day_start(day.add_days(1)));
    if event.start <= start_of_day && event.end >= end_of_day {
        return "All day".to_owned();
    }
    let clock = |seconds: i64| {
        let civil = Zone::Local.civil(Moment::from_unix(seconds));
        format!("{:02}:{:02}", civil.hour, civil.minute)
    };
    let from = if event.start < start_of_day {
        "Earlier".to_owned()
    } else {
        clock(event.start)
    };
    let to = if event.end > end_of_day {
        "Later".to_owned()
    } else {
        clock(event.end)
    };
    format!("{from} \u{2013} {to}")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(year: i32, month: u8, day: u8) -> Date {
        Date { year, month, day }
    }

    fn view() -> View {
        View {
            today: d(2026, 3, 31),
            selected: d(2026, 3, 31),
            highlighted: None,
            level: 0,
            browse_year: 2026,
            events: Vec::new(),
            source: Source::default(),
        }
    }

    #[test]
    fn a_month_shift_keeps_the_day_or_the_last_one() {
        let mut v = view();
        v.shift_month(1);
        assert_eq!(v.selected, d(2026, 4, 30));
        v.shift_month(-2);
        assert_eq!(v.selected, d(2026, 2, 28));
        v.shift_month(12);
        assert_eq!(v.selected, d(2027, 2, 28));
    }

    #[test]
    fn the_heading_climbs_to_decades_and_escape_comes_back() {
        let mut v = view();
        assert_eq!(v.title("March"), "March 2026");
        v.broaden();
        assert_eq!((v.level, v.browse_year), (1, 2026));
        assert_eq!(v.title("March"), "2026");
        v.broaden();
        assert_eq!(v.title("March"), "2020\u{2013}2029");
        v.broaden();
        assert_eq!(v.title("March"), "2000\u{2013}2099");
        v.broaden();
        assert_eq!(v.level, 3, "no broader period than a century");
        v.back();
        assert_eq!(v.level, 2);
    }

    #[test]
    fn paging_a_picker_moves_by_the_level_and_stays_inside_the_calendar() {
        let mut v = view();
        v.level = 2;
        v.shift_period(1);
        assert_eq!(v.browse_year, 2036);
        v.level = 3;
        v.browse_year = 9950;
        v.shift_period(1);
        assert_eq!(v.browse_year, 9999);
        v.browse_year = 50;
        v.shift_period(-1);
        assert_eq!(v.browse_year, 1);
    }

    #[test]
    fn choosing_a_month_shows_its_days_on_the_same_day_number() {
        let mut v = view();
        v.level = 1;
        v.browse_year = 2026;
        v.choose_period(2026, 1);
        assert_eq!(v.level, 0);
        assert_eq!(v.selected, d(2026, 2, 28));
        v.level = 2;
        v.choose_period(2031, 0);
        assert_eq!(v.level, 1);
        assert_eq!(v.browse_year, 2031);
    }

    #[test]
    fn the_range_runs_from_day_minus_six_to_day_eight_of_the_next_month() {
        let v = view();
        let (since, until) = v.range();
        assert_eq!(since, day_start(d(2026, 2, 22)));
        assert_eq!(until, day_start(d(2026, 4, 8)));
        assert!(until - since <= 62 * 86_400);
    }

    #[test]
    fn today_is_away_when_something_else_is_selected_or_a_picker_is_up() {
        let mut v = view();
        assert!(!v.away_from_today());
        v.select(d(2026, 4, 1));
        assert!(v.away_from_today());
        v.go_today();
        assert!(!v.away_from_today());
        v.level = 2;
        assert!(v.away_from_today());
        v.go_today();
        assert_eq!(v.level, 0);
    }

    #[test]
    fn an_event_reads_as_all_day_or_by_its_clock_times() {
        let day = d(2026, 3, 10);
        let (start, end) = (day_start(day), day_start(day.add_days(1)));
        let all = Event {
            id: "a".into(),
            title: "Holiday".into(),
            start,
            end,
        };
        assert_eq!(event_time(&all, day), "All day");
        let spanning = Event {
            start: start - 3600,
            end: end + 3600,
            ..all.clone()
        };
        assert_eq!(event_time(&spanning, day), "All day");
        let part = Event {
            start: start + 9 * 3600,
            end: start + 10 * 3600 + 1800,
            ..all.clone()
        };
        assert_eq!(event_time(&part, day), "09:00 \u{2013} 10:30");
        let overnight = Event {
            start: start + 22 * 3600,
            end: end + 3600,
            ..all
        };
        assert_eq!(event_time(&overnight, day), "22:00 \u{2013} Later");
    }
}
