//! A command and its output as text: how long it took, and what is copied.

use std::time::Duration;

/// How long a command took, in the shortest way that says it: `0.04s`, `3.1s`, `2m 14s`,
/// `1h 05m`.
pub fn duration(took: Duration) -> String {
    let millis = took.as_millis();
    if millis < 1_000 {
        let hundredths = (millis + 5) / 10;
        return match hundredths {
            0 => "<0.01s".to_owned(),
            100.. => "1.0s".to_owned(),
            _ => format!("0.{hundredths:02}s"),
        };
    }
    let tenths = (millis + 50) / 100;
    if tenths < 600 {
        return format!("{}.{}s", tenths / 10, tenths % 10);
    }
    whole_seconds(took)
}

/// How long a command has run, to the second: `3s`, `2m 14s`, `1h 05m`. Under a second it is
/// nothing yet.
pub fn running(elapsed: Duration) -> String {
    if elapsed < Duration::from_secs(1) {
        return "running".to_owned();
    }
    format!("running \u{b7} {}", whole_seconds(elapsed))
}

fn whole_seconds(took: Duration) -> String {
    let seconds = (took.as_millis() + 500) / 1_000;
    let (hours, minutes, seconds) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    match (hours, minutes) {
        (0, 0) => format!("{seconds}s"),
        (0, _) => format!("{minutes}m {seconds:02}s"),
        _ => format!("{hours}h {minutes:02}m"),
    }
}

/// `text` without the escape sequences that style or move, which a program prints when it is not
/// told that its output is not a screen.
pub fn strip_ansi(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '\u{1b}' {
            out.push(c);
            continue;
        }
        match chars.next() {
            // A control sequence ends at a byte of 0x40 to 0x7e after its parameters.
            Some('[') => {
                for next in chars.by_ref() {
                    if ('\u{40}'..='\u{7e}').contains(&next) {
                        break;
                    }
                }
            }
            // A string sequence ends at the bell or at the escape and backslash.
            Some(']' | 'P' | '^' | '_' | 'X') => {
                while let Some(next) = chars.next() {
                    if next == '\u{7}' {
                        break;
                    }
                    if next == '\u{1b}' {
                        if chars.peek() == Some(&'\\') {
                            chars.next();
                        }
                        break;
                    }
                }
            }
            // Any other escape is that and one more character.
            _ => {}
        }
    }
    out
}

/// The command with a `$ ` before it, and its output below, as in a terminal.
pub fn transcript(command: &str, output: &str) -> String {
    let command = command.trim_end();
    let output = trim_output(output);
    if output.is_empty() {
        format!("$ {command}")
    } else {
        format!("$ {command}\n{output}")
    }
}

/// [`transcript`] in a fence of Markdown, long enough that nothing in the text ends it early.
pub fn markdown(command: &str, output: &str) -> String {
    let body = transcript(&strip_ansi(command), &strip_ansi(output));
    let fence = "`".repeat(longest_run(&body, '`').max(2) + 1);
    format!("{fence}console\n{body}\n{fence}")
}

/// The output without the blank lines after it.
pub fn trim_output(output: &str) -> &str {
    output.trim_end_matches(['\n', '\r', ' ', '\t'])
}

fn longest_run(text: &str, wanted: char) -> usize {
    let mut longest = 0;
    let mut run = 0;
    for c in text.chars() {
        if c == wanted {
            run += 1;
            longest = longest.max(run);
        } else {
            run = 0;
        }
    }
    longest
}

#[cfg(test)]
mod tests {
    use super::*;

    fn millis(value: u64) -> Duration {
        Duration::from_millis(value)
    }

    #[test]
    fn durations_are_short_and_never_zero() {
        assert_eq!(duration(millis(0)), "<0.01s");
        assert_eq!(duration(millis(4)), "<0.01s");
        assert_eq!(duration(millis(5)), "0.01s");
        assert_eq!(duration(millis(40)), "0.04s");
        assert_eq!(duration(millis(994)), "0.99s");
        assert_eq!(duration(millis(999)), "1.0s");
        assert_eq!(duration(millis(3_100)), "3.1s");
        assert_eq!(duration(millis(18_240)), "18.2s");
        assert_eq!(duration(millis(59_949)), "59.9s");
    }

    #[test]
    fn a_minute_and_more_is_in_whole_seconds() {
        assert_eq!(duration(millis(59_950)), "1m 00s");
        assert_eq!(duration(millis(60_000)), "1m 00s");
        assert_eq!(duration(millis(134_000)), "2m 14s");
        assert_eq!(duration(millis(3_599_400)), "59m 59s");
        assert_eq!(duration(millis(3_600_000)), "1h 00m");
        assert_eq!(duration(millis(3_900_000)), "1h 05m");
        assert_eq!(duration(Duration::from_secs(100 * 3600 + 30)), "100h 00m");
    }

    #[test]
    fn a_running_command_shows_whole_seconds_once_a_second_has_passed() {
        assert_eq!(running(millis(400)), "running");
        assert_eq!(running(millis(1_000)), "running \u{b7} 1s");
        assert_eq!(running(millis(3_400)), "running \u{b7} 3s");
        assert_eq!(running(millis(134_000)), "running \u{b7} 2m 14s");
    }

    #[test]
    fn escape_sequences_are_removed_and_text_is_kept() {
        assert_eq!(strip_ansi("\u{1b}[1;31merror\u{1b}[0m: x"), "error: x");
        assert_eq!(strip_ansi("a\u{1b}]0;title\u{7}b"), "ab");
        assert_eq!(
            strip_ansi("\u{1b}]8;;http://x\u{1b}\\link\u{1b}]8;;\u{1b}\\"),
            "link"
        );
        assert_eq!(strip_ansi("\u{1b}[2K\u{1b}[Gdone"), "done");
        assert_eq!(strip_ansi("caf\u{e9} \u{2713}"), "caf\u{e9} \u{2713}");
        assert_eq!(strip_ansi("cut\u{1b}"), "cut");
    }

    #[test]
    fn the_transcript_is_the_command_and_its_output() {
        assert_eq!(transcript("ls -l", "a\nb\n\n"), "$ ls -l\na\nb");
        assert_eq!(transcript("true  ", ""), "$ true");
    }

    #[test]
    fn markdown_fences_the_transcript_with_three_backticks() {
        assert_eq!(
            markdown("echo hi", "hi\n"),
            "```console\n$ echo hi\nhi\n```"
        );
    }

    #[test]
    fn the_fence_is_longer_than_any_run_of_backticks_inside() {
        let text = markdown("cat notes.md", "```rust\nfn main() {}\n```\n");
        assert!(text.starts_with("````console\n"), "{text}");
        assert!(text.ends_with("\n````"), "{text}");

        let more = markdown("echo", "``````");
        assert!(more.starts_with("```````console\n"), "{more}");
        // Backticks in the command count as well.
        assert!(markdown("echo `date`", "x").starts_with("```console"));
        assert!(markdown("echo ```", "x").starts_with("````console"));
    }

    #[test]
    fn markdown_leaves_no_escape_sequences() {
        let text = markdown("ls", "\u{1b}[34mdir\u{1b}[0m\n");
        assert_eq!(text, "```console\n$ ls\ndir\n```");
    }
}
