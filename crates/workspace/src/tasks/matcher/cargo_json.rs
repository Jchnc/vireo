//! Cargo's JSON diagnostics: what `cargo --message-format=json` prints for
//! each problem the compiler and Clippy report.
//!
//! The text rustc draws leaves out much of what it knows. The JSON has the
//! level and code, every span with its label, the notes and the changes
//! the compiler suggests, so a problem here carries all of that. One line is
//! one message; only `compiler-message` lines say anything, and each is
//! complete, so nothing is held back.
//!
//! Problems that belong to dependencies are left out: they are not the
//! project's to fix.

use std::fmt::Write as _;
use std::path::{Component, Path, PathBuf};

use serde::Deserialize;

use super::{Finding, Fix, FixEdit, Related, Severity};

/// What Clippy writes before the page that documents a lint.
const VISIT: &str = "for further information visit ";

/// Places that only dependencies and the toolchain live in.
const FOREIGN: [&str; 4] = ["/rustc/", "/.cargo/registry/", "/.cargo/git/", "/rustlib/"];

/// What a lint-level note starts with, which only repeats the code.
const LEVEL_NOTES: [&str; 4] = ["`#[warn(", "`#[deny(", "`#[allow(", "`#[forbid("];

#[derive(Deserialize)]
struct Message {
    reason: String,
    #[serde(default)]
    package_id: String,
    #[serde(default)]
    manifest_path: String,
    #[serde(rename = "message")]
    diagnostic: Option<Diagnostic>,
}

#[derive(Deserialize)]
struct Diagnostic {
    message: String,
    code: Option<Code>,
    level: String,
    #[serde(default)]
    spans: Vec<Span>,
    #[serde(default)]
    children: Vec<Diagnostic>,
}

#[derive(Deserialize)]
struct Code {
    code: String,
}

#[derive(Deserialize)]
struct Span {
    file_name: String,
    line_start: u32,
    line_end: u32,
    column_start: u32,
    column_end: u32,
    #[serde(default)]
    is_primary: bool,
    #[serde(default)]
    text: Vec<SpanText>,
    label: Option<String>,
    suggested_replacement: Option<String>,
    suggestion_applicability: Option<String>,
    /// Where the macro this span's code came from was used.
    expansion: Option<Box<Expansion>>,
}

#[derive(Deserialize)]
struct SpanText {
    text: String,
    highlight_start: usize,
    highlight_end: usize,
}

#[derive(Deserialize)]
struct Expansion {
    span: Span,
}

/// Reads the lines of `cargo --message-format=json` output.
pub(crate) struct CargoJson {
    /// Where the task ran.
    root: PathBuf,
}

impl CargoJson {
    pub fn new(root: &Path) -> Self {
        Self {
            root: root.to_path_buf(),
        }
    }

    /// The problem a line of output reports, if it reports one of the
    /// project's.
    pub fn read(&self, line: &str) -> Option<Finding> {
        let line = line.trim();
        if !line.starts_with('{') {
            return None;
        }
        let message: Message = serde_json::from_str(line).ok()?;
        if message.reason != "compiler-message" || is_foreign_package(&message.package_id) {
            return None;
        }
        let diagnostic = message.diagnostic.as_ref()?;
        let severity = match diagnostic.level.as_str() {
            "error" | "error: internal compiler error" => Severity::Error,
            "warning" => Severity::Warning,
            _ => return None,
        };
        let places = Places {
            root: &self.root,
            package: Path::new(&message.manifest_path)
                .parent()
                .map(Path::to_path_buf)
                .unwrap_or_default(),
        };
        places.finding(diagnostic, severity)
    }
}

/// Whether a package comes from a registry or a repository rather than the
/// disk, in either of the forms cargo writes ids in.
fn is_foreign_package(id: &str) -> bool {
    ["registry+", "git+"].iter().any(|kind| id.contains(kind))
}

/// Where the files of one message are.
struct Places<'a> {
    /// Where the task ran.
    root: &'a Path,
    /// The folder of the package that printed the message.
    package: PathBuf,
}

impl Places<'_> {
    fn finding(&self, diagnostic: &Diagnostic, severity: Severity) -> Option<Finding> {
        let primary = diagnostic.spans.iter().find(|span| span.is_primary)?;
        let (span, path) = self.locate(primary)?;
        let code = diagnostic.code.as_ref().map(|code| code.code.clone());
        let mut message = diagnostic.message.clone();
        if let Some(label) = primary.label.as_deref().map(str::trim)
            && !label.is_empty()
            && label != message
        {
            message.push('\n');
            message.push_str(label);
        }
        let mut finding = Finding {
            path,
            line: span.line_start.max(1),
            column: span.column_start.max(1),
            end_column: (span.line_start == span.line_end).then_some(span.column_end),
            severity,
            message,
            source: match code.as_deref() {
                Some(code) if code.starts_with("clippy::") => "clippy",
                _ => "rustc",
            },
            code_url: code
                .as_deref()
                .and_then(|code| docs_url(code, &diagnostic.children)),
            code,
            related: Vec::new(),
            notes: Vec::new(),
            fixes: Vec::new(),
        };
        for other in diagnostic
            .spans
            .iter()
            .filter(|other| !std::ptr::eq(*other, primary))
        {
            let label = other.label.as_deref().map(str::trim).unwrap_or_default();
            if let (false, Some((span, path))) = (label.is_empty(), self.locate(other)) {
                finding.related.push(related(span, path, label));
            }
        }
        for child in &diagnostic.children {
            self.add_child(child, &mut finding);
        }
        // Stable, so the compiler's own order stays among equals.
        finding.fixes.sort_by_key(|fix| !fix.certain);
        Some(finding)
    }

    /// Takes what a note or help of the diagnostic says.
    fn add_child(&self, child: &Diagnostic, finding: &mut Finding) {
        if child.message.starts_with(VISIT)
            || LEVEL_NOTES
                .iter()
                .any(|level| child.message.starts_with(level))
        {
            return;
        }
        if child
            .spans
            .iter()
            .any(|span| span.suggested_replacement.is_some())
        {
            let fixes = self.fixes(child);
            if !fixes.is_empty() {
                finding.fixes.extend(fixes);
                return;
            }
        }
        let places: Vec<_> = child
            .spans
            .iter()
            .filter_map(|span| self.locate(span))
            .collect();
        if places.is_empty() {
            finding
                .notes
                .push(format!("{}: {}", child.level, child.message));
        }
        for (span, path) in places {
            let label = format!("{}: {}", child.level, child.message);
            finding.related.push(related(span, path, &label));
        }
    }

    /// The changes a help suggests, one for each of the alternatives it
    /// offers; none when it only has placeholders to fill in.
    fn fixes(&self, help: &Diagnostic) -> Vec<Fix> {
        let mut alternatives: Vec<Vec<FixEdit>> = Vec::new();
        let mut certain = false;
        for span in &help.spans {
            let (Some(text), Some(applicability)) = (
                span.suggested_replacement.as_ref(),
                span.suggestion_applicability.as_deref(),
            ) else {
                continue;
            };
            if applicability == "HasPlaceholders" || self.is_foreign(&span.file_name) {
                continue;
            }
            certain = applicability == "MachineApplicable";
            let edit = FixEdit {
                path: self.absolute(&span.file_name),
                line: span.line_start,
                column: span.column_start,
                end_line: span.line_end,
                end_column: span.column_end,
                original: original_text(span),
                text: text.clone(),
            };
            // Parts of one change do not overlap; alternatives replace the same text.
            match alternatives.last_mut() {
                Some(current) if current.iter().all(|other| !overlaps(other, &edit)) => {
                    current.push(edit);
                }
                _ => alternatives.push(vec![edit]),
            }
        }
        alternatives
            .into_iter()
            .map(|edits| Fix {
                title: fix_title(&help.message, &edits),
                certain,
                edits,
            })
            .collect()
    }

    /// The span of the project's own code that `span` stands for and the
    /// file it is in, following macros back to where they were used.
    /// `None` when the code is a dependency's.
    fn locate<'s>(&self, span: &'s Span) -> Option<(&'s Span, String)> {
        let mut span = span;
        while self.is_foreign(&span.file_name) {
            span = &span.expansion.as_deref()?.span;
        }
        Some((span, self.absolute(&span.file_name)))
    }

    /// Whether a file is not the project's: the toolchain's and the
    /// registries' sources, and any other file outside where the task ran.
    /// Members of the project are named by relative paths.
    fn is_foreign(&self, file: &str) -> bool {
        let file = file.replace('\\', "/");
        if FOREIGN.iter().any(|place| file.contains(place)) {
            return true;
        }
        is_absolute(&file)
            && !file
                .to_lowercase()
                .starts_with(&slashed(self.root).to_lowercase())
    }

    /// The path of `file` in full, for files named from the folder of the
    /// workspace, which is the package's own or one above.
    fn absolute(&self, file: &str) -> String {
        if is_absolute(file) || self.package.as_os_str().is_empty() {
            return file.to_owned();
        }
        let wanted = file.replace('\\', "/");
        let names: Vec<&str> = self
            .package
            .components()
            .filter_map(|part| match part {
                Component::Normal(name) => name.to_str(),
                _ => None,
            })
            .collect();
        // The longest tail of the package's folder that `file` starts with.
        for tail in (0..=names.len()).rev() {
            let prefix = names[names.len() - tail..].join("/");
            if tail == 0 || wanted.starts_with(&format!("{prefix}/")) {
                let mut base = self.package.clone();
                for _ in 0..tail {
                    base.pop();
                }
                return base.join(&wanted).to_string_lossy().into_owned();
            }
        }
        file.to_owned()
    }
}

fn related(span: &Span, path: String, message: &str) -> Related {
    Related {
        path,
        line: span.line_start.max(1),
        column: span.column_start.max(1),
        message: message.to_owned(),
    }
}

/// The page that documents `code`: the one Clippy names for its lints,
/// which is for the version in use, or else the standard one.
fn docs_url(code: &str, children: &[Diagnostic]) -> Option<String> {
    let named = children
        .iter()
        .find_map(|child| child.message.strip_prefix(VISIT))
        .map(str::trim)
        .filter(|url| url.starts_with("https://"));
    match named {
        Some(url) if code.starts_with("clippy::") => Some(url.to_owned()),
        _ => vireo_explain::docs_page(code),
    }
}

fn is_absolute(file: &str) -> bool {
    file.starts_with(['/', '\\']) || file.as_bytes().get(1) == Some(&b':')
}

/// `path` with `/` between names and none at the end.
fn slashed(path: &Path) -> String {
    let text = path.to_string_lossy().replace('\\', "/");
    text.trim_start_matches("//?/")
        .trim_end_matches('/')
        .to_owned()
}

/// Whether two replacements touch the same text.
fn overlaps(a: &FixEdit, b: &FixEdit) -> bool {
    let (a_start, a_end) = ((a.line, a.column), (a.end_line, a.end_column));
    let (b_start, b_end) = ((b.line, b.column), (b.end_line, b.end_column));
    a_start == b_start || (a_start < b_end && b_start < a_end)
}

/// The text a span covers, as the compiler printed it in the span's lines.
fn original_text(span: &Span) -> Option<String> {
    let lines = usize::try_from(span.line_end.checked_sub(span.line_start)?).ok()? + 1;
    if span.text.len() != lines {
        return None;
    }
    let mut out = String::new();
    for (index, line) in span.text.iter().enumerate() {
        let chars: Vec<char> = line.text.chars().collect();
        let from = if index == 0 {
            line.highlight_start.checked_sub(1)?
        } else {
            0
        };
        let to = if index + 1 == lines {
            line.highlight_end.checked_sub(1)?
        } else {
            chars.len()
        };
        if index > 0 {
            out.push('\n');
        }
        out.extend(chars.get(from..to)?);
    }
    Some(out)
}

/// What a suggestion is called: the compiler's words as a sentence, with
/// the code it puts in when that is short enough to read.
fn fix_title(help: &str, edits: &[FixEdit]) -> String {
    let mut title = help.lines().next().unwrap_or_default().trim().to_owned();
    if let Some(first) = title.chars().next() {
        title.replace_range(..first.len_utf8(), &first.to_uppercase().to_string());
    }
    if let [edit] = edits
        && !edit.text.is_empty()
        && edit.text.chars().count() <= 60
        && !edit.text.contains('\n')
        && !title.contains(&edit.text)
    {
        let _ = write!(title, ": `{}`", edit.text);
    }
    title
}

#[cfg(test)]
mod tests {
    use super::*;

    const ERRORS: &str = include_str!("../fixtures/cargo_json_errors.jsonl");
    const CLIPPY: &str = include_str!("../fixtures/cargo_json_clippy.jsonl");

    /// Where the fixtures' tasks ran.
    fn root() -> PathBuf {
        PathBuf::from("C:/work/demo")
    }

    fn read_all(output: &str) -> Vec<Finding> {
        let json = CargoJson::new(&root());
        output.lines().filter_map(|line| json.read(line)).collect()
    }

    fn find<'f>(found: &'f [Finding], code: &str) -> &'f Finding {
        found
            .iter()
            .find(|finding| finding.code.as_deref() == Some(code))
            .unwrap_or_else(|| panic!("no {code} in {found:#?}"))
    }

    #[test]
    fn what_cargo_prints_on_a_host_is_read_as_that_hosts_paths() {
        let line = r#"{"reason":"compiler-message","package_id":"path+file:///home/me/demo#0.1.0","manifest_path":"/home/me/demo/Cargo.toml","message":{"message":"unused variable: `x`","code":{"code":"unused_variables"},"level":"warning","spans":[{"file_name":"src/main.rs","line_start":2,"line_end":2,"column_start":9,"column_end":10,"is_primary":true,"text":[],"label":null,"suggested_replacement":null,"suggestion_applicability":null,"expansion":null},{"file_name":"/rustc/abc/library/core/src/lib.rs","line_start":1,"line_end":1,"column_start":1,"column_end":2,"is_primary":false,"text":[],"label":null,"suggested_replacement":null,"suggestion_applicability":null,"expansion":null}],"children":[]}}"#;
        let json = CargoJson::new(Path::new("/home/me/demo"));

        let finding = json.read(line).expect("a problem of the project");

        // The path is the host's, whatever the system of this machine writes paths like.
        assert_eq!(finding.path.replace('\\', "/"), "/home/me/demo/src/main.rs");
        assert_eq!((finding.line, finding.column), (2, 9));
    }

    #[test]
    fn an_error_has_its_code_place_and_page() {
        let found = read_all(ERRORS);

        let missing = find(&found, "E0425");
        assert_eq!(missing.severity, Severity::Error);
        assert_eq!(missing.source, "rustc");
        assert_eq!((missing.line, missing.column), (22, 20));
        assert_eq!(missing.end_column, Some(36));
        assert_eq!(
            missing.message,
            "cannot find function `missing_function` in this scope\nnot found in this scope"
        );
        assert_eq!(
            missing.code_url.as_deref(),
            Some("https://doc.rust-lang.org/error_codes/E0425.html")
        );
        assert!(
            missing
                .path
                .replace('\\', "/")
                .ends_with("demo/src/main.rs")
        );
    }

    #[test]
    fn only_the_projects_own_problems_are_found() {
        let found = read_all(ERRORS);

        let codes: Vec<_> = found
            .iter()
            .map(|finding| finding.code.as_deref().unwrap_or_default())
            .collect();
        // The summary lines have no span, the artifacts and the end of the
        // build no message, and the path dependency's warning is not ours.
        assert_eq!(codes, ["E0308", "E0425", "E0382"], "{found:#?}");
    }

    #[test]
    fn the_other_spans_of_an_error_are_places_it_points_at() {
        let found = read_all(ERRORS);

        let moved = find(&found, "E0382");
        assert_eq!((moved.line, moved.column), (11, 16));
        let places: Vec<_> = moved
            .related
            .iter()
            .map(|place| (place.line, place.column, place.message.as_str()))
            .collect();
        assert_eq!(
            places,
            [
                (10, 16, "value moved here"),
                (
                    9,
                    9,
                    "move occurs because `name` has type `std::string::String`, \
                     which does not implement the `Copy` trait"
                ),
            ]
        );
    }

    #[test]
    fn a_help_with_a_replacement_is_a_fix_with_the_text_it_replaces() {
        let found = read_all(ERRORS);

        let moved = find(&found, "E0382");
        assert_eq!(moved.fixes.len(), 1);
        let fix = &moved.fixes[0];
        assert!(fix.certain);
        assert_eq!(
            fix.title,
            "Consider cloning the value if the performance cost is acceptable: `.clone()`"
        );
        let edit = &fix.edits[0];
        assert_eq!((edit.line, edit.column), (10, 20));
        assert_eq!((edit.end_line, edit.end_column), (10, 20));
        assert_eq!(edit.text, ".clone()");
        assert_eq!(edit.original.as_deref(), Some(""));
    }

    #[test]
    fn a_span_inside_a_macro_is_where_the_macro_was_used() {
        let found = read_all(ERRORS);

        let mismatch = find(&found, "E0308");
        // The primary span is in the standard library's `vec!`.
        assert_eq!((mismatch.line, mismatch.column), (15, 22));
        assert!(
            mismatch
                .path
                .replace('\\', "/")
                .ends_with("demo/src/main.rs")
        );
        assert_eq!(mismatch.related.len(), 1);
        assert_eq!(mismatch.related[0].message, "expected due to this");
        assert_eq!(
            mismatch.notes,
            ["note: expected type `i32`\n found struct `std::vec::Vec<{integer}>`"]
        );
    }

    #[test]
    fn a_clippy_lint_has_its_page_and_a_fix_the_tool_is_sure_of() {
        let found = read_all(CLIPPY);

        let empty = find(&found, "clippy::len_zero");
        assert_eq!(empty.source, "clippy");
        assert_eq!(empty.severity, Severity::Warning);
        assert_eq!(
            empty.code_url.as_deref(),
            Some("https://rust-lang.github.io/rust-clippy/rust-1.99.0/index.html#len_zero")
        );
        // The page and the level of the lint are not notes.
        assert_eq!(empty.notes, Vec::<String>::new());
        let fix = &empty.fixes[0];
        assert!(fix.certain);
        assert_eq!(fix.edits[0].text, "items.is_empty()");
        assert_eq!(fix.edits[0].original.as_deref(), Some("items.len() == 0"));
    }

    #[test]
    fn a_suggestion_the_tool_doubts_is_a_fix_that_is_not_certain() {
        let found = read_all(CLIPPY);

        let slice = find(&found, "clippy::ptr_arg");
        assert_eq!(slice.fixes.len(), 1);
        assert!(!slice.fixes[0].certain);
        assert_eq!(slice.fixes[0].edits[0].text, "&[String]");
        assert_eq!(
            slice.fixes[0].edits[0].original.as_deref(),
            Some("&Vec<String>")
        );
    }

    #[test]
    fn a_compiler_lint_has_a_fix_but_no_page() {
        let found = read_all(CLIPPY);

        let unused = find(&found, "unused_variables");
        assert_eq!(unused.source, "rustc");
        assert_eq!(unused.code_url, None);
        assert_eq!(unused.fixes[0].edits[0].text, "_unused_value");
    }

    #[test]
    fn registry_packages_are_not_the_projects_to_fix() {
        let line = ERRORS
            .lines()
            .find(|line| line.contains("E0425"))
            .expect("a line");
        let foreign = line.replace(
            "path+file:///C:/work/demo#0.1.0",
            "registry+https://x#serde@1.0.0",
        );

        assert!(CargoJson::new(&root()).read(line).is_some());
        assert_eq!(CargoJson::new(&root()).read(&foreign), None);
        // The old form of the id.
        let old = line.replace(
            "path+file:///C:/work/demo#0.1.0",
            "serde 1.0.0 (registry+https://x)",
        );
        assert_eq!(CargoJson::new(&root()).read(&old), None);
    }

    #[test]
    fn lines_that_are_not_diagnostics_say_nothing() {
        let json = CargoJson::new(&root());

        assert_eq!(json.read(""), None);
        assert_eq!(json.read("running 3 tests"), None);
        assert_eq!(
            json.read(r#"{"reason":"build-finished","success":false}"#),
            None
        );
        assert_eq!(json.read(r#"{"reason":"compiler-message"}"#), None);
        assert_eq!(json.read("{not json"), None);
    }

    #[test]
    fn files_are_named_from_the_workspace_and_found_from_the_package() {
        let places = Places {
            root: Path::new("/w"),
            package: PathBuf::from("/w/crates/foo"),
        };

        assert_eq!(
            places
                .absolute("crates\\foo\\src\\lib.rs")
                .replace('\\', "/"),
            "/w/crates/foo/src/lib.rs"
        );
        let root_package = Places {
            root: Path::new("/w"),
            package: PathBuf::from("/w"),
        };
        assert_eq!(
            root_package.absolute("src/main.rs").replace('\\', "/"),
            "/w/src/main.rs"
        );
    }

    #[test]
    fn several_replacements_of_one_help_are_one_change_unless_they_overlap() {
        let edit = |line, column, end_column| FixEdit {
            path: "a.rs".to_owned(),
            line,
            column,
            end_line: line,
            end_column,
            original: None,
            text: String::new(),
        };

        assert!(!overlaps(&edit(1, 1, 3), &edit(1, 5, 8)));
        assert!(overlaps(&edit(1, 1, 6), &edit(1, 5, 8)));
        // Two insertions at one place are two choices, not two parts.
        assert!(overlaps(&edit(1, 4, 4), &edit(1, 4, 4)));
    }

    #[test]
    fn the_text_of_a_multi_line_span_is_read_from_its_lines() {
        let span = |text: &str| -> Span {
            serde_json::from_str(&format!(
                r#"{{"file_name":"a.rs","line_start":1,"line_end":3,"column_start":5,
                "column_end":3,"text":{text}}}"#
            ))
            .expect("a span")
        };
        let lines = r#"[
            {"text":"let x = foo(","highlight_start":9,"highlight_end":13},
            {"text":"    1,","highlight_start":1,"highlight_end":7},
            {"text":"  );","highlight_start":1,"highlight_end":3}]"#;

        assert_eq!(
            original_text(&span(lines)).as_deref(),
            Some("foo(\n    1,\n  ")
        );
        assert_eq!(original_text(&span("[]")), None);
    }
}
