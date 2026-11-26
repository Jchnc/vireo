//! Days, for the history to be grouped by: which day a moment falls on and what to call it.
//!
//! The standard library knows no time zones, so the caller says how far from UTC the local time
//! is. A day is counted as the number of days since the Unix epoch, the way the calendar below
//! reads it.

const DAY: i64 = 24 * 60 * 60;

/// The names of the weekdays, counted from the day of the epoch, a Thursday.
const WEEKDAYS: [&str; 7] = [
    "Thursday",
    "Friday",
    "Saturday",
    "Sunday",
    "Monday",
    "Tuesday",
    "Wednesday",
];

const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

/// The day, counted from the epoch, that the moment `at` (seconds since the epoch) falls on in
/// a time zone `utc_offset` seconds ahead of UTC.
pub fn day_of(at: i64, utc_offset: i64) -> i64 {
    at.saturating_add(utc_offset).div_euclid(DAY)
}

/// The time of day of the moment `at`, as `14:32`, in a time zone `utc_offset` seconds ahead of
/// UTC.
pub fn clock(at: i64, utc_offset: i64) -> String {
    let seconds = at.saturating_add(utc_offset).rem_euclid(DAY);
    format!("{:02}:{:02}", seconds / 3600, seconds % 3600 / 60)
}

/// The year, month (from 1) and day of the month of the day number `day`.
fn civil(day: i64) -> (i64, usize, i64) {
    // The days of the calendar are counted from the first of March of year 0, which puts the
    // leap day at the end of its year.
    let shifted = day + 719_468;
    let era = shifted.div_euclid(146_097);
    let of_era = shifted.rem_euclid(146_097);
    let year_of_era = (of_era - of_era / 1460 + of_era / 36_524 - of_era / 146_096) / 365;
    let day_of_year = of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_index = (5 * day_of_year + 2) / 153;
    let day_of_month = day_of_year - (153 * month_index + 2) / 5 + 1;
    let month = if month_index < 10 {
        month_index + 3
    } else {
        month_index - 9
    };
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    (year, usize::try_from(month).unwrap_or(1), day_of_month)
}

/// What to call the day `day` when `today` is the day it is now: `Today`, `Yesterday`, the
/// weekday for the rest of the last week, and the date after that.
pub fn label(day: i64, today: i64) -> String {
    match today - day {
        ..=0 => "Today".to_owned(),
        1 => "Yesterday".to_owned(),
        2..=6 => WEEKDAYS[usize::try_from(day.rem_euclid(7)).unwrap_or(0)].to_owned(),
        _ => {
            let (year, month, of_month) = civil(day);
            let (this_year, ..) = civil(today);
            let month = MONTHS[month.saturating_sub(1).min(11)];
            if year == this_year {
                format!("{of_month} {month}")
            } else {
                format!("{of_month} {month} {year}")
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 2024-03-15 12:00:00 UTC, a Friday.
    const NOON: i64 = 1_710_504_000;

    #[test]
    fn a_moment_falls_on_the_day_of_its_time_zone() {
        let midnight = NOON - 12 * 3600;
        assert_eq!(day_of(midnight, 0), day_of(NOON, 0));
        assert_eq!(day_of(midnight - 1, 0), day_of(NOON, 0) - 1);
        // Two hours east of UTC, the last two hours of the day are the next day's.
        assert_eq!(day_of(midnight - 1, 2 * 3600), day_of(NOON, 0));
        // And a time before the epoch still counts down.
        assert_eq!(day_of(-1, 0), -1);
    }

    #[test]
    fn the_time_of_day_is_the_local_one() {
        assert_eq!(clock(NOON, 0), "12:00");
        assert_eq!(clock(NOON + 32 * 60, 2 * 3600), "14:32");
        assert_eq!(clock(NOON, -13 * 3600), "23:00");
        assert_eq!(clock(-60, 0), "23:59");
    }

    #[test]
    fn days_are_read_as_dates() {
        assert_eq!(civil(0), (1970, 1, 1));
        assert_eq!(civil(day_of(NOON, 0)), (2024, 3, 15));
        // The leap day.
        assert_eq!(civil(day_of(NOON, 0) - 15), (2024, 2, 29));
        assert_eq!(civil(day_of(NOON, 0) + 291), (2024, 12, 31));
    }

    #[test]
    fn recent_days_have_names_and_older_ones_dates() {
        let today = day_of(NOON, 0);
        assert_eq!(label(today, today), "Today");
        assert_eq!(label(today + 1, today), "Today");
        assert_eq!(label(today - 1, today), "Yesterday");
        assert_eq!(label(today - 2, today), "Wednesday");
        assert_eq!(label(today - 6, today), "Saturday");
        assert_eq!(label(today - 7, today), "8 Mar");
        assert_eq!(label(today - 80, today), "26 Dec 2023");
    }
}
