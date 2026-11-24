//! How long ago a copy was kept, in the words the list shows.

use std::time::{SystemTime, UNIX_EPOCH};

const MINUTE: u64 = 60;
const HOUR: u64 = 60 * MINUTE;
const DAY: u64 = 24 * HOUR;
const WEEK: u64 = 7 * DAY;
const MONTH: u64 = 30 * DAY;
const YEAR: u64 = 365 * DAY;

/// Seconds since the Unix epoch, as of now.
pub(crate) fn now_seconds() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs())
}

/// `just now`, `3 min ago`, `2 hr ago`, `5 days ago`, `3 wk ago`,
/// `4 mo ago` or `2 yr ago`: the largest unit that fits. A copy from the
/// future, as after a clock change, reads as just now.
pub(crate) fn ago(now: u64, then: u64) -> String {
    let elapsed = now.saturating_sub(then);
    let (count, unit) = if elapsed < MINUTE {
        return "just now".to_owned();
    } else if elapsed < HOUR {
        (elapsed / MINUTE, "min")
    } else if elapsed < DAY {
        (elapsed / HOUR, "hr")
    } else if elapsed < WEEK {
        (
            elapsed / DAY,
            if elapsed < 2 * DAY { "day" } else { "days" },
        )
    } else if elapsed < MONTH {
        (elapsed / WEEK, "wk")
    } else if elapsed < YEAR {
        (elapsed / MONTH, "mo")
    } else {
        (elapsed / YEAR, "yr")
    };
    format!("{count} {unit} ago")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_largest_unit_that_fits_is_used() {
        let at = |seconds| ago(100_000_000, 100_000_000 - seconds);
        assert_eq!(at(0), "just now");
        assert_eq!(at(59), "just now");
        assert_eq!(at(3 * MINUTE), "3 min ago");
        assert_eq!(at(HOUR), "1 hr ago");
        assert_eq!(at(23 * HOUR + 59 * MINUTE), "23 hr ago");
        assert_eq!(at(DAY), "1 day ago");
        assert_eq!(at(6 * DAY), "6 days ago");
        assert_eq!(at(2 * WEEK), "2 wk ago");
        assert_eq!(at(MONTH), "1 mo ago");
        assert_eq!(at(400 * DAY), "1 yr ago");
    }

    #[test]
    fn a_copy_from_the_future_is_just_now() {
        assert_eq!(ago(100, 5_000), "just now");
    }
}
