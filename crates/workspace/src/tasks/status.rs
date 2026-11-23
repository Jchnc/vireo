//! How a task run ended, and how that reads in the status bar.

use std::time::Duration;

/// How a run ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Outcome {
    Succeeded,
    /// With the exit code, when the shell reported one.
    Failed(Option<i32>),
    /// Ended by the user.
    Stopped,
}

impl Outcome {
    /// The outcome of a process that ended with `code`, after the user
    /// asked it to stop or not.
    pub fn of_exit(code: Option<i32>, stopping: bool) -> Self {
        match code {
            Some(0) if !stopping => Self::Succeeded,
            _ if stopping => Self::Stopped,
            code => Self::Failed(code),
        }
    }

    /// What the status bar's tooltip says: `build finished in 2.3 s`.
    pub fn describe(self, name: &str, took: Duration) -> String {
        let took = duration_text(took);
        match self {
            Self::Succeeded => format!("{name} finished in {took}"),
            Self::Failed(Some(code)) => format!("{name} failed with exit code {code} after {took}"),
            Self::Failed(None) => format!("{name} failed after {took}"),
            Self::Stopped => format!("{name} was stopped after {took}"),
        }
    }
}

/// A duration as a short phrase: `0.4s`, `12s`, `1m 05s`, `2h 03m`.
pub(crate) fn duration_text(took: Duration) -> String {
    let seconds = took.as_secs();
    match seconds {
        0 => format!("{:.1}s", took.as_secs_f64()),
        1..=59 => format!("{seconds}s"),
        60..=3599 => format!("{}m {:02}s", seconds / 60, seconds % 60),
        _ => format!("{}h {:02}m", seconds / 3600, seconds % 3600 / 60),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn durations_read_in_the_largest_fitting_unit() {
        let text = |millis| duration_text(Duration::from_millis(millis));

        assert_eq!(text(0), "0.0s");
        assert_eq!(text(420), "0.4s");
        assert_eq!(text(999), "1.0s");
        assert_eq!(text(1_000), "1s");
        assert_eq!(text(12_900), "12s");
        assert_eq!(text(60_000), "1m 00s");
        assert_eq!(text(65_000), "1m 05s");
        assert_eq!(text(3_599_000), "59m 59s");
        assert_eq!(text(3_600_000), "1h 00m");
        assert_eq!(text(7_380_000), "2h 03m");
    }

    #[test]
    fn exit_codes_and_stopping_decide_the_outcome() {
        assert_eq!(Outcome::of_exit(Some(0), false), Outcome::Succeeded);
        assert_eq!(
            Outcome::of_exit(Some(101), false),
            Outcome::Failed(Some(101))
        );
        assert_eq!(Outcome::of_exit(None, false), Outcome::Failed(None));
        assert_eq!(Outcome::of_exit(None, true), Outcome::Stopped);
        // It may finish on its own before the stop reaches it.
        assert_eq!(Outcome::of_exit(Some(0), true), Outcome::Stopped);
    }

    #[test]
    fn each_outcome_has_its_own_sentence() {
        let took = Duration::from_millis(2_300);

        assert_eq!(
            Outcome::Succeeded.describe("cargo: build", took),
            "cargo: build finished in 2s"
        );
        assert_eq!(
            Outcome::Failed(Some(101)).describe("cargo: test", took),
            "cargo: test failed with exit code 101 after 2s"
        );
        assert_eq!(
            Outcome::Failed(None).describe("make: all", took),
            "make: all failed after 2s"
        );
        assert_eq!(
            Outcome::Stopped.describe("npm: dev", took),
            "npm: dev was stopped after 2s"
        );
    }
}
