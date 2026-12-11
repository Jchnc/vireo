//! Dates and times: Unix timestamps into dates and back, and the time now.
//! Everything is UTC, or a fixed offset from it that was asked for.

use crate::args::split_word;
use crate::{Answer, Glyph, PaletteTool, Request, Rng, Usage};

pub(crate) struct Time;

const MS_PER_SECOND: i64 = 1000;
pub(crate) const MS_PER_DAY: i64 = 86_400_000;
/// The first millisecond of the year 1 and the last of the year 9999, the
/// farthest dates shown.
const FIRST_MS: i64 = -62_135_596_800_000;
const LAST_MS: i64 = 253_402_300_799_999;

const WEEKDAYS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

/// The day count since 1970-01-01 of a date of the proleptic Gregorian
/// calendar.
fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let year_of_era = year - era * 400;
    let day_of_year = (153 * (if month > 2 { month - 3 } else { month + 9 }) + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

/// The year, month and day of the day `days` after 1970-01-01.
pub(crate) fn civil_from_days(days: i64) -> (i64, i64, i64) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let day_of_era = z - era * 146_097;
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

fn days_in_month(year: i64, month: i64) -> i64 {
    match month {
        2 if year % 4 == 0 && (year % 100 != 0 || year % 400 == 0) => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

/// The fields of a moment, as read on a clock `offset` minutes from UTC.
struct Fields {
    year: i64,
    month: i64,
    day: i64,
    hour: i64,
    minute: i64,
    second: i64,
    millis: i64,
    weekday: usize,
}

impl Fields {
    fn of(ms: i64, offset: i64) -> Self {
        let local = ms + offset * 60_000;
        let days = local.div_euclid(MS_PER_DAY);
        let in_day = local.rem_euclid(MS_PER_DAY);
        let (year, month, day) = civil_from_days(days);
        Self {
            year,
            month,
            day,
            hour: in_day / 3_600_000,
            minute: in_day / 60_000 % 60,
            second: in_day / 1000 % 60,
            millis: in_day % 1000,
            weekday: (days + 4).rem_euclid(7) as usize,
        }
    }
}

/// `+02:00`, or `Z` for no offset.
fn zone_text(offset: i64) -> String {
    if offset == 0 {
        return "Z".to_owned();
    }
    let sign = if offset < 0 { '-' } else { '+' };
    format!("{sign}{:02}:{:02}", offset.abs() / 60, offset.abs() % 60)
}

/// ISO 8601: `2024-11-24T13:46:40Z`, with milliseconds when there are some.
pub(crate) fn iso(ms: i64, offset: i64) -> String {
    let f = Fields::of(ms, offset);
    let fraction = if f.millis == 0 {
        String::new()
    } else {
        format!(".{:03}", f.millis)
    };
    format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}{fraction}{}",
        f.year,
        f.month,
        f.day,
        f.hour,
        f.minute,
        f.second,
        zone_text(offset)
    )
}

/// RFC 2822: `Sun, 24 Nov 2024 13:46:40 +0000`.
fn rfc2822(ms: i64, offset: i64) -> String {
    let f = Fields::of(ms, offset);
    let sign = if offset < 0 { '-' } else { '+' };
    format!(
        "{}, {} {} {:04} {:02}:{:02}:{:02} {sign}{:02}{:02}",
        WEEKDAYS[f.weekday],
        f.day,
        MONTHS[(f.month - 1) as usize],
        f.year,
        f.hour,
        f.minute,
        f.second,
        offset.abs() / 60,
        offset.abs() % 60
    )
}

/// How far `ms` is from `now_ms`, in words: `3 days ago`, `in 2 hours`.
pub(crate) fn relative(ms: i64, now_ms: i64) -> String {
    let seconds = (now_ms - ms).abs() / MS_PER_SECOND;
    if seconds < 5 {
        return "just now".to_owned();
    }
    let (many, unit) = [
        (365 * 86_400, "year"),
        (30 * 86_400, "month"),
        (86_400, "day"),
        (3600, "hour"),
        (60, "minute"),
        (1, "second"),
    ]
    .into_iter()
    .find(|&(length, _)| seconds >= length)
    .map_or((seconds, "second"), |(length, unit)| {
        (seconds / length, unit)
    });
    let plural = if many == 1 { "" } else { "s" };
    if ms <= now_ms {
        format!("{many} {unit}{plural} ago")
    } else {
        format!("in {many} {unit}{plural}")
    }
}

/// An offset in minutes from `+2`, `-05:30`, `utc+2`, `gmt-3`, `utc` or `z`.
fn parse_offset(text: &str) -> Option<i64> {
    let lower = text.trim().to_ascii_lowercase();
    let text = lower
        .strip_prefix("utc")
        .or_else(|| lower.strip_prefix("gmt"))
        .unwrap_or(&lower);
    if text.is_empty() || text == "z" {
        return Some(0);
    }
    let (sign, digits) = match text.as_bytes().first()? {
        b'+' => (1, &text[1..]),
        b'-' => (-1, &text[1..]),
        _ => return None,
    };
    let (hours, minutes) = digits.split_once(':').unwrap_or((digits, "0"));
    let (hours, minutes): (i64, i64) = (hours.parse().ok()?, minutes.parse().ok()?);
    ((0..=14).contains(&hours) && (0..60).contains(&minutes))
        .then_some(sign * (hours * 60 + minutes))
}

/// A date, with a time and zone when written: `2024-11-24`,
/// `2024-11-24T13:46:40Z`, `2024-11-24 13:46+02:00`. The moment, in
/// milliseconds since 1970 (UTC), and the zone written.
fn parse_date(text: &str) -> Option<(i64, Option<i64>)> {
    let text = text.trim();
    let (date, time) = match text.split_once(['T', 't', ' ']) {
        Some((date, time)) => (date, Some(time.trim())),
        None => (text, None),
    };
    let mut parts = date.splitn(3, '-');
    let year: i64 = parts.next().filter(|y| y.len() == 4)?.parse().ok()?;
    let month: i64 = parts.next().filter(|m| m.len() == 2)?.parse().ok()?;
    let day: i64 = parts.next().filter(|d| d.len() == 2)?.parse().ok()?;
    if !(1..=12).contains(&month) || !(1..=days_in_month(year, month)).contains(&day) {
        return None;
    }
    let mut ms = days_from_civil(year, month, day) * MS_PER_DAY;
    let mut zone = None;
    if let Some(time) = time {
        let (clock, written_zone) = split_zone(time);
        zone = written_zone;
        ms += parse_clock(clock)?;
        ms -= zone.unwrap_or(0) * 60_000;
    }
    (FIRST_MS..=LAST_MS).contains(&ms).then_some((ms, zone))
}

/// A clock time split from the zone that ends it.
fn split_zone(time: &str) -> (&str, Option<i64>) {
    if let Some(clock) = time.strip_suffix(['Z', 'z']) {
        return (clock, Some(0));
    }
    match time.rfind(['+', '-']) {
        Some(at) => match parse_offset(&time[at..]) {
            Some(offset) => (&time[..at], Some(offset)),
            None => (time, None),
        },
        None => (time, None),
    }
}

/// `13:46`, `13:46:40` or `13:46:40.5` in milliseconds.
fn parse_clock(clock: &str) -> Option<i64> {
    let mut parts = clock.trim().splitn(3, ':');
    let hour: i64 = parts.next()?.parse().ok()?;
    let minute: i64 = parts.next()?.parse().ok()?;
    let (second, millis) = match parts.next() {
        None => (0, 0),
        Some(seconds) => {
            let (whole, fraction) = seconds.split_once('.').unwrap_or((seconds, ""));
            let millis = format!("{fraction:0<3}");
            (
                whole.parse::<i64>().ok()?,
                millis.get(..3)?.parse::<i64>().ok()?,
            )
        }
    };
    ((0..24).contains(&hour) && (0..60).contains(&minute) && (0..60).contains(&second))
        .then_some(((hour * 60 + minute) * 60 + second) * MS_PER_SECOND + millis)
}

/// What is asked about: a moment, and how it was given.
#[derive(Clone, Copy)]
struct Moment {
    ms: i64,
    offset: i64,
    /// What it is called in the first answer's detail.
    given: Given,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Given {
    Now,
    Seconds,
    Millis,
    Date,
}

/// How long a unit of time is, in milliseconds.
fn unit_ms(unit: &str) -> Option<i64> {
    Some(match unit {
        "s" | "sec" | "secs" | "second" | "seconds" => MS_PER_SECOND,
        "m" | "min" | "mins" | "minute" | "minutes" => 60 * MS_PER_SECOND,
        "h" | "hr" | "hrs" | "hour" | "hours" => 3_600 * MS_PER_SECOND,
        "d" | "day" | "days" => MS_PER_DAY,
        "w" | "week" | "weeks" => 7 * MS_PER_DAY,
        _ => return None,
    })
}

/// A span such as `3d`, `2h 30m` or `1 week`, in milliseconds.
fn parse_span(text: &str) -> Option<i64> {
    let mut total = 0_i64;
    let mut words = text.split_whitespace().peekable();
    let mut any = false;
    while let Some(word) = words.next() {
        let digits = word.bytes().take_while(u8::is_ascii_digit).count();
        let (number, unit) = word.split_at(digits);
        // The unit is the rest of the word, or the next word.
        let unit = if unit.is_empty() { words.next()? } else { unit };
        total = total.checked_add(number.parse::<i64>().ok()?.checked_mul(unit_ms(unit)?)?)?;
        any = true;
    }
    any.then_some(total)
}

/// A moment and the span added to it or taken from it: `now + 3d`,
/// `2024-11-24 - 2w`, `tomorrow + 9h 30m`. The two spaces around the sign
/// keep the dashes of a date apart from it.
fn split_shift(text: &str) -> Option<(&str, i64)> {
    let (at, sign) = [(" + ", 1), (" - ", -1)]
        .into_iter()
        .filter_map(|(sign, direction)| text.find(sign).map(|at| (at, direction)))
        .min_by_key(|&(at, _)| at)?;
    let span = parse_span(&text[at + 3..])?;
    Some((text[..at].trim(), sign * span))
}

/// The moment a query names.
fn parse(text: &str, now_ms: i64, forced: bool) -> Option<Moment> {
    let text = text.trim();
    let lower = text.to_ascii_lowercase();
    let (head, zone) = match lower.split_once(" in ") {
        Some((head, zone)) => (head.trim(), Some(parse_offset(zone)?)),
        None => (lower.as_str(), None),
    };
    if let Some((base, shift)) = split_shift(head) {
        let base = parse(base, now_ms, forced)?;
        // The time now is told to the second, as it is without a sum.
        let start = if base.given == Given::Now {
            base.ms - base.ms.rem_euclid(MS_PER_SECOND)
        } else {
            base.ms
        };
        let ms = start.checked_add(shift)?;
        return (FIRST_MS..=LAST_MS).contains(&ms).then_some(Moment {
            ms,
            offset: zone.unwrap_or(base.offset),
            given: Given::Date,
        });
    }
    let (word, rest) = split_word(head);
    let keyword = matches!(
        word,
        "timestamp" | "ts" | "epoch" | "unix" | "date" | "time"
    );
    let value = if keyword && !rest.is_empty() {
        rest
    } else {
        head
    };
    let day = |days: i64| (now_ms.div_euclid(MS_PER_DAY) + days) * MS_PER_DAY;
    let (ms, given, written) = match value {
        "now" => (now_ms, Given::Now, None),
        "today" => (day(0), Given::Date, None),
        "tomorrow" => (day(1), Given::Date, None),
        "yesterday" => (day(-1), Given::Date, None),
        _ => {
            let digits = value.strip_prefix('-').unwrap_or(value);
            if !digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_digit()) {
                let sensible = (9..=13).contains(&digits.len()) && digits.len() != 11;
                if !(keyword || forced || sensible) {
                    return None;
                }
                let number: i64 = value.parse().ok()?;
                if digits.len() <= 11 {
                    (number.checked_mul(MS_PER_SECOND)?, Given::Seconds, None)
                } else {
                    (number, Given::Millis, None)
                }
            } else {
                let (ms, written) = parse_date(value)?;
                (ms, Given::Date, written)
            }
        }
    };
    (FIRST_MS..=LAST_MS).contains(&ms).then_some(Moment {
        ms,
        offset: zone.or(written).unwrap_or(0),
        given,
    })
}

fn rows(moment: &Moment, now_ms: i64) -> Vec<Answer> {
    let Moment { ms, offset, given } = *moment;
    let row = |label: &str, text: String| Answer::new(Glyph::Clock, label, text);
    // The time now is told to the second; its milliseconds have a row of their own.
    let shown = if given == Given::Now {
        ms - ms.rem_euclid(MS_PER_SECOND)
    } else {
        ms
    };
    let mut answers = vec![row("ISO 8601", iso(shown, offset))];
    // What was typed is not given back.
    if given != Given::Seconds {
        answers.push(row(
            "Unix seconds",
            ms.div_euclid(MS_PER_SECOND).to_string(),
        ));
    }
    if given != Given::Millis {
        answers.push(row("Unix milliseconds", ms.to_string()));
    }
    answers.push(row("RFC 2822", rfc2822(ms, offset)));
    if given != Given::Now {
        // Told to the second, as the time now is, so that a sum of exactly
        // three days is not two days and a little.
        let whole_second = now_ms - now_ms.rem_euclid(MS_PER_SECOND);
        answers.push(row("Relative", relative(ms, whole_second)));
    }
    answers
}

impl PaletteTool for Time {
    fn name(&self) -> &'static str {
        "Date and time"
    }

    fn remembers_request(&self) -> bool {
        true
    }

    fn about(&self) -> &'static str {
        "Timestamps, dates and the time now"
    }

    fn glyph(&self) -> Glyph {
        Glyph::Clock
    }

    fn usage(&self) -> &'static [Usage] {
        const USAGE: &[Usage] = &[
            Usage::new("now", "[+ 3d] [- 2h]", "now + 3d"),
            Usage::new("timestamp", "<unix time | date>", "timestamp 1732450000"),
            Usage::new("", "<date> [in +05:30]", "2024-11-24 13:46"),
        ];
        USAGE
    }

    fn answer(&self, request: &Request<'_>, _: &mut dyn Rng) -> Vec<Answer> {
        parse(request.text, request.now_ms, request.forced)
            .map(|moment| rows(&moment, request.now_ms))
            .unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::{ask, ask_with};

    const NOW: i64 = 1_732_450_000_000;

    #[test]
    fn the_calendar_is_right_across_the_centuries() {
        for (days, date) in [
            (0, (1970, 1, 1)),
            (-1, (1969, 12, 31)),
            (19_722, (2023, 12, 31)),
            (11_016, (2000, 2, 29)),
            (-719_162, (1, 1, 1)),
            (2_932_896, (9999, 12, 31)),
        ] {
            assert_eq!(civil_from_days(days), date);
            assert_eq!(days_from_civil(date.0, date.1, date.2), days);
        }
        assert_eq!(days_in_month(1900, 2), 28);
        assert_eq!(days_in_month(2000, 2), 29);
    }

    #[test]
    fn a_span_is_added_to_a_moment_or_taken_from_it() {
        assert_eq!(ask("now + 3d")[0].text, "2024-11-27T12:06:40Z");
        assert_eq!(ask("now + 90m")[0].text, "2024-11-24T13:36:40Z");
        assert_eq!(ask("now - 2h 30m")[0].text, "2024-11-24T09:36:40Z");
        assert_eq!(ask("2024-11-24 + 1 week")[0].text, "2024-12-01T00:00:00Z");
        assert_eq!(ask("tomorrow + 9h")[0].text, "2024-11-25T09:00:00Z");
        assert_eq!(ask("2024-11-24 - 90d")[0].text, "2024-08-26T00:00:00Z");
        assert_eq!(
            ask("now + 1d in +02:00")[0].text,
            "2024-11-25T14:06:40+02:00"
        );
        // The sum is also told how far from now it is.
        assert!(ask("now + 3d").iter().any(|a| a.text == "in 3 days"));
    }

    #[test]
    fn a_sum_of_whole_days_is_whole_days_from_now_whatever_the_milliseconds() {
        let moment = parse("now + 3d", NOW + 500, false).expect("a moment");
        let answers = rows(&moment, NOW + 500);
        assert!(answers.iter().any(|a| a.text == "in 3 days"));
    }

    #[test]
    fn what_is_no_span_is_no_sum_of_time() {
        assert!(ask("now + soon").is_empty());
        assert!(ask("now + 3").is_empty());
        assert!(ask("now + 3x").is_empty());
        assert!(ask("main - 3d").is_empty());
    }

    #[test]
    fn a_timestamp_is_written_as_a_date() {
        assert_eq!(iso(1_732_450_000_000, 0), "2024-11-24T12:06:40Z");
        assert_eq!(iso(1_732_450_000_123, 0), "2024-11-24T12:06:40.123Z");
        assert_eq!(iso(1_732_450_000_000, 120), "2024-11-24T14:06:40+02:00");
        assert_eq!(iso(0, -330), "1969-12-31T18:30:00-05:30");
        assert_eq!(
            rfc2822(1_732_450_000_000, 0),
            "Sun, 24 Nov 2024 12:06:40 +0000"
        );
    }

    #[test]
    fn dates_in_every_written_form_are_read_back() {
        for (text, ms) in [
            ("2024-11-24", 1_732_406_400_000),
            ("2024-11-24T12:06:40Z", 1_732_450_000_000),
            ("2024-11-24 12:06", 1_732_449_960_000),
            ("2024-11-24T14:06:40+02:00", 1_732_450_000_000),
            ("2024-11-24T12:06:40.5Z", 1_732_450_000_500),
        ] {
            assert_eq!(parse_date(text).map(|(ms, _)| ms), Some(ms), "{text}");
        }
        for text in [
            "2024-13-01",
            "2024-02-30",
            "2024-1-1",
            "24-01-01",
            "2024-01-01T25:00",
            "2024-01-01T12",
        ] {
            assert_eq!(parse_date(text), None, "{text}");
        }
    }

    #[test]
    fn a_ten_digit_number_is_a_timestamp_and_a_thirteen_digit_one_is_in_milliseconds() {
        let answers = ask("1732450000");
        assert_eq!(answers[0].text, "2024-11-24T12:06:40Z");
        assert_eq!(answers[0].detail, "ISO 8601");
        assert!(answers.iter().any(|a| a.text == "1732450000000"));
        assert!(answers.iter().any(|a| a.text == "just now"));
        assert_eq!(ask("1732450000000")[0].text, "2024-11-24T12:06:40Z");
    }

    #[test]
    fn other_numbers_are_left_to_the_files_unless_asked_about() {
        assert!(ask("42").is_empty());
        assert!(ask("2024").is_empty());
        assert!(ask("12345678901").is_empty());
        assert_eq!(ask("ts 86400")[0].text, "1970-01-02T00:00:00Z");
        let forced = ask_with("86400", None, true);
        let dates: Vec<_> = forced
            .iter()
            .filter(|a| a.tool == "Date and time")
            .collect();
        assert_eq!(dates[0].text, "1970-01-02T00:00:00Z");
        assert_eq!(ask("epoch -1")[0].text, "1969-12-31T23:59:59Z");
    }

    #[test]
    fn now_is_given_in_the_formats_developers_ask_for() {
        let answers = ask("now");
        let texts: Vec<_> = answers.iter().map(|a| a.text.as_str()).collect();
        assert_eq!(
            texts,
            [
                "2024-11-24T12:06:40Z",
                "1732450000",
                "1732450000000",
                "Sun, 24 Nov 2024 12:06:40 +0000"
            ]
        );
        assert_eq!(ask("now in utc+2")[0].text, "2024-11-24T14:06:40+02:00");
        assert_eq!(ask("now in -05:30")[0].text, "2024-11-24T06:36:40-05:30");
        assert_eq!(ask("today")[0].text, "2024-11-24T00:00:00Z");
        assert_eq!(ask("tomorrow")[0].text, "2024-11-25T00:00:00Z");
        assert_eq!(ask("yesterday")[0].text, "2024-11-23T00:00:00Z");
    }

    #[test]
    fn a_date_gives_its_timestamp() {
        let answers = ask("2024-11-24");
        assert_eq!(answers[1].text, "1732406400");
        assert_eq!(answers[1].detail, "Unix seconds");
        assert!(answers.iter().any(|a| a.text == "12 hours ago"));
    }

    #[test]
    fn relative_times_pick_the_largest_unit() {
        let hour = 3_600_000;
        assert_eq!(relative(NOW - 3 * 86_400_000, NOW), "3 days ago");
        assert_eq!(relative(NOW + hour, NOW), "in 1 hour");
        assert_eq!(relative(NOW - 61_000, NOW), "1 minute ago");
        assert_eq!(relative(NOW - 400 * 86_400_000, NOW), "1 year ago");
        assert_eq!(relative(NOW - 2_000, NOW), "just now");
    }

    #[test]
    fn offsets_read_in_every_spelling() {
        assert_eq!(parse_offset("utc"), Some(0));
        assert_eq!(parse_offset("Z"), Some(0));
        assert_eq!(parse_offset("+2"), Some(120));
        assert_eq!(parse_offset("gmt-3"), Some(-180));
        assert_eq!(parse_offset("utc+05:30"), Some(330));
        assert_eq!(parse_offset("+15"), None);
        assert_eq!(parse_offset("pst"), None);
    }
}
