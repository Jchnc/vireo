//! Cron schedules, said in words, with the times they run next.

use crate::args::after_keyword;
use crate::time::{MS_PER_DAY, civil_from_days, iso, relative};
use crate::{Answer, Glyph, PaletteTool, Request, Rng, Usage};

pub(crate) struct Cron;

/// How many of the next runs are listed.
const RUNS: usize = 3;

/// How far ahead runs are looked for, in days: a schedule that is for the
/// 29th of February comes round within four years.
const HORIZON: i64 = 4 * 366;

const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];
const WEEKDAYS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];

/// The shortcuts that stand for a schedule.
const SHORTCUTS: [(&str, &str); 7] = [
    ("@yearly", "0 0 1 1 *"),
    ("@annually", "0 0 1 1 *"),
    ("@monthly", "0 0 1 * *"),
    ("@weekly", "0 0 * * 0"),
    ("@daily", "0 0 * * *"),
    ("@midnight", "0 0 * * *"),
    ("@hourly", "0 * * * *"),
];

/// One field of a schedule: which values it holds, as bits.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Field {
    bits: u64,
    /// The text it was written as, such as `*/5`.
    text: String,
}

impl Field {
    /// `*`, `*/5`, `1-5`, `1,15`, `mon-fri` or `10-30/10`, for values from
    /// `first` to `last`, where `names` spell the values from `first` on.
    /// A `last` of 7 is for weekdays, whose Sunday is 0 and 7 both.
    fn parse(text: &str, first: u32, last: u32, names: &[&str]) -> Option<Self> {
        let value = |word: &str| -> Option<u32> {
            let by_name = names
                .iter()
                .position(|name| name.eq_ignore_ascii_case(word))
                .and_then(|at| u32::try_from(at).ok())
                .map(|at| first + at);
            by_name.or_else(|| word.parse().ok())
        };
        let mut bits = 0_u64;
        for item in text.split(',') {
            let (range, step) = match item.split_once('/') {
                Some((range, step)) => (range, step.parse::<u32>().ok().filter(|step| *step > 0)?),
                None => (item, 1),
            };
            let (low, high) = match range {
                "*" => (first, last),
                _ => match range.split_once('-') {
                    Some((low, high)) => (value(low)?, value(high)?),
                    // `5/10` runs from 5 to the end.
                    None if item.contains('/') => (value(range)?, last),
                    None => {
                        let one = value(range)?;
                        (one, one)
                    }
                },
            };
            if low > high || low < first || high > last {
                return None;
            }
            let mut at = low;
            while at <= high {
                bits |= 1 << at;
                at += step;
            }
        }
        if last == 7 && bits >> 7 & 1 == 1 {
            bits = bits & !(1 << 7) | 1;
        }
        Some(Self {
            bits,
            text: text.to_owned(),
        })
    }

    fn has(&self, value: u32) -> bool {
        self.bits >> value & 1 == 1
    }

    /// The values it holds, ascending, within `first` to `last`.
    fn values(&self, first: u32, last: u32) -> Vec<u32> {
        (first..=last).filter(|&value| self.has(value)).collect()
    }

    /// Whether it is `*`, every value.
    fn any(&self) -> bool {
        self.text == "*"
    }

    /// The step of `*/n`.
    fn every(&self) -> Option<u32> {
        self.text.strip_prefix("*/")?.parse().ok()
    }
}

/// A schedule of five fields.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Schedule {
    minutes: Field,
    hours: Field,
    days: Field,
    months: Field,
    weekdays: Field,
}

impl Schedule {
    fn parse(text: &str) -> Option<Self> {
        let text = text.trim();
        let expanded = SHORTCUTS
            .iter()
            .find(|(shortcut, _)| shortcut.eq_ignore_ascii_case(text))
            .map_or(text, |(_, schedule)| schedule);
        let words: Vec<&str> = expanded.split_whitespace().collect();
        let [minutes, hours, days, months, weekdays] = words.as_slice() else {
            return None;
        };
        Some(Self {
            minutes: Field::parse(minutes, 0, 59, &[])?,
            hours: Field::parse(hours, 0, 23, &[])?,
            days: Field::parse(days, 1, 31, &[])?,
            months: Field::parse(months, 1, 12, &MONTHS)?,
            weekdays: Field::parse(weekdays, 0, 7, &WEEKDAYS)?,
        })
    }

    /// Whether the day `days` after 1970-01-01 is one it runs on: when both
    /// the day of the month and the weekday are given, either will do, as
    /// cron has it.
    fn runs_on(&self, days: i64) -> bool {
        let (_, month, day) = civil_from_days(days);
        let weekday = (days + 4).rem_euclid(7);
        let (Ok(month), Ok(day), Ok(weekday)) = (
            u32::try_from(month),
            u32::try_from(day),
            u32::try_from(weekday),
        ) else {
            return false;
        };
        if !self.months.has(month) {
            return false;
        }
        match (self.days.any(), self.weekdays.any()) {
            (true, true) => true,
            (false, true) => self.days.has(day),
            (true, false) => self.weekdays.has(weekday),
            (false, false) => self.days.has(day) || self.weekdays.has(weekday),
        }
    }

    /// The first `RUNS` times from `from_ms` on, in milliseconds since 1970.
    fn next(&self, from_ms: i64) -> Vec<i64> {
        let hours = self.hours.values(0, 23);
        let minutes = self.minutes.values(0, 59);
        let first_day = from_ms.div_euclid(MS_PER_DAY);
        let mut runs = Vec::new();
        for day in first_day..first_day + HORIZON {
            if !self.runs_on(day) {
                continue;
            }
            for &hour in &hours {
                for &minute in &minutes {
                    let at = day * MS_PER_DAY + (i64::from(hour) * 60 + i64::from(minute)) * 60_000;
                    if at >= from_ms {
                        runs.push(at);
                        if runs.len() == RUNS {
                            return runs;
                        }
                    }
                }
            }
        }
        runs
    }

    /// What it does, in words.
    fn describe(&self) -> String {
        let time = self.time_phrase();
        let day = self.day_phrase();
        let month = self.month_phrase();
        // "Every 5 minutes, every day" says nothing more than the first.
        let repeats = time.starts_with("Every");
        let mut parts = vec![time];
        if let Some(day) = day {
            parts.push(day);
        } else if !repeats && month.is_none() {
            parts.push("every day".to_owned());
        }
        parts.extend(month);
        parts.join(", ")
    }

    fn time_phrase(&self) -> String {
        let (minutes, hours) = (&self.minutes, &self.hours);
        let minute_list = minutes.values(0, 59);
        let hour_list = hours.values(0, 23);
        if minutes.any() && hours.any() {
            return "Every minute".to_owned();
        }
        if let Some(step) = minutes.every() {
            return match (hours.any(), hour_list.as_slice()) {
                (true, _) => format!("Every {step} minutes"),
                // Every quarter of an hour from the start of the first hour to the
                // end of the last of a run of hours.
                _ if runs(&hour_list).len() == 1 => format!(
                    "Every {step} minutes, from {:02}:00 to {:02}:59",
                    hour_list[0],
                    hour_list[hour_list.len() - 1]
                ),
                _ => format!(
                    "Every {step} minutes, past hour {}",
                    join(&ranges(&hour_list))
                ),
            };
        }
        if let (Some(step), [minute]) = (hours.every(), minute_list.as_slice()) {
            return if *minute == 0 {
                format!("Every {step} hours")
            } else {
                format!("Every {step} hours, at minute {minute}")
            };
        }
        match (minute_list.as_slice(), hours.any()) {
            ([0], true) => return "Every hour".to_owned(),
            ([minute], true) => return format!("At minute {minute} of every hour"),
            _ => {}
        }
        if let [minute] = minute_list.as_slice() {
            let times: Vec<String> = hour_list
                .iter()
                .map(|hour| format!("{hour:02}:{minute:02}"))
                .collect();
            if times.len() <= 4 {
                return format!("At {}", join(&times));
            }
        }
        format!(
            "At minute {} past hour {}",
            join(&ranges(&minute_list)),
            join(&ranges(&hour_list))
        )
    }

    fn day_phrase(&self) -> Option<String> {
        let weekdays = self.weekdays.values(0, 6);
        let days = self.days.values(1, 31);
        let week = || {
            let named: Vec<String> = weekday_runs(&weekdays);
            format!("on {}", join(&named))
        };
        let month = || format!("on day {} of the month", join(&ranges(&days)));
        match (self.days.any(), self.weekdays.any()) {
            (true, true) => None,
            (true, false) => Some(week()),
            (false, true) => Some(month()),
            (false, false) => Some(format!("{} and {}", month(), week())),
        }
    }

    fn month_phrase(&self) -> Option<String> {
        if self.months.any() {
            return None;
        }
        let named: Vec<String> = self
            .months
            .values(1, 12)
            .into_iter()
            .map(|month| MONTHS[month as usize - 1].to_owned())
            .collect();
        Some(format!("in {}", join(&named)))
    }
}

/// `a, b and c`.
fn join(items: &[String]) -> String {
    match items {
        [] => String::new(),
        [one] => one.clone(),
        [head @ .., last] => format!("{} and {last}", head.join(", ")),
    }
}

/// Runs of consecutive numbers written as `1-5`.
fn ranges(values: &[u32]) -> Vec<String> {
    runs(values)
        .into_iter()
        .map(|(low, high)| match high - low {
            0 => low.to_string(),
            1 => format!("{low}, {high}"),
            _ => format!("{low}-{high}"),
        })
        .collect()
}

/// Weekdays, with the runs of three or more written as `Mon–Fri`.
fn weekday_runs(weekdays: &[u32]) -> Vec<String> {
    let mut named = Vec::new();
    for (low, high) in runs(weekdays) {
        let (low, high) = (low as usize, high as usize);
        if high - low >= 2 {
            named.push(format!("{}–{}", WEEKDAYS[low], WEEKDAYS[high]));
        } else {
            named.extend((low..=high).map(|day| WEEKDAYS[day].to_owned()));
        }
    }
    named
}

/// `values`, ascending, as runs of consecutive ones: first and last.
fn runs(values: &[u32]) -> Vec<(u32, u32)> {
    let mut runs: Vec<(u32, u32)> = Vec::new();
    for &value in values {
        match runs.last_mut() {
            Some((_, high)) if *high + 1 == value => *high = value,
            _ => runs.push((value, value)),
        }
    }
    runs
}

/// The schedule the request names: after the keyword, or five fields of
/// which one is a `*`, which is what is typed of nothing else.
fn schedule_of(text: &str) -> Option<Schedule> {
    let text = text.trim();
    match after_keyword(text, &["cron", "crontab"]) {
        Some(rest) => Schedule::parse(rest),
        None if text.starts_with('@') || text.contains('*') => Schedule::parse(text),
        None => None,
    }
}

impl PaletteTool for Cron {
    fn name(&self) -> &'static str {
        "Cron"
    }

    fn about(&self) -> &'static str {
        "Say a cron schedule in words, with its next runs"
    }

    fn glyph(&self) -> Glyph {
        Glyph::Clock
    }

    fn usage(&self) -> &'static [Usage] {
        const USAGE: &[Usage] = &[Usage::new(
            "cron",
            "<minute hour day month weekday>",
            "cron */15 9-17 * * mon-fri",
        )];
        USAGE
    }

    fn answer(&self, request: &Request<'_>, _: &mut dyn Rng) -> Vec<Answer> {
        let Some(schedule) = schedule_of(request.text) else {
            return Vec::new();
        };
        let mut answers = vec![Answer::new(Glyph::Clock, "Schedule", schedule.describe())];
        // The runs start with the next whole minute.
        let from = (request.now_ms.div_euclid(60_000) + 1) * 60_000;
        for at in schedule.next(from) {
            answers.push(Answer::new(
                Glyph::Clock,
                format!("Next run · {}", relative(at, request.now_ms)),
                iso(at, 0),
            ));
        }
        answers
    }
}

#[cfg(test)]
mod tests {
    use crate::tests::ask;

    fn said(text: &str) -> String {
        ask(text)[0].text.clone()
    }

    #[test]
    fn a_schedule_is_said_in_words() {
        assert_eq!(said("cron */5 * * * *"), "Every 5 minutes");
        assert_eq!(said("cron * * * * *"), "Every minute");
        assert_eq!(said("cron 0 * * * *"), "Every hour");
        assert_eq!(said("cron 30 9 * * *"), "At 09:30, every day");
        assert_eq!(said("cron 0 9 * * 1-5"), "At 09:00, on Mon–Fri");
        assert_eq!(said("cron 0 0 1 * *"), "At 00:00, on day 1 of the month");
        assert_eq!(said("cron 0 0 * jan,jul *"), "At 00:00, in Jan and Jul");
        assert_eq!(said("cron 15 */6 * * *"), "Every 6 hours, at minute 15");
        assert_eq!(
            said("cron 0 9,17 * * 0,6"),
            "At 09:00 and 17:00, on Sun and Sat"
        );
    }

    #[test]
    fn minutes_that_repeat_are_said_within_the_hours_they_run_in() {
        assert_eq!(
            said("cron */15 9-17 * * mon-fri"),
            "Every 15 minutes, from 09:00 to 17:59, on Mon–Fri"
        );
        assert_eq!(
            said("cron */10 8,12 * * *"),
            "Every 10 minutes, past hour 8 and 12"
        );
    }

    #[test]
    fn the_shortcuts_are_schedules() {
        assert_eq!(said("@daily"), "At 00:00, every day");
        assert_eq!(said("cron @hourly"), "Every hour");
    }

    #[test]
    fn the_next_runs_follow_the_time_now() {
        // The test clock is 2024-11-24 12:06:40 UTC, a Sunday.
        let answers = ask("cron 30 9 * * *");
        let runs: Vec<_> = answers[1..].iter().map(|a| a.text.as_str()).collect();
        assert_eq!(
            runs,
            [
                "2024-11-25T09:30:00Z",
                "2024-11-26T09:30:00Z",
                "2024-11-27T09:30:00Z"
            ]
        );
        let weekdays = ask("cron 0 9 * * mon-fri");
        assert_eq!(weekdays[1].text, "2024-11-25T09:00:00Z");
        assert!(weekdays[1].detail.contains("in "));
        // A run in the minute after the one it is now is the next.
        assert_eq!(ask("cron 7 12 * * *")[1].text, "2024-11-24T12:07:00Z");
    }

    #[test]
    fn a_day_and_a_weekday_together_are_either() {
        let answers = ask("cron 0 0 25 * mon");
        // Monday the 25th is both a day and a Monday; then comes the next Monday.
        assert_eq!(answers[1].text, "2024-11-25T00:00:00Z");
        assert_eq!(answers[2].text, "2024-12-02T00:00:00Z");
    }

    #[test]
    fn a_schedule_that_is_never_asked_for_by_accident() {
        assert!(ask("cron 61 * * * *").is_empty());
        assert!(ask("cron * * *").is_empty());
        assert!(ask("1 2 3 4 5").is_empty());
        assert!(ask("cron").is_empty());
        // Five fields with a star are a schedule without the keyword.
        assert_eq!(said("*/10 * * * *"), "Every 10 minutes");
    }

    #[test]
    fn sunday_is_seven_too() {
        assert_eq!(said("cron 0 0 * * 7"), "At 00:00, on Sun");
    }
}
