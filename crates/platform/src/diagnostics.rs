//! What Vireo leaves behind for whoever has to find out why it stopped, in the configuration
//! folder: `crash.log` for panics and fatal errors, and `sessions.log` for how each run began
//! and ended. A run that began and never ended was killed from outside, which no handler in the
//! process can see.
//!
//! Only times, process numbers, versions, paths and the messages of Rust and Windows are
//! written. Each file keeps its latest entries and never grows past [`MAX_LOG_BYTES`].

use std::fs::{self, OpenOptions};
use std::io::Write as _;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

#[cfg(windows)]
mod fatal;

/// The file that holds panics and fatal errors.
pub const CRASH_LOG: &str = "crash.log";
/// The file that holds the start and the end of each run, and each launch that was handed on.
pub const SESSIONS_LOG: &str = "sessions.log";
/// How large a log may grow before its older half is dropped.
pub const MAX_LOG_BYTES: u64 = 256 * 1024;

/// The word that stands for a run that began, in [`SESSIONS_LOG`].
const START: &str = "start";
/// The word that stands for a run that ended on its own.
const EXIT: &str = "exit";

/// Starts recording what no panic hook can see: on Windows a stack overflow, an access violation
/// and the other errors that end the process, and the closing of the console of a build that
/// has one. Call it once, early.
pub fn watch_fatal_errors() {
    #[cfg(windows)]
    if let Some(dir) = crate::config_dir() {
        fatal::install(&dir.join(CRASH_LOG));
    }
}

/// Writes the end of a run that ended on its own: the line in the sessions log, and the removal
/// of the crash log if nothing was written to it, which [`watch_fatal_errors`] had to create to
/// have a file to write to when the process is going down.
pub fn record_exit(seconds: u64) {
    if let Some(dir) = crate::config_dir() {
        remove_if_empty(&dir.join(CRASH_LOG));
    }
    record_session(&exit_event(seconds));
}

fn remove_if_empty(path: &Path) {
    if fs::metadata(path).is_ok_and(|metadata| metadata.len() == 0) {
        let _ = fs::remove_file(path);
    }
}

/// Adds one line, `<time> pid=<pid> <event>`, to the sessions log.
pub fn record_session(event: &str) {
    let line = format!(
        "{} pid={} {event}\n",
        timestamp(SystemTime::now()),
        std::process::id()
    );
    append(SESSIONS_LOG, &line);
}

/// Adds `report` to the crash log under a heading with the time and the process number.
pub fn record_crash(report: &str) {
    let text = format!(
        "== {} pid={}\n{report}\n\n",
        timestamp(SystemTime::now()),
        std::process::id()
    );
    append(CRASH_LOG, &text);
}

/// Notes in the sessions log when the run before this one never wrote that it ended, which
/// tells that something outside the process ended it: a kill, a closed console, a power cut.
/// Call it before the first [`record_session`] of the run.
pub fn note_previous_run() {
    let Some(dir) = crate::config_dir() else {
        return;
    };
    let Ok(log) = fs::read_to_string(dir.join(SESSIONS_LOG)) else {
        return;
    };
    if let Some(pid) = unfinished_run(&log) {
        record_session(&format!("the run of pid={pid} never wrote that it ended"));
    }
}

/// The process number of the run that `log` ends with when that run began and did not end.
/// Runs that were started beside another one (`start new-instance`) are left out, for they end
/// in any order.
fn unfinished_run(log: &str) -> Option<u32> {
    let last = log.lines().rev().find_map(|line| {
        let mut words = line.split_whitespace().skip(1);
        let pid = words.next()?.strip_prefix("pid=")?.parse::<u32>().ok()?;
        let event = words.next()?;
        let alone = words.next() != Some("new-instance");
        (event == START || event == EXIT).then_some((pid, event, alone))
    })?;
    match last {
        (pid, START, true) => Some(pid),
        _ => None,
    }
}

/// The text of the sessions log's line for the start of a run.
pub fn start_event(version: &str, new_instance: bool) -> String {
    if new_instance {
        format!("{START} new-instance {version}")
    } else {
        format!("{START} {version}")
    }
}

/// The text of the sessions log's line for the end of a run that had been going for `seconds`.
fn exit_event(seconds: u64) -> String {
    format!("{EXIT} after {seconds} s")
}

fn append(name: &str, text: &str) {
    let Some(dir) = crate::config_dir() else {
        return;
    };
    let _ = fs::create_dir_all(&dir);
    let path = dir.join(name);
    shorten(&path);
    if let Ok(mut file) = OpenOptions::new().create(true).append(true).open(path) {
        let _ = file.write_all(text.as_bytes());
    }
}

/// Drops the older half of `path`, from the start of a line, once it is over the limit.
fn shorten(path: &Path) {
    let Ok(text) = fs::read_to_string(path) else {
        return;
    };
    if (text.len() as u64) <= MAX_LOG_BYTES {
        return;
    }
    let mut from = text.len() / 2;
    while !text.is_char_boundary(from) {
        from += 1;
    }
    let kept = text[from..].split_once('\n').map_or("", |(_, rest)| rest);
    let _ = fs::write(path, kept);
}

/// `2026-11-30T21:05:03Z`: the time in UTC, which a person reads the same wherever they are.
pub fn timestamp(at: SystemTime) -> String {
    let mut text = String::new();
    let _ = write_timestamp(&mut text, at);
    text
}

/// Writes [`timestamp`] to `out`, which a handler of a fatal error does without allocating.
pub(crate) fn write_timestamp(out: &mut impl std::fmt::Write, at: SystemTime) -> std::fmt::Result {
    let seconds = at
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_secs());
    let (days, rest) = (seconds / 86_400, seconds % 86_400);
    let (year, month, day) = civil_from_days(days);
    write!(
        out,
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z",
        rest / 3600,
        rest % 3600 / 60,
        rest % 60
    )
}

/// The date of a day counted from 1970-01-01 (Howard Hinnant's `civil_from_days`).
#[expect(
    clippy::cast_possible_wrap,
    clippy::cast_sign_loss,
    reason = "the day count and the parts of a date are small and positive"
)]
fn civil_from_days(days: u64) -> (u64, u64, u64) {
    let z = days as i64 + 719_468;
    let era = z.div_euclid(146_097);
    let day_of_era = z.rem_euclid(146_097);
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
    (year as u64, month as u64, day as u64)
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    fn at(seconds: u64) -> SystemTime {
        UNIX_EPOCH + Duration::from_secs(seconds)
    }

    #[test]
    fn times_are_written_in_utc() {
        assert_eq!(timestamp(at(0)), "1970-01-01T00:00:00Z");
        assert_eq!(timestamp(at(951_782_400 + 86_399)), "2000-02-29T23:59:59Z");
        assert_eq!(timestamp(at(1_796_072_703)), "2026-11-30T21:05:03Z");
    }

    #[test]
    fn a_run_that_began_and_has_no_end_is_the_one_to_report() {
        let log = "2026-11-30T10:00:00Z pid=7 start 0.1.0\n\
                   2026-11-30T10:05:00Z pid=7 exit after 300 s\n\
                   2026-11-30T11:00:00Z pid=9 start 0.1.0\n\
                   2026-11-30T11:00:30Z pid=12 forwarded 1 path to pid=9, then exited\n";
        assert_eq!(unfinished_run(log), Some(9));
    }

    #[test]
    fn a_run_that_ended_or_ran_beside_another_is_not_reported() {
        assert_eq!(unfinished_run(""), None);
        let ended = "t pid=7 start 0.1.0\nt pid=7 exit after 3 s\n";
        assert_eq!(unfinished_run(ended), None);
        let beside = "t pid=7 start new-instance 0.1.0\n";
        assert_eq!(unfinished_run(beside), None);
    }

    #[test]
    fn a_crash_log_nothing_was_written_to_is_removed_and_one_with_a_crash_is_kept() {
        let dir = tempfile::tempdir().unwrap();
        let (empty, written) = (dir.path().join("empty"), dir.path().join("written"));
        fs::write(&empty, "").unwrap();
        fs::write(&written, "== crash").unwrap();
        remove_if_empty(&empty);
        remove_if_empty(&written);
        assert!(!empty.exists());
        assert!(written.exists());
    }

    #[test]
    fn a_log_over_the_limit_keeps_its_newer_whole_lines() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("log");
        let line = format!("{}\n", "x".repeat(99));
        let lines = usize::try_from(MAX_LOG_BYTES).unwrap() / line.len() + 10;
        fs::write(&path, line.repeat(lines)).unwrap();
        shorten(&path);
        let kept = fs::read_to_string(&path).unwrap();
        assert!(kept.len() as u64 <= MAX_LOG_BYTES);
        assert!(kept.len() > line.len());
        assert!(kept.lines().all(|kept| kept.len() == 99));
    }
}
