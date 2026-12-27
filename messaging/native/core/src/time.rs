//! Lengths of time, in milliseconds as every time here is.
use crate::wire;

pub const SECOND: i64 = 1000;
pub const MINUTE: i64 = 60 * SECOND;
pub const HOUR: i64 = 60 * MINUTE;
pub const DAY: i64 = 24 * HOUR;

/// Days since 1970-01-01 for a calendar date, with January and February counted at the end of the preceding year.
pub(crate) fn day_number(year: i64, month: i64, day: i64) -> i64 {
    let year = year - i64::from(month < 3);
    let n = year.rem_euclid(400);
    let days = year.div_euclid(400) * 146_097 + n * 365 + n / 4 - n / 100 + (153 * ((month + 9) % 12) + 2) / 5 + day - 1;
    days - 719_468
}

/// The day a time falls on by UTC, as `2027-02-01`.
pub fn day(at: i64) -> String {
    // Years are counted from a March, so that a leap day is the last of one, and by 400 of them, which are always as long.
    let days = at.div_euclid(DAY) + 719_468;
    let (era, of_era) = (days.div_euclid(146_097), days.rem_euclid(146_097));
    let year = (of_era - of_era / 1460 + of_era / 36_524 - of_era / 146_096) / 365;
    let of_year = of_era - (365 * year + year / 4 - year / 100);
    let month = (5 * of_year + 2) / 153;
    let (day, late) = (of_year - (153 * month + 2) / 5 + 1, month >= 10);
    let month = if late { month - 9 } else { month + 3 };
    format!("{:04}-{month:02}-{day:02}", year + era * 400 + i64::from(late))
}

wire! {
    /// From when on the calendar of a place is how far ahead of UTC, in milliseconds. Summer time changes it.
    pub struct Ahead {
        pub from: i64,
        pub by: i64,
    }
}

/// The calendar of the place where the core runs, which it is told: the oldest first.
#[derive(Clone, Default)]
pub struct Calendar(pub Vec<Ahead>);

impl Calendar {
    /// The day a time falls on there, by how many there were since 1970.
    pub fn day(&self, at: i64) -> i64 {
        at.saturating_add(self.ahead(at)).div_euclid(DAY)
    }
    /// When a clock there shows this time of that day, which is so many milliseconds after midnight.
    pub fn at(&self, day: i64, time: i64) -> i64 {
        let shown = day * DAY + time;
        // What the clock is ahead by goes by when that is, which is found from what it is ahead by near it.
        shown - self.ahead(shown - self.ahead(shown))
    }
    fn ahead(&self, at: i64) -> i64 {
        self.0.iter().rfind(|it| it.from <= at).or(self.0.first()).map_or(0, |it| it.by)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_day_begins_at_midnight_there() {
        let calendar = Calendar(vec![Ahead { from: 10 * DAY, by: HOUR }, Ahead { from: 20 * DAY, by: 2 * HOUR }]);
        let days = [(5 * DAY - HOUR, 5), (15 * DAY - HOUR - 1, 14), (15 * DAY - HOUR, 15), (25 * DAY - 2 * HOUR, 25), (25 * DAY - 2 * HOUR - 1, 24)];
        for (at, day) in days {
            assert_eq!(calendar.day(at), day);
        }
        assert_eq!([Calendar::default().day(-1), calendar.day(i64::MAX)], [-1, i64::MAX / DAY]);
        for (at, day) in days.into_iter().filter(|it| it.0 % HOUR == 0) {
            let begins = calendar.at(day, 0);
            assert_eq!((calendar.day(begins), calendar.day(begins - 1)), (day, day - 1), "{at}");
        }
    }

    #[test]
    fn nine_is_nine_on_the_clock_also_on_the_day_it_is_put_forward() {
        // Los Angeles puts it forward at ten by UTC, Sydney at four in the afternoon of the day before.
        for (hour, by) in [(10, [-8, -7]), (-8, [10, 11])] {
            let change = 10 * DAY + hour * HOUR;
            let calendar = Calendar(vec![Ahead { from: 0, by: by[0] * HOUR }, Ahead { from: change, by: by[1] * HOUR }]);
            assert_eq!([calendar.at(10, 0), calendar.at(10, 9 * HOUR)], [10 * DAY - by[0] * HOUR, 10 * DAY + (9 - by[1]) * HOUR]);
            assert_eq!(calendar.at(9, 9 * HOUR), 9 * DAY + (9 - by[0]) * HOUR);
        }
    }

    #[test]
    fn a_day_is_the_calendars() {
        let days =
            [(0, "1970-01-01"), (-1, "1969-12-31"), (59, "1970-03-01"), (11_016, "2000-02-29"), (20_854, "2027-02-05"), (47_540, "2100-02-28")];
        for (at, said) in days {
            assert_eq!([day(at * DAY), day(at * DAY + DAY - 1)], [said, said]);
        }
        assert_eq!(day(47_541 * DAY), "2100-03-01", "no leap year");
    }
}
