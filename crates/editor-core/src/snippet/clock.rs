//! The date and time a snippet writes with `$CURRENT_YEAR` and its kin.

use std::time::{SystemTime, UNIX_EPOCH};

const MONTHS: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];

const DAYS: [&str; 7] = [
    "Sunday",
    "Monday",
    "Tuesday",
    "Wednesday",
    "Thursday",
    "Friday",
    "Saturday",
];

/// A moment, in Coordinated Universal Time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Clock {
    /// Seconds since 1970-01-01.
    pub unix: i64,
    /// The year, such as 2026.
    pub year: i64,
    /// The month, 1 to 12.
    pub month: u32,
    /// The day of the month, 1 to 31.
    pub day: u32,
    /// The hour, 0 to 23.
    pub hour: u32,
    /// The minute, 0 to 59.
    pub minute: u32,
    /// The second, 0 to 59.
    pub second: u32,
    /// The day of the week, from 0 for Sunday.
    pub weekday: u32,
}

impl Clock {
    /// The moment `unix` seconds after the start of 1970.
    pub fn at(unix: i64) -> Self {
        let days = unix.div_euclid(86_400);
        let seconds = u32::try_from(unix.rem_euclid(86_400)).unwrap_or_default();
        let (year, month, day) = civil_from_days(days);
        Self {
            unix,
            year,
            month,
            day,
            hour: seconds / 3600,
            minute: seconds % 3600 / 60,
            second: seconds % 60,
            // 1970-01-01 was a Thursday.
            weekday: u32::try_from((days + 4).rem_euclid(7)).unwrap_or_default(),
        }
    }

    /// The moment it is now.
    pub fn now() -> Self {
        let seconds = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| {
                i64::try_from(since.as_secs()).unwrap_or_default()
            });
        Self::at(seconds)
    }

    /// The full name of the month.
    pub fn month_name(&self) -> &'static str {
        MONTHS[(self.month as usize).clamp(1, 12) - 1]
    }

    /// The full name of the day of the week.
    pub fn day_name(&self) -> &'static str {
        DAYS[self.weekday as usize % 7]
    }
}

/// The date `days` after 1970-01-01, as year, month and day (Howard
/// Hinnant's `civil_from_days`).
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let shifted = days + 719_468;
    let era = shifted.div_euclid(146_097);
    let day_of_era = shifted.rem_euclid(146_097);
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_index = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_index + 2) / 5 + 1;
    let month = if month_index < 10 {
        month_index + 3
    } else {
        month_index - 9
    };
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    (
        year,
        u32::try_from(month).unwrap_or(1),
        u32::try_from(day).unwrap_or(1),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_epoch_is_a_thursday_in_1970() {
        let clock = Clock::at(0);
        assert_eq!((clock.year, clock.month, clock.day), (1970, 1, 1));
        assert_eq!(
            (clock.hour, clock.minute, clock.second, clock.weekday),
            (0, 0, 0, 4)
        );
        assert_eq!(clock.day_name(), "Thursday");
        assert_eq!(clock.month_name(), "January");
    }

    #[test]
    fn dates_and_times_come_out_of_seconds() {
        // 2024-02-29 13:45:09 UTC, a leap day.
        let clock = Clock::at(1_709_214_309);
        assert_eq!((clock.year, clock.month, clock.day), (2024, 2, 29));
        assert_eq!((clock.hour, clock.minute, clock.second), (13, 45, 9));
        assert_eq!(clock.day_name(), "Thursday");
        // The last second of 1999, and the first of 2000.
        let end = Clock::at(946_684_799);
        assert_eq!((end.year, end.month, end.day, end.hour), (1999, 12, 31, 23));
        let start = Clock::at(946_684_800);
        assert_eq!((start.year, start.month, start.day), (2000, 1, 1));
        assert_eq!(start.day_name(), "Saturday");
    }

    #[test]
    fn moments_before_1970_count_back() {
        let clock = Clock::at(-1);
        assert_eq!((clock.year, clock.month, clock.day), (1969, 12, 31));
        assert_eq!((clock.hour, clock.minute, clock.second), (23, 59, 59));
        assert_eq!(clock.day_name(), "Wednesday");
    }
}
