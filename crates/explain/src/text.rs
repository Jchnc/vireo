//! Small text helpers: web addresses and Markdown fences.

use crate::Subject;

/// Longest part of the message that goes into a search.
const SEARCH_MESSAGE_LIMIT: usize = 120;

/// A web search for what others say about `subject`: its tool, code and the start of its message.
pub(crate) fn search_url(subject: &Subject) -> String {
    let message = subject.message.lines().next().unwrap_or_default().trim();
    let message: String = message.chars().take(SEARCH_MESSAGE_LIMIT).collect();
    let query = [
        subject.source.as_deref(),
        subject.code.as_deref(),
        Some(message.as_str()),
    ]
    .into_iter()
    .flatten()
    .filter(|part| !part.is_empty())
    .collect::<Vec<_>>()
    .join(" ");
    format!("https://duckduckgo.com/?q={}", percent_encode(&query))
}

/// `text` as it may appear in the query or fragment of a web address.
pub(crate) fn percent_encode(text: &str) -> String {
    use std::fmt::Write as _;
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            out.push(char::from(byte));
        } else {
            let _ = write!(out, "%{byte:02X}");
        }
    }
    out
}

/// Whether `info`, the text after the opening backticks of a code block, only holds the markers
/// that rustdoc reads, so the block is Rust.
fn is_rustdoc_info(info: &str) -> bool {
    const MARKERS: [&str; 9] = [
        "rust",
        "compile_fail",
        "ignore",
        "should_panic",
        "no_run",
        "edition2015",
        "edition2018",
        "edition2021",
        "edition2024",
    ];
    info.split(',')
        .map(str::trim)
        .all(|part| part.is_empty() || MARKERS.contains(&part) || crate::rust::is_error_code(part))
}

/// `markdown` with the code blocks that carry no language, or only rustdoc's markers, marked as
/// Rust, so that they are highlighted.
pub(crate) fn tag_rust_fences(markdown: &str) -> String {
    let mut out = String::with_capacity(markdown.len() + 16);
    let mut inside = false;
    for line in markdown.split_inclusive('\n') {
        let trimmed = line.trim_start();
        let Some(rest) = trimmed.strip_prefix("```") else {
            out.push_str(line);
            continue;
        };
        let was_inside = inside;
        inside = !inside;
        let info = rest.trim_end();
        if was_inside || !is_rustdoc_info(info) {
            out.push_str(line);
            continue;
        }
        out.push_str(&line[..line.len() - trimmed.len()]);
        out.push_str("```rust");
        out.push_str(&rest[info.len()..]);
    }
    out
}
