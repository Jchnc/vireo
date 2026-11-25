//! Problem matchers: parsers that find the problems a task reports in the
//! lines it prints.
//!
//! A matcher is fed one line at a time, as the output streams, and says what
//! it found as soon as a problem is complete. Some tools describe a problem
//! over several lines, so a matcher may hold one back until a later line,
//! or [`ProblemMatcher::finish`], completes it.

mod cargo_json;
mod eslint;
mod gcc;
mod generic;
mod python;
mod rustc;
mod tsc;

use super::ansi;

pub(crate) use cargo_json::CargoJson;

/// Places that only dependencies and the toolchain live in.
const DEPENDENCIES: [&str; 4] = ["/rustc/", "/.cargo/registry/", "/.cargo/git/", "/rustlib/"];

/// Whether `file` is a source of a dependency or of the toolchain, which is
/// not the project's to fix.
pub(crate) fn is_dependency(file: &str) -> bool {
    let file = file.replace('\\', "/");
    DEPENDENCIES.iter().any(|place| file.contains(place))
}

/// How serious a problem is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Severity {
    Error,
    Warning,
    Info,
}

/// One problem found in a task's output.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Finding {
    /// The file as the tool printed it: absolute, or relative to the folder
    /// the tool ran in.
    pub path: String,
    /// One-based line.
    pub line: u32,
    /// One-based column, 1 when the tool gave none.
    pub column: u32,
    /// One-based column just after the marked text, when the tool tells how
    /// long it is.
    pub end_column: Option<u32>,
    pub severity: Severity,
    /// What is wrong; details may follow on further lines.
    pub message: String,
    /// The tool's name for it, such as `E0308` or `no-unused-vars`.
    pub code: Option<String>,
    /// The tool that reported it, such as `cargo`; empty when the matcher
    /// cannot tell.
    pub source: &'static str,
    /// A page that documents the code, when the tool knows one.
    pub code_url: Option<String>,
    /// Other places the problem points at.
    pub related: Vec<Related>,
    /// What the tool adds in words: `help: consider borrowing here`.
    pub notes: Vec<String>,
    /// Changes the tool suggests, the ones it trusts most first.
    pub fixes: Vec<Fix>,
}

/// Another place a problem points at, with what the tool says of it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Related {
    /// As in [`Finding::path`].
    pub path: String,
    /// One-based line.
    pub line: u32,
    /// One-based column.
    pub column: u32,
    /// What it says there, such as `value moved here`.
    pub message: String,
}

/// A change to the files that a tool suggests as the answer to a problem.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Fix {
    /// What it does, such as `Use is_empty`.
    pub title: String,
    /// Whether the tool is sure that it keeps the code meaning what it did.
    pub certain: bool,
    pub edits: Vec<FixEdit>,
}

/// One replacement of a [`Fix`]: the text from a place up to another is
/// swapped for `text`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FixEdit {
    /// As in [`Finding::path`].
    pub path: String,
    /// One-based line and column where the replaced text starts.
    pub line: u32,
    pub column: u32,
    /// One-based line and column just after the replaced text.
    pub end_line: u32,
    pub end_column: u32,
    /// What the tool saw there, to be sure the file has not changed since.
    pub original: Option<String>,
    pub text: String,
}

impl Finding {
    /// A finding at `path`:`line`:`column`, which the caller completes.
    fn at(path: &str, line: &str, column: Option<&str>) -> Self {
        Self {
            path: path.trim().to_owned(),
            line: line.parse().unwrap_or(1).max(1),
            column: column
                .and_then(|column| column.parse().ok())
                .unwrap_or(1)
                .max(1),
            end_column: None,
            severity: Severity::Error,
            message: String::new(),
            code: None,
            source: "",
            code_url: None,
            related: Vec::new(),
            notes: Vec::new(),
            fixes: Vec::new(),
        }
    }

    /// The first line of the message: what the Problems panel shows.
    #[cfg(test)]
    pub fn headline(&self) -> &str {
        self.message.lines().next().unwrap_or_default()
    }
}

/// Reads one tool's output.
trait LineMatcher {
    /// Takes the next line, without escape sequences or line break, and
    /// pushes the problems it completes.
    fn line(&mut self, line: &str, out: &mut Vec<Finding>);

    /// Pushes what the matcher still holds back; the output is over.
    fn finish(&mut self, _out: &mut Vec<Finding>) {}
}

/// Which tool's output a task prints, and so how to read it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum MatcherKind {
    /// `rustc`, `cargo` and `clippy`, with test panics.
    Rustc,
    /// Only the test panics of `Rustc`, for tasks whose compiler problems
    /// are read from cargo's JSON.
    RustcPanics,
    /// The TypeScript compiler, plain or pretty.
    Tsc,
    /// `ESLint`'s stylish and unix formats.
    Eslint,
    /// `gcc` and `clang`.
    Gcc,
    /// Python tracebacks and syntax errors.
    Python,
    /// Any `path:line:column: message` line.
    Generic,
    /// Every matcher at once, for tasks that run several tools.
    Auto,
    /// Reads nothing.
    None,
}

impl MatcherKind {
    /// The kind a task names; `cargo` is `rustc` under another name.
    pub fn from_name(name: &str) -> Option<Self> {
        Some(match name.trim().to_ascii_lowercase().as_str() {
            "rustc" | "cargo" => Self::Rustc,
            "tsc" | "typescript" => Self::Tsc,
            "eslint" | "eslint-stylish" | "eslint-unix" => Self::Eslint,
            "gcc" | "clang" => Self::Gcc,
            "python" => Self::Python,
            "generic" => Self::Generic,
            "auto" => Self::Auto,
            "none" => Self::None,
            _ => return None,
        })
    }

    /// The names a task can use, for messages.
    pub const NAMES: &'static str = "rustc, cargo, tsc, eslint, gcc, python, generic, auto, none";
}

/// Finds problems in the lines of a task's output as they arrive.
pub(crate) struct ProblemMatcher {
    /// In the order they win a problem two of them found at one place.
    engines: Vec<Box<dyn LineMatcher>>,
}

impl ProblemMatcher {
    pub fn new(kind: MatcherKind) -> Self {
        let engines: Vec<Box<dyn LineMatcher>> = match kind {
            MatcherKind::Rustc => vec![Box::new(rustc::Rustc::default())],
            MatcherKind::RustcPanics => vec![Box::new(rustc::Rustc::panics_only())],
            MatcherKind::Tsc => vec![Box::new(tsc::Tsc::default())],
            MatcherKind::Eslint => vec![Box::new(eslint::Eslint::default())],
            MatcherKind::Gcc => vec![Box::new(gcc::Gcc)],
            MatcherKind::Python => vec![Box::new(python::Python::default())],
            MatcherKind::Generic => vec![Box::new(generic::Generic)],
            MatcherKind::Auto => vec![
                Box::new(rustc::Rustc::default()),
                Box::new(tsc::Tsc::default()),
                Box::new(eslint::Eslint::default()),
                Box::new(gcc::Gcc),
                Box::new(python::Python::default()),
                Box::new(generic::Generic),
            ],
            MatcherKind::None => Vec::new(),
        };
        Self { engines }
    }

    /// Takes the next line of output, escape sequences and all, and returns
    /// the problems it completes.
    pub fn feed(&mut self, line: &str) -> Vec<Finding> {
        let line = ansi::strip(line);
        let line = line.trim_end_matches(['\r', '\n']);
        let mut out = Vec::new();
        for engine in &mut self.engines {
            engine.line(line, &mut out);
        }
        self.dedupe(out)
    }

    /// The output is over: returns what was held back.
    pub fn finish(&mut self) -> Vec<Finding> {
        let mut out = Vec::new();
        for engine in &mut self.engines {
            engine.finish(&mut out);
        }
        self.dedupe(out)
    }

    /// Of several engines that found the same place, the first one counts.
    fn dedupe(&self, mut found: Vec<Finding>) -> Vec<Finding> {
        if self.engines.len() > 1 {
            let mut seen: Vec<(String, u32, u32)> = Vec::new();
            found.retain(|finding| {
                let place = (finding.path.clone(), finding.line, finding.column);
                let new = !seen.contains(&place);
                seen.push(place);
                new
            });
        }
        found
    }
}

/// Every problem `kind` finds in `output`, line by line; for tests.
#[cfg(test)]
pub(crate) fn find_all(kind: MatcherKind, output: &str) -> Vec<Finding> {
    let mut matcher = ProblemMatcher::new(kind);
    let mut found: Vec<Finding> = output.lines().flat_map(|line| matcher.feed(line)).collect();
    found.extend(matcher.finish());
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matchers_are_found_by_their_names() {
        assert_eq!(MatcherKind::from_name("cargo"), Some(MatcherKind::Rustc));
        assert_eq!(MatcherKind::from_name(" TSC "), Some(MatcherKind::Tsc));
        assert_eq!(MatcherKind::from_name("auto"), Some(MatcherKind::Auto));
        assert_eq!(MatcherKind::from_name("none"), Some(MatcherKind::None));
        assert_eq!(MatcherKind::from_name("javac"), None);
    }

    #[test]
    fn the_sources_of_the_toolchain_and_the_registries_are_dependencies() {
        assert!(is_dependency(
            "C:\\Users\\me\\.rustup\\toolchains\\stable\\lib\\rustlib\\src\\rust\\library\\std\\src\\macros.rs"
        ));
        assert!(is_dependency(
            "/home/me/.cargo/registry/src/x/serde-1.0/lib.rs"
        ));
        assert!(!is_dependency("C:\\work\\demo\\src\\main.rs"));
    }

    #[test]
    fn the_none_matcher_reads_nothing() {
        let out = include_str!("fixtures/cargo_build_plain.txt");
        assert_eq!(find_all(MatcherKind::None, out), []);
    }

    #[test]
    fn lines_may_carry_escapes_and_line_breaks() {
        let mut matcher = ProblemMatcher::new(MatcherKind::Generic);
        let found = matcher.feed("\u{1b}[1msrc/a.c\u{1b}[0m:3:4: error: bad\r\n");
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].path, "src/a.c");
        assert_eq!(found[0].headline(), "bad");
    }

    #[test]
    fn auto_reads_every_tool() {
        let mut output = String::new();
        output.push_str(include_str!("fixtures/cargo_build_plain.txt"));
        output.push_str(include_str!("fixtures/gcc.txt"));
        output.push_str(include_str!("fixtures/tsc_plain.txt"));
        output.push_str(include_str!("fixtures/python_trace.txt"));

        let found = find_all(MatcherKind::Auto, &output);

        let sources: Vec<_> = found.iter().map(|finding| finding.source).collect();
        for tool in ["cargo", "gcc", "tsc", "python"] {
            assert!(sources.contains(&tool), "{tool} missing in {sources:?}");
        }
        assert!(!sources.contains(&""), "{found:#?}");
    }

    /// Runs a failing `cargo build` in a real terminal, reads its output
    /// the way a task session does and matches it.
    #[test]
    fn the_output_of_a_real_failed_build_is_matched_as_it_streams() {
        use std::sync::mpsc;
        use std::time::Duration;

        use vireo_terminal::{Terminal, TerminalEvent, TerminalOptions};

        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::create_dir(dir.path().join("src")).expect("mkdir");
        std::fs::write(
            dir.path().join("Cargo.toml"),
            "[package]
name = \"broken\"
version = \"0.1.0\"
edition = \"2021\"
",
        )
        .expect("write");
        std::fs::write(
            dir.path().join("src").join("main.rs"),
            "fn main() {
    let n: u32 = \"four\";
    println!(\"{n}\");
}
",
        )
        .expect("write");
        let options = TerminalOptions {
            working_dir: Some(dir.path().to_path_buf()),
            command: Some("cargo build --offline --color never".to_owned()),
            env: vec![(
                "CARGO_TARGET_DIR".to_owned(),
                dir.path().join("target").to_string_lossy().into_owned(),
            )],
            columns: 100,
            ..TerminalOptions::default()
        };
        let (sender, events) = mpsc::channel();
        let terminal = Terminal::spawn(&options, move |event| {
            let _ = sender.send(event);
        })
        .expect("a shell");
        let mut reader = terminal.output_reader();
        let mut matcher = ProblemMatcher::new(MatcherKind::Rustc);
        let mut found = Vec::new();
        let mut exited = false;
        while !exited {
            let event = events
                .recv_timeout(Duration::from_secs(180))
                .expect("the build to end");
            exited = matches!(event, TerminalEvent::Exited(_));
            let output = terminal.read_output(&mut reader, 1000, exited);
            found.extend(output.lines.iter().flat_map(|line| matcher.feed(line)));
        }
        found.extend(matcher.finish());

        assert_eq!(found.len(), 1, "{found:#?}");
        assert_eq!(found[0].code.as_deref(), Some("E0308"));
        assert_eq!(found[0].path.replace('\\', "/"), "src/main.rs");
        assert_eq!((found[0].line, found[0].column), (2, 18));
        assert_eq!(found[0].end_column, Some(24));
    }

    #[test]
    fn auto_reports_a_problem_once_when_several_matchers_know_the_line() {
        // The generic matcher reads every line of this file as well.
        let output = include_str!("fixtures/gcc.txt");

        let auto = find_all(MatcherKind::Auto, output);
        let gcc = find_all(MatcherKind::Gcc, output);

        assert_eq!(auto, gcc);
        let eslint = include_str!("fixtures/eslint_unix.txt");
        assert_eq!(
            find_all(MatcherKind::Auto, eslint),
            find_all(MatcherKind::Eslint, eslint)
        );
    }
}
