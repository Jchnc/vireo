//! What the Rust toolchain explains: compiler errors and Clippy lints.

use crate::text::tag_rust_fences;
use crate::tool::{Failure, Tool};
use crate::{Env, Explanation, Origin, Output, Provider, Subject};

/// Whether `code` is one of the compiler's error codes: `E` and four digits.
pub(crate) fn is_error_code(code: &str) -> bool {
    code.strip_prefix('E')
        .is_some_and(|digits| digits.len() == 4 && digits.bytes().all(|b| b.is_ascii_digit()))
}

/// The page that documents a compiler error code or a Clippy lint written as `clippy::name`;
/// `None` for any other code, such as the name of a compiler lint, whose page depends on its
/// level.
#[must_use]
pub fn docs_page(code: &str) -> Option<String> {
    if is_error_code(code) {
        Some(error_page(code))
    } else {
        code.strip_prefix("clippy::").map(lint_page)
    }
}

fn error_page(code: &str) -> String {
    format!("https://doc.rust-lang.org/error_codes/{code}.html")
}

fn lint_page(lint: &str) -> String {
    format!("https://rust-lang.github.io/rust-clippy/master/index.html#{lint}")
}

/// The explanations the compiler prints with `rustc --explain`.
#[derive(Debug, Clone, Copy)]
pub struct RustcErrors;

impl Provider for RustcErrors {
    fn explain(&self, subject: &Subject, env: Env<'_>) -> Option<Explanation> {
        let code = subject.code.as_deref().filter(|code| is_error_code(code))?;
        let tool = Tool {
            scope: "rustc",
            program: "rustc",
            args: &["--explain", code],
            name: "rustc",
            unknown: |output: &Output| output.stderr.contains("not a valid error code"),
        };
        let page = subject.docs_url.clone().unwrap_or_else(|| error_page(code));
        Some(answer(subject, env, &tool, code, page))
    }
}

/// The name of the Clippy lint that `subject` reports, without its `clippy::` prefix.
fn lint_name(subject: &Subject) -> Option<&str> {
    let code = subject.code.as_deref()?;
    let name = match code.strip_prefix("clippy::") {
        Some(name) => name,
        None if subject
            .source
            .as_deref()
            .is_some_and(|source| source.eq_ignore_ascii_case("clippy")) =>
        {
            code
        }
        None => return None,
    };
    (!name.is_empty() && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_'))
        .then_some(name)
}

/// The documentation of the lints, which `cargo clippy --explain` prints.
#[derive(Debug, Clone, Copy)]
pub struct ClippyLints;

impl Provider for ClippyLints {
    fn explain(&self, subject: &Subject, env: Env<'_>) -> Option<Explanation> {
        let lint = lint_name(subject)?;
        let tool = Tool {
            scope: "clippy",
            program: "cargo",
            args: &["clippy", "--explain", lint],
            name: "cargo clippy",
            // It reports a lint it does not have in its text, and succeeds.
            unknown: |output: &Output| output.stdout.trim_start().starts_with("unknown lint"),
        };
        let page = subject.docs_url.clone().unwrap_or_else(|| lint_page(lint));
        Some(answer(subject, env, &tool, lint, page))
    }
}

/// What `tool` prints for `key`, or why it does not, with `page` as the documentation.
fn answer(
    subject: &Subject,
    env: Env<'_>,
    tool: &Tool<'_>,
    key: &str,
    page: String,
) -> Explanation {
    match tool.read(env, key) {
        Ok(text) => Explanation::new(
            subject,
            Origin::Tool(tool.command()),
            tag_rust_fences(&text),
            Some(page),
        ),
        // The page of a code that is not one would not exist either.
        Err(failure @ Failure::Unknown) => Explanation::new(
            subject,
            Origin::Nothing,
            tool.note(&failure, key),
            subject.docs_url.clone(),
        ),
        Err(failure) => {
            Explanation::new(subject, Origin::Page, tool.note(&failure, key), Some(page))
        }
    }
}
