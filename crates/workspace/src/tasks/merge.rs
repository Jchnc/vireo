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
        .map(|problem| {
            served.first_twin_of(problem).is_none() && kept.insert(Identity::of(problem))
        })
        .collect()
}

/// What makes two problems say the same thing in the same place, as a key.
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

/// The spans of some problems, for asking which of them, the first in the
/// list, touches another span.
#[derive(Default)]
struct Spans {
    /// The starts of the spans, sorted.
    starts: Vec<Position>,
    /// A Fenwick tree over `starts`: the node `i` holds the spans from
    /// `i - lowbit(i)` up to `i`, the furthest end first, each with the
    /// first position in the list of the spans from it to the furthest.
    nodes: Vec<Vec<(Position, usize)>>,
}

impl Spans {
    /// The spans, each with its place in the list of problems.
    fn new(mut spans: Vec<(lsp_types::Range, usize)>) -> Self {
        spans.sort_unstable_by_key(|(span, _)| span.start);
        let mut nodes = Vec::with_capacity(spans.len() + 1);
        nodes.push(Vec::new());
        for at in 1..=spans.len() {
            let from = at - at.isolate_lowest_one();
            let mut node: Vec<(Position, usize)> = spans[from..at]
                .iter()
                .map(|(span, place)| (span.end, *place))
                .collect();
            node.sort_unstable_by_key(|(end, _)| std::cmp::Reverse(*end));
            let mut first = usize::MAX;
            for (_, place) in &mut node {
                first = first.min(*place);
                *place = first;
            }
            nodes.push(node);
        }
        Self {
            starts: spans.iter().map(|(span, _)| span.start).collect(),
            nodes,
        }
    }

    /// The first of the problems whose span touches `range`: those that
    /// start no later than it ends, and end no sooner than it starts.
    fn first_overlap(&self, range: &lsp_types::Range) -> Option<usize> {
        let mut at = self.starts.partition_point(|start| *start <= range.end);
        let mut first = None::<usize>;
        while at > 0 {
            let node = &self.nodes[at];
            let reaching = node.partition_point(|(end, _)| *end >= range.start);
            if let Some((_, place)) = reaching.checked_sub(1).map(|last| node[last]) {
                first = Some(first.map_or(place, |known| known.min(place)));
            }
            at &= at - 1;
        }
        first
    }
}

/// The problems a language server reported for one file, by what tells two
/// problems apart: the lint or the words, and then where they sit.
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
        let group = |keyed: Vec<(&'a str, (lsp_types::Range, usize))>| {
            let mut groups: HashMap<&'a str, Vec<(lsp_types::Range, usize)>> = HashMap::new();
            for (key, span) in keyed {
                groups.entry(key).or_default().push(span);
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
                    .enumerate()
                    .filter_map(|(at, problem)| Some((coded(problem)?, (problem.range, at))))
                    .collect(),
            ),
            uncoded: group(
                served
                    .iter()
                    .enumerate()
                    .filter(|(_, problem)| problem.code.is_none())
                    .map(|(at, problem)| (headline(&problem.message), (problem.range, at)))
                    .collect(),
            ),
            by_headline: group(
                served
                    .iter()
                    .enumerate()
                    .map(|(at, problem)| (headline(&problem.message), (problem.range, at)))
                    .collect(),
            ),
        }
    }

    /// The first of the problems that is `problem`: the same lint, or the same
    /// words when one has no code, on a span that overlaps.
    fn first_twin_of(&self, problem: &Problem) -> Option<usize> {
        let words = headline(&problem.message);
        let first = |spans: Option<&Spans>| spans?.first_overlap(&problem.range);
        match problem.code.as_deref() {
            // A coded problem is the one of that lint, or one with no code that says the same.
            Some(code) => {
                let lint = first(self.by_lint.get(lint_name(code)));
                let uncoded = first(self.uncoded.get(words));
                lint.into_iter().chain(uncoded).min()
            }
            None => first(self.by_headline.get(words)),
        }
    }
}

/// Puts the problems `reported` by tasks among `served`, which the language
/// server reported for the same file. One the server shows too, or that a
/// task before it reported, is not listed again; it lends what it knows,
/// the places it points at, to the first that is. The rest are added.
///
/// Like [`fresh`], it looks each problem up in an index of the server's,
/// and the problems added meanwhile in a map.
pub(crate) fn absorb(served: &mut Vec<Problem>, reported: Vec<Problem>) {
    let index = Served::new(served);
    let twins: Vec<Option<usize>> = reported
        .iter()
        .map(|problem| index.first_twin_of(problem))
        .collect();
    let mut added: HashMap<OwnedIdentity, usize> = HashMap::new();
    for (problem, twin) in reported.into_iter().zip(twins) {
        let twin = twin.or_else(|| added.get(&Identity::of(&problem).owned()).copied());
        if let Some(at) = twin {
            lend_places(&mut served[at], problem);
        } else {
            added.insert(Identity::of(&problem).owned(), served.len());
            served.push(problem);
        }
    }
}

/// [`Identity`] that owns its words, for problems that move.
type OwnedIdentity = (Level, lsp_types::Range, Option<String>, String);

impl Identity<'_> {
    fn owned(&self) -> OwnedIdentity {
        (
            self.level,
            self.range,
            self.code.map(str::to_owned),
            self.headline.to_owned(),
        )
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

    /// What [`absorb`] makes, found by comparing each problem with every other.
    fn absorb_by_comparing(served: &mut Vec<Problem>, reported: Vec<Problem>) {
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
        assert!(indexed * 4 < compared, "{indexed:?} against {compared:?}");
    }

    /// Gives every problem a place to point at, so that who lends to whom shows.
    fn with_places(mut problems: Vec<Problem>, base: u32) -> Vec<Problem> {
        for (at, problem) in problems.iter_mut().enumerate() {
            let line = base + u32::try_from(at).unwrap_or(0);
            problem.related = vec![place(line, "note")];
        }
        problems
    }

    #[test]
    fn absorbing_lends_to_the_problem_that_comparing_every_pair_finds_first() {
        for seed in 0..40 {
            let served = with_places(
                crowd(seed, 30 + usize::try_from(seed).unwrap_or(0) * 3, 12),
                0,
            );
            let reported = with_places(crowd(seed + 1_000, 60, 12), 10_000);
            let (mut indexed, mut compared) = (served.clone(), served);
            absorb(&mut indexed, reported.clone());
            absorb_by_comparing(&mut compared, reported);
            assert_eq!(indexed.len(), compared.len(), "seed {seed}");
            for (a, b) in indexed.iter().zip(&compared) {
                assert_eq!(
                    (&a.message, &a.code, a.range),
                    (&b.message, &b.code, b.range)
                );
                let places = |problem: &Problem| {
                    problem
                        .related
                        .iter()
                        .map(|related| related.position)
                        .collect::<Vec<_>>()
                };
                assert_eq!(places(a), places(b), "seed {seed}");
            }
        }
    }

    #[test]
    fn absorbing_thousands_of_problems_does_not_take_a_pass_over_all_for_each() {
        let served = crowd(1, 8_000, 4_000);
        let reported = crowd(2, 8_000, 4_000);
        let (mut indexed, mut compared) = (served.clone(), served);
        let started = std::time::Instant::now();
        absorb(&mut indexed, reported.clone());
        let fast = started.elapsed();
        let started = std::time::Instant::now();
        absorb_by_comparing(&mut compared, reported);
        let slow = started.elapsed();
        eprintln!("absorb 8,000 and 8,000 problems: indexed {fast:?}, compared {slow:?}");
        assert_eq!(indexed.len(), compared.len());
        assert!(fast * 4 < slow, "{fast:?} against {slow:?}");
    }
}
