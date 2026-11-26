//! Problems that a language server and a task both report.
//!
//! `rust-analyzer` runs `cargo check` itself, so while it is running, what a
//! cargo task finds is mostly what it already shows. The server's problems
//! are the live ones for files that are open, so a task's problem that the
//! server reports too is left out; what only the task knows stays. Two
//! tasks that report the same problem, such as `cargo check` and
//! `cargo clippy` with a warning of the compiler, show it once as well.

pub(crate) mod notes;

use std::collections::{HashMap, HashSet};

use vireo_lsp::lsp_types::{self, Position};

use crate::problems_panel::{Level, Problem};

/// Which of `reported`, the problems tasks reported for one file, are new:
/// those that a language server does not show and that no task before them
/// reported just the same.
///
/// The server's problems are indexed once, by the code or the words that
/// make two problems the same and by where they sit, so each problem costs
/// a few lookups however many there are.
pub(crate) fn fresh(served: &[Problem], reported: &[Problem]) -> Vec<bool> {
    let served = Served::new(served);
    let mut kept: HashSet<Identity<'_>> = HashSet::with_capacity(reported.len());
    reported
        .iter()
        .map(|problem| !served.has_twin_of(problem) && kept.insert(Identity::of(problem)))
        .collect()
}

/// What makes two problems [`identical`], as a key.
#[derive(PartialEq, Eq, Hash)]
struct Identity<'a> {
    level: Level,
    range: lsp_types::Range,
    code: Option<&'a str>,
    headline: &'a str,
}

impl<'a> Identity<'a> {
    fn of(problem: &'a Problem) -> Self {
        Self {
            level: problem.level,
            range: problem.range,
            code: problem.code.as_deref(),
            headline: headline(&problem.message),
        }
    }
}

/// The spans of some problems, for asking whether any overlaps another.
#[derive(Default)]
struct Spans {
    /// Sorted by start.
    starts: Vec<Position>,
    /// The furthest end among the spans up to each one.
    reach: Vec<Position>,
}

impl Spans {
    fn new(mut spans: Vec<lsp_types::Range>) -> Self {
        spans.sort_unstable_by_key(|span| span.start);
        let mut reach: Vec<Position> = Vec::with_capacity(spans.len());
        for span in &spans {
            let end = reach.last().map_or(span.end, |last| span.end.max(*last));
            reach.push(end);
        }
        Self {
            starts: spans.iter().map(|span| span.start).collect(),
            reach,
        }
    }

    /// Whether a span touches `range`: those that start no later than it
    /// ends, and one of them ends no sooner than it starts.
    fn overlap(&self, range: &lsp_types::Range) -> bool {
        let before = self.starts.partition_point(|start| *start <= range.end);
        before > 0 && self.reach[before - 1] >= range.start
    }
}

/// The problems a language server reported for one file, by what lets
/// [`same_problem`] tell them from the others.
struct Served<'a> {
    /// Those with a code, by the lint the code names.
    by_lint: HashMap<&'a str, Spans>,
    /// Those without a code, by their words.
    uncoded: HashMap<&'a str, Spans>,
    /// All of them, by their words.
    by_headline: HashMap<&'a str, Spans>,
}

impl<'a> Served<'a> {
    fn new(served: &'a [Problem]) -> Self {
        let group = |keyed: Vec<(&'a str, lsp_types::Range)>| {
            let mut groups: HashMap<&'a str, Vec<lsp_types::Range>> = HashMap::new();
            for (key, range) in keyed {
                groups.entry(key).or_default().push(range);
            }
            groups
                .into_iter()
                .map(|(key, spans)| (key, Spans::new(spans)))
                .collect()
        };
        let coded = |problem: &'a Problem| problem.code.as_deref().map(lint_name);
        Self {
            by_lint: group(
                served
                    .iter()
                    .filter_map(|problem| Some((coded(problem)?, problem.range)))
                    .collect(),
            ),
            uncoded: group(
                served
                    .iter()
                    .filter(|problem| problem.code.is_none())
                    .map(|problem| (headline(&problem.message), problem.range))
                    .collect(),
            ),
            by_headline: group(
                served
                    .iter()
                    .map(|problem| (headline(&problem.message), problem.range))
                    .collect(),
            ),
        }
    }

    /// Whether one of the problems is `problem`, as [`same_problem`] says.
    fn has_twin_of(&self, problem: &Problem) -> bool {
        let words = headline(&problem.message);
        let overlaps =
            |spans: Option<&Spans>| spans.is_some_and(|spans| spans.overlap(&problem.range));
        match problem.code.as_deref() {
            // A coded problem is the one of that lint, or one with no code that says the same.
            Some(code) => {
                overlaps(self.by_lint.get(lint_name(code))) || overlaps(self.uncoded.get(words))
            }
            None => overlaps(self.by_headline.get(words)),
        }
    }
}

/// Puts the problems `reported` by tasks among `served`, which the language
/// server reported for the same file. One the server shows too, or that a
/// task before it reported, is not listed again; it lends what it knows,
/// the places it points at, to the one that is. The rest are added.
pub(crate) fn absorb(served: &mut Vec<Problem>, reported: Vec<Problem>) {
    let servers = served.len();
    for problem in reported {
        let twin = served[..servers]
            .iter()
            .position(|other| same_problem(&problem, other))
            .or_else(|| {
                served[servers..]
                    .iter()
                    .position(|other| identical(&problem, other))
                    .map(|at| at + servers)
            });
        match twin {
            Some(at) => lend_places(&mut served[at], problem),
            None => served.push(problem),
        }
    }
}

/// Adds to `kept` the places `lender` points at that it does not know yet.
fn lend_places(kept: &mut Problem, lender: Problem) {
    for place in lender.related {
        let known = kept.related.iter().any(|other| {
            other.position == place.position && headline(&other.message) == headline(&place.message)
        });
        if !known {
            kept.related.push(place);
        }
    }
}

/// Whether two problems say the same thing in the same place, which is
/// more than being the same problem seen by two tools.
fn identical(a: &Problem, b: &Problem) -> bool {
    a.level == b.level
        && a.range == b.range
        && a.code == b.code
        && headline(&a.message) == headline(&b.message)
}

/// Whether two problems are the same one: the same code on spans that
/// overlap, or, when a code is missing, the same words.
fn same_problem(a: &Problem, b: &Problem) -> bool {
    let overlap = a.range.start <= b.range.end && b.range.start <= a.range.end;
    match (&a.code, &b.code) {
        (Some(a), Some(b)) => overlap && lint_name(a) == lint_name(b),
        _ => overlap && headline(&a.message) == headline(&b.message),
    }
}

/// A code without the `clippy::` some servers leave out.
fn lint_name(code: &str) -> &str {
    code.strip_prefix("clippy::").unwrap_or(code)
}

fn headline(message: &str) -> &str {
    message.lines().next().unwrap_or_default().trim()
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use vireo_lsp::PositionEncoding;
    use vireo_lsp::lsp_types::{Position, Range};

    use super::*;
    use crate::problems_panel::Related;

    /// Whether `problem`, which a task reported, is one of `served`.
    fn is_served(problem: &Problem, served: &[Problem]) -> bool {
        !fresh(served, std::slice::from_ref(problem))[0]
    }

    /// What [`fresh`] answers, found by comparing each problem with every other.
    fn fresh_by_comparing(served: &[Problem], reported: &[Problem]) -> Vec<bool> {
        let mut kept: Vec<&Problem> = Vec::new();
        reported
            .iter()
            .map(|problem| {
                let new = !served.iter().any(|other| same_problem(problem, other))
                    && !kept.iter().any(|other| identical(problem, other));
                if new {
                    kept.push(problem);
                }
                new
            })
            .collect()
    }

    fn problem(code: Option<&str>, message: &str, from: (u32, u32), to: (u32, u32)) -> Problem {
        Problem {
            level: Level::Warning,
            message: message.to_owned(),
            source: None,
            code: code.map(str::to_owned),
            code_url: None,
            range: Range::new(Position::new(from.0, from.1), Position::new(to.0, to.1)),
            encoding: PositionEncoding::Utf16,
            related: Vec::new(),
        }
    }

    #[test]
    fn the_same_code_on_the_same_span_is_one_problem() {
        let task = problem(Some("E0425"), "cannot find value `x`", (4, 8), (4, 9));
        let served = [problem(Some("E0425"), "different words", (4, 8), (4, 9))];

        assert!(is_served(&task, &served));
    }

    #[test]
    fn a_task_span_that_starts_the_servers_is_the_same_problem() {
        // A task that did not know how long the span is marks its start only.
        let task = problem(
            Some("clippy::len_zero"),
            "length comparison",
            (1, 7),
            (1, 7),
        );
        let served = [problem(
            Some("clippy::len_zero"),
            "length comparison",
            (1, 7),
            (1, 23),
        )];

        assert!(is_served(&task, &served));
    }

    #[test]
    fn a_server_may_leave_the_tool_out_of_a_lint_code() {
        let task = problem(Some("clippy::ptr_arg"), "writing `&Vec`", (0, 19), (0, 31));
        let served = [problem(Some("ptr_arg"), "writing `&Vec`", (0, 19), (0, 31))];

        assert!(is_served(&task, &served));
    }

    #[test]
    fn another_code_or_another_place_is_another_problem() {
        let task = problem(
            Some("unused_variables"),
            "unused variable: `a`",
            (3, 8),
            (3, 9),
        );

        let other_code = problem(Some("unused_mut"), "unused variable: `a`", (3, 8), (3, 9));
        let other_place = problem(
            Some("unused_variables"),
            "unused variable: `b`",
            (3, 20),
            (3, 21),
        );
        let other_line = problem(
            Some("unused_variables"),
            "unused variable: `a`",
            (5, 8),
            (5, 9),
        );

        assert!(!is_served(&task, &[other_code, other_place, other_line]));
        assert!(!is_served(&task, &[]));
    }

    #[test]
    fn a_span_over_several_lines_covers_the_lines_it_runs_through() {
        let task = problem(Some("E0308"), "mismatched types", (6, 4), (6, 4));
        let served = [problem(Some("E0308"), "mismatched types", (5, 0), (9, 1))];

        assert!(is_served(&task, &served));
    }

    #[test]
    fn without_a_code_the_words_must_match() {
        let task = problem(None, "expected `;`\nhere", (2, 5), (2, 5));

        let same = problem(Some("E0001"), "expected `;`", (2, 0), (2, 9));
        let other = problem(None, "unexpected token", (2, 0), (2, 9));

        // A server that names a code the task did not know says the same.
        assert!(is_served(&task, &[same]));
        assert!(!is_served(&task, &[other]));
    }

    fn place(line: u32, message: &str) -> Related {
        Related {
            message: message.to_owned(),
            path: PathBuf::from("src/main.rs"),
            position: Position::new(line, 0),
            place: format!("src/main.rs:{}:1", line + 1),
        }
    }

    #[test]
    fn two_tasks_that_report_the_same_warning_show_it_once() {
        let check = problem(Some("unused_variables"), "unused `a`", (3, 8), (3, 9));
        let clippy = problem(Some("unused_variables"), "unused `a`", (3, 8), (3, 9));
        let other = problem(Some("unused_variables"), "unused `b`", (4, 8), (4, 9));

        let new = fresh(&[], &[check, clippy, other]);

        assert_eq!(new, [true, false, true]);
    }

    #[test]
    fn what_a_server_shows_is_not_new_and_a_different_level_is_not_a_repeat() {
        let served = [problem(Some("E0425"), "cannot find `x`", (1, 0), (1, 1))];
        let task = problem(Some("E0425"), "cannot find `x`", (1, 0), (1, 1));
        let mut error = problem(Some("dead_code"), "never used", (2, 0), (2, 4));
        let warning = problem(Some("dead_code"), "never used", (2, 0), (2, 4));
        error.level = Level::Error;

        assert_eq!(fresh(&served, &[task]), [false]);
        assert_eq!(fresh(&[], &[error, warning]), [true, true]);
    }

    #[test]
    fn a_problem_both_tools_report_is_one_with_the_places_either_knows() {
        let mut served = vec![problem(
            Some("E0382"),
            "borrow of moved",
            (10, 15),
            (10, 19),
        )];
        served[0].related.push(place(9, "value moved here"));
        let mut task = problem(Some("E0382"), "borrow of moved", (10, 15), (10, 19));
        task.related = vec![
            place(9, "value moved here"),
            place(8, "help: consider cloning"),
        ];

        absorb(&mut served, vec![task]);

        assert_eq!(served.len(), 1);
        let notes: Vec<_> = served[0]
            .related
            .iter()
            .map(|related| related.message.as_str())
            .collect();
        // What both said is said once.
        assert_eq!(notes, ["value moved here", "help: consider cloning"]);
    }

    #[test]
    fn a_problem_only_a_task_knows_is_added_and_its_repeats_join_it() {
        let mut served = vec![problem(
            Some("E0382"),
            "borrow of moved",
            (10, 15),
            (10, 19),
        )];
        let mut check = problem(Some("dead_code"), "never used", (2, 0), (2, 4));
        let mut clippy = check.clone();
        clippy.related = vec![place(1, "note: defined here")];
        check.related = Vec::new();

        absorb(&mut served, vec![check, clippy]);

        assert_eq!(served.len(), 2);
        assert_eq!(served[1].related.len(), 1);
    }

    /// A deterministic stream of numbers below `bound`.
    fn numbers(seed: u64, bound: u32) -> impl FnMut() -> u32 {
        let mut state = seed;
        move || {
            state = state
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            u32::try_from(state >> 40).unwrap_or(0) % bound
        }
    }

    /// Problems that overlap, repeat and share codes and words by chance.
    fn crowd(seed: u64, count: usize, lines: u32) -> Vec<Problem> {
        let mut next = numbers(seed, u32::MAX);
        (0..count)
            .map(|_| {
                let code = match next() % 5 {
                    0 => None,
                    1 => Some("clippy::needless_return".to_owned()),
                    2 => Some("needless_return".to_owned()),
                    n => Some(format!("E{n}")),
                };
                let line = next() % lines;
                let from = next() % 40;
                let mut one = problem(
                    code.as_deref(),
                    &format!("message {}", next() % 6),
                    (line, from),
                    (line + next() % 2, from + next() % 20),
                );
                one.level = if next().is_multiple_of(4) {
                    Level::Error
                } else {
                    Level::Warning
                };
                one
            })
            .collect()
    }

    #[test]
    fn the_index_answers_as_comparing_every_pair_does() {
        for seed in 0..40 {
            let served = crowd(seed, 30 + usize::try_from(seed).unwrap_or(0) * 3, 12);
            let reported = crowd(seed + 1_000, 60, 12);
            assert_eq!(
                fresh(&served, &reported),
                fresh_by_comparing(&served, &reported),
                "seed {seed}"
            );
        }
    }

    #[test]
    fn thousands_of_problems_in_one_file_do_not_take_a_pass_over_all_for_each() {
        let served = crowd(1, 8_000, 4_000);
        let reported = crowd(2, 8_000, 4_000);
        let started = std::time::Instant::now();
        let new = fresh(&served, &reported);
        let indexed = started.elapsed();
        let started = std::time::Instant::now();
        let by_comparing = fresh_by_comparing(&served, &reported);
        let compared = started.elapsed();
        eprintln!("8,000 and 8,000 problems: indexed {indexed:?}, compared {compared:?}");
        assert_eq!(new, by_comparing);
        assert!(indexed * 10 < compared, "{indexed:?} against {compared:?}");
    }
}
