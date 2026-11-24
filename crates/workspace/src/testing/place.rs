//! Finding where a failure stood in what a tool printed about it, and the
//! pieces of a test's name that tools share.

use std::path::Path;

use super::model::Place;

/// Folders whose frames say nothing about the project's own code.
const FOREIGN: &[&str] = &["node_modules", "node:", "/vendor/", "\\vendor\\"];

/// The first place in `text` that a stack frame names, as `path:line:column`
/// or `path:line`, in a line such as `at fn (path:1:2)` or `at path:1:2`.
/// Frames of dependencies and of the runtime are passed over.
pub(crate) fn find(text: &str) -> Option<Place> {
    text.lines().find_map(frame)
}

/// The place one line of a stack trace names.
fn frame(line: &str) -> Option<Place> {
    let line = line.trim();
    let inner = match (line.rfind('('), line.ends_with(')')) {
        (Some(open), true) => &line[open + 1..line.len() - 1],
        _ => line.strip_prefix("at ").unwrap_or(line),
    };
    let (rest, last) = inner.rsplit_once(':')?;
    let last: u32 = last.parse().ok()?;
    // `path:line:column` or `path:line`.
    let (path, line, column) = match rest.rsplit_once(':') {
        Some((path, middle)) if middle.parse::<u32>().is_ok() => (path, middle.parse().ok()?, last),
        _ => (rest, last, 1),
    };
    let path = path.trim();
    let named = Path::new(path).extension().is_some();
    (named && !path.is_empty() && !FOREIGN.iter().any(|part| path.contains(part))).then(|| Place {
        path: path.to_owned(),
        line,
        column,
    })
}

/// `place` with its path made absolute from the folder `dir` the tool ran
/// in, since the panel resolves relative paths against the folder of the
/// window.
pub(crate) fn within(place: Place, dir: &Path) -> Place {
    let path = Path::new(&place.path);
    if path.is_relative() {
        Place {
            path: dir.join(path).to_string_lossy().into_owned(),
            ..place
        }
    } else {
        place
    }
}

/// The first paragraph of `text`, which is what a failure says before its
/// stack: the lines up to the first blank one or the first stack frame.
pub(crate) fn summary(text: &str) -> String {
    let mut lines: Vec<&str> = Vec::new();
    for line in text.lines().skip_while(|line| line.trim().is_empty()) {
        let trimmed = line.trim();
        if trimmed.is_empty() || (trimmed.starts_with("at ") && frame(trimmed).is_some()) {
            break;
        }
        lines.push(line.trim_end());
    }
    lines.join("\n")
}

/// Escapes `text` to be matched literally by the regular expressions of
/// JavaScript and the tools written in it.
pub(crate) fn escape_js(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        if "\\^$.*+?()[]{}|/".contains(ch) {
            out.push('\\');
        }
        out.push(ch);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn place(path: &str, line: u32, column: u32) -> Place {
        Place {
            path: path.to_owned(),
            line,
            column,
        }
    }

    #[test]
    fn frames_are_read_with_or_without_parentheses() {
        assert_eq!(
            find("    at Object.toBe (C:\\My Work\\src\\math.test.js:3:48)"),
            Some(place("C:\\My Work\\src\\math.test.js", 3, 48))
        );
        assert_eq!(
            find("at C:/p/src/math.test.ts:5:48"),
            Some(place("C:/p/src/math.test.ts", 5, 48))
        );
        assert_eq!(
            find("tests/math.spec.js:12"),
            Some(place("tests/math.spec.js", 12, 1))
        );
    }

    #[test]
    fn frames_of_dependencies_and_the_runtime_are_passed_over() {
        let stack = "Error: boom\n    at run (/p/node_modules/vitest/dist/run.js:10:5)\n    at new Promise (<anonymous>)\n    at Test.run (node:internal/test_runner/test:1402:25)\n    at /p/src/a.test.ts:7:3";

        assert_eq!(find(stack), Some(place("/p/src/a.test.ts", 7, 3)));
        assert_eq!(find("no frame here"), None);
        assert_eq!(find("10:20"), None);
    }

    #[test]
    fn relative_places_are_made_absolute() {
        let relative = place("src/a.ts", 1, 1);
        let moved = within(relative, Path::new("/work/app"));
        assert!(moved.path.replace('\\', "/").ends_with("work/app/src/a.ts"));
        let absolute = place("/x/a.ts", 1, 1);
        assert_eq!(within(absolute.clone(), Path::new("/work")), absolute);
    }

    #[test]
    fn a_summary_stops_at_the_stack() {
        let text = "expected 2 to be 3\n\n- Expected\n+ Received\n\n    at /p/a.ts:1:1";
        assert_eq!(summary(text), "expected 2 to be 3");
        assert_eq!(summary("one line"), "one line");
        assert_eq!(summary("a\nb\nc\n\nd"), "a\nb\nc");
    }

    #[test]
    fn regular_expression_characters_are_escaped() {
        assert_eq!(escape_js("a.b (c)+[d]"), "a\\.b \\(c\\)\\+\\[d\\]");
        assert_eq!(escape_js("plain words"), "plain words");
    }
}
