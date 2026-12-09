//! The words of a block: its command laid out in lines, and what its line of status says.

use std::time::Duration;

use vireo_terminal::{BlockState, Run, SnapshotLine, TermColor, running};

/// The lines a command takes in a terminal of `columns` columns: each line of it, broken where
/// the terminal would break it. A command always takes a line.
pub(super) fn command_lines(command: &str, columns: usize) -> Vec<String> {
    let columns = columns.max(1);
    let mut lines = Vec::new();
    for line in command.trim_end().lines() {
        let line = line.trim_end_matches('\r');
        let mut chars = line.chars().peekable();
        if chars.peek().is_none() {
            lines.push(String::new());
        }
        while chars.peek().is_some() {
            lines.push(chars.by_ref().take(columns).collect());
        }
    }
    if lines.is_empty() {
        lines.push(String::new());
    }
    lines
}

/// How many lines [`command_lines`] gives.
pub(super) fn command_rows(command: &str, columns: usize) -> usize {
    let columns = columns.max(1);
    let rows: usize = command
        .trim_end()
        .lines()
        .map(|line| {
            let width = line.trim_end_matches('\r').chars().count();
            width.div_ceil(columns).max(1)
        })
        .sum();
    rows.max(1)
}

/// What the line of a block says at its right: the exit code when it is not a success, and how
/// long the command took or has been running.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(super) struct Status {
    pub code: Option<String>,
    pub time: Option<String>,
}

pub(super) fn status(
    state: BlockState,
    elapsed: impl Fn(std::time::Instant) -> Duration,
) -> Status {
    match state {
        BlockState::Running { since } => Status {
            code: None,
            time: Some(running(elapsed(since))),
        },
        BlockState::Finished { code, took } => Status {
            code: code
                .filter(|code| *code != 0)
                .map(|code| format!("exit {code}")),
            time: Some(vireo_terminal::duration(took)),
        },
        BlockState::Prompt | BlockState::Empty => Status::default(),
    }
}

/// Whether a finished command failed, which the rail at the left of its block says.
pub(super) fn failed(state: BlockState) -> bool {
    matches!(state, BlockState::Finished { code: Some(code), .. } if code != 0)
}

/// What the line of a collapsed block says: how much of the output is hidden.
pub(super) fn hidden_label(lines: usize) -> String {
    if lines == 1 {
        "1 line hidden".to_owned()
    } else {
        format!("{lines} lines hidden")
    }
}

/// `line` with the cells before `before` drawn in `tint`: the prompt of the line being typed.
/// A run that reaches over the column is cut there.
pub(super) fn tint_before(line: &mut SnapshotLine, before: u16, tint: TermColor) {
    let mut runs = Vec::with_capacity(line.runs.len() + 1);
    for run in std::mem::take(&mut line.runs) {
        if run.column >= before {
            runs.push(run);
        } else if run.column + run.width <= before {
            runs.push(Run { fg: tint, ..run });
        } else if !run.wide && run.text.chars().count() == usize::from(run.width) {
            let cut = before - run.column;
            let head: String = run.text.chars().take(usize::from(cut)).collect();
            let tail: String = run.text.chars().skip(usize::from(cut)).collect();
            runs.push(Run {
                width: cut,
                text: head,
                fg: tint,
                ..run.clone()
            });
            runs.push(Run {
                column: before,
                width: run.width - cut,
                text: tail,
                ..run
            });
        } else {
            runs.push(Run { fg: tint, ..run });
        }
    }
    line.runs = runs;
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use super::*;

    #[test]
    fn a_command_breaks_where_the_terminal_does_and_always_takes_a_line() {
        assert_eq!(command_lines("ls", 80), ["ls"]);
        assert_eq!(command_lines("abcdef", 4), ["abcd", "ef"]);
        assert_eq!(command_lines("a\nb\n", 80), ["a", "b"]);
        assert_eq!(command_lines("a\n\nb", 80), ["a", "", "b"]);
        assert_eq!(command_lines("", 80), [""]);
        assert_eq!(command_lines("x\r\ny", 80), ["x", "y"]);
        assert_eq!(command_lines("ab", 0), ["a", "b"]);
    }

    #[test]
    fn the_count_of_lines_agrees_with_the_lines() {
        for command in [
            "",
            "ls",
            "abcdef",
            "a\n\nb",
            "x\r\ny",
            "long ".repeat(30).as_str(),
        ] {
            for columns in [1, 4, 10, 80] {
                assert_eq!(
                    command_rows(command, columns),
                    command_lines(command, columns).len(),
                    "{command:?} in {columns}"
                );
            }
        }
    }

    fn at(seconds: u64) -> impl Fn(Instant) -> Duration {
        move |_| Duration::from_secs(seconds)
    }

    #[test]
    fn a_failed_command_says_its_code_before_its_time() {
        let state = BlockState::Finished {
            code: Some(101),
            took: Duration::from_millis(18_200),
        };
        let said = status(state, at(0));
        assert_eq!(said.code.as_deref(), Some("exit 101"));
        assert_eq!(said.time.as_deref(), Some("18.2s"));
        assert!(failed(state));
    }

    #[test]
    fn a_success_and_an_unknown_end_say_only_the_time() {
        for code in [Some(0), None] {
            let state = BlockState::Finished {
                code,
                took: Duration::from_millis(40),
            };
            assert_eq!(
                status(state, at(0)),
                Status {
                    code: None,
                    time: Some("0.04s".to_owned())
                }
            );
            assert!(!failed(state));
        }
    }

    #[test]
    fn a_running_command_counts_the_seconds_and_a_prompt_says_nothing() {
        let running = BlockState::Running {
            since: Instant::now(),
        };
        assert_eq!(
            status(running, at(134)).time.as_deref(),
            Some("running \u{b7} 2m 14s")
        );
        assert_eq!(status(BlockState::Prompt, at(0)), Status::default());
        assert!(!failed(running));
    }

    #[test]
    fn the_hidden_lines_are_counted_in_the_singular_too() {
        assert_eq!(hidden_label(1), "1 line hidden");
        assert_eq!(hidden_label(128), "128 lines hidden");
    }

    fn run(column: u16, text: &str) -> Run {
        Run {
            column,
            width: u16::try_from(text.chars().count()).expect("short"),
            text: text.to_owned(),
            fg: TermColor::DefaultForeground,
            bg: TermColor::DefaultBackground,
            bold: false,
            italic: false,
            underline: false,
            strikethrough: false,
            inverse: false,
            dim: false,
            wide: false,
        }
    }

    #[test]
    fn the_prompt_is_tinted_and_what_is_typed_is_not() {
        let tint = TermColor::Rgb(1, 2, 3);
        let mut line = SnapshotLine {
            runs: vec![run(0, "\u{203a} git status")],
        };
        tint_before(&mut line, 2, tint);
        assert_eq!(line.runs.len(), 2);
        assert_eq!(
            (line.runs[0].text.as_str(), line.runs[0].fg),
            ("\u{203a} ", tint)
        );
        assert_eq!(
            (
                line.runs[1].text.as_str(),
                line.runs[1].column,
                line.runs[1].fg
            ),
            ("git status", 2, TermColor::DefaultForeground)
        );
    }

    #[test]
    fn a_run_before_the_column_is_tinted_whole_and_one_after_it_is_left_alone() {
        let tint = TermColor::Rgb(1, 2, 3);
        let mut line = SnapshotLine {
            runs: vec![run(0, "\u{203a} "), run(2, "ls")],
        };
        tint_before(&mut line, 2, tint);
        assert_eq!(line.runs[0].fg, tint);
        assert_eq!(line.runs[1].fg, TermColor::DefaultForeground);
        assert_eq!(line.runs.len(), 2);
    }
}
