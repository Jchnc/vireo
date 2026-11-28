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

/// The path a `file:` URL names, or the text itself when it is not one.
/// Runtimes that load modules by URL print them in their stacks and reports,
/// with the characters a URL cannot hold written as `%20`.
pub(crate) fn from_url(text: &str) -> String {
    let Some(rest) = text.strip_prefix("file://") else {
        return text.to_owned();
    };
    // `/C:/work` on Windows is `C:/work`.
    let path = match rest.as_bytes() {
        [b'/', drive, b':', ..] if drive.is_ascii_alphabetic() => &rest[1..],
        _ => rest,
    };
    unescape(path)
}

/// `text` with each `%20` and alike turned into the character it stands for.
fn unescape(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        let hex = |byte: u8| char::from(byte).to_digit(16);
        if bytes[at] == b'%'
            && let (Some(high), Some(low)) = (
                bytes.get(at + 1).copied().and_then(hex),
                bytes.get(at + 2).copied().and_then(hex),
            )
        {
            out.push(u8::try_from(high * 16 + low).unwrap_or(b'%'));
            at += 3;
        } else {
            out.push(bytes[at]);
            at += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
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
    let path = from_url(path.trim());
    let path = path.as_str();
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
        // Tools write `./spec/a_spec.rb`; the folder of the project is not
        // followed by a `.`.
        let path = path.strip_prefix(".").unwrap_or(path);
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
    fn a_file_url_is_a_path_with_its_escapes_undone() {
        assert_eq!(
            from_url("file:///C:/Users/Ada%20C/proj%C3%A9/a.ts"),
            "C:/Users/Ada C/projé/a.ts"
        );
        assert_eq!(from_url("file:///home/me/a.ts"), "/home/me/a.ts");
        assert_eq!(from_url("src/100%.ts"), "src/100%.ts");
        assert_eq!(from_url("file:///a/%zz"), "/a/%zz");
        assert_eq!(
            find("    at file:///C:/My%20Work/math_test.ts:10:10"),
            Some(place("C:/My Work/math_test.ts", 10, 10))
        );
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
        let dotted = within(place("./spec/a_spec.rb", 1, 1), Path::new("/work/app"));
        assert!(
            dotted
                .path
                .replace('\\', "/")
                .ends_with("work/app/spec/a_spec.rb"),
            "{dotted:?}"
        );
        assert!(!dotted.path.contains("./"), "{dotted:?}");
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
