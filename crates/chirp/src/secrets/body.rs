//! Finding the secrets of a body: the values that the name they are given says are secret. What
//! kind of text the body is comes from its `Content-Type`, and from what it starts with when that
//! says nothing.

use std::ops::Range;

use crate::env::looks_secret;
use crate::model::{Request, media_type, parameter};

/// The spans of `request.body` that are secret, in order and apart from each other.
pub(super) fn secrets(request: &Request) -> Vec<Range<usize>> {
    let mut found = places(request);
    found.retain(|span| !span.is_empty() && super::is_secret(&request.body[span.clone()]));
    found
}

/// The spans of `request.body` where a secret belongs, by the name they are given, whatever they
/// hold now: in order and apart from each other.
pub(super) fn places(request: &Request) -> Vec<Range<usize>> {
    let body = request.body.as_str();
    let content_type = request.header("content-type").unwrap_or_default();
    let kind = media_type(content_type).to_ascii_lowercase();
    if kind == "application/x-www-form-urlencoded" {
        form(body)
    } else if kind == "multipart/form-data" {
        multipart(body, parameter(content_type, "boundary"))
    } else if kind.contains("xml") || kind == "text/html" {
        xml(body)
    } else if kind.contains("json") || body.trim_start().starts_with(['{', '[']) {
        json(body)
    } else if body.trim_start().starts_with('<') {
        xml(body)
    } else {
        Vec::new()
    }
}

/// The index just after the string that starts at the quote `open`; `None` when it has no end.
fn string_end(text: &str, open: usize) -> Option<usize> {
    let mut escaped = false;
    for (at, byte) in text.bytes().enumerate().skip(open + 1) {
        match byte {
            _ if escaped => escaped = false,
            b'\\' => escaped = true,
            b'"' => return Some(at + 1),
            _ => {}
        }
    }
    None
}

/// The first index at or after `from` that is not white space.
fn skip_space(text: &str, from: usize) -> usize {
    text[from..]
        .find(|letter: char| !letter.is_whitespace())
        .map_or(text.len(), |at| from + at)
}

/// The members of JSON text whose name is a secret's and whose value is a string. The text is
/// not parsed, because a body that still holds `{{variables}}` is often not JSON yet.
fn json(text: &str) -> Vec<Range<usize>> {
    let mut found = Vec::new();
    let mut at = 0;
    while let Some(quote) = text[at..].find('"').map(|offset| at + offset) {
        let Some(end) = string_end(text, quote) else {
            break;
        };
        at = end;
        let colon = skip_space(text, end);
        if !text[colon..].starts_with(':') {
            continue;
        }
        let value = skip_space(text, colon + 1);
        // What is not a string (a number, an object, a list) is left, and what is inside it is
        // found by the next turns.
        if !text[value..].starts_with('"') {
            at = colon + 1;
            continue;
        }
        let Some(value_end) = string_end(text, value) else {
            break;
        };
        at = value_end;
        if looks_secret(&text[quote + 1..end - 1]) {
            found.push(value + 1..value_end - 1);
        }
    }
    found
}

/// The values of the fields of a form whose name is a secret's.
fn form(text: &str) -> Vec<Range<usize>> {
    let mut found = Vec::new();
    let mut start = 0;
    for pair in text.split('&') {
        if let Some((name, value)) = pair.split_once('=')
            && looks_secret(&decode(name))
        {
            let from = start + name.len() + 1;
            let end = from + value.trim_end().len();
            found.push(from..end);
        }
        start += pair.len() + 1;
    }
    found
}

/// `name` with its `%XX` escapes and `+` undone, as far as they are valid.
fn decode(name: &str) -> String {
    let bytes = name.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        let hex = bytes
            .get(at + 1..at + 3)
            .and_then(|pair| std::str::from_utf8(pair).ok())
            .and_then(|pair| u8::from_str_radix(pair, 16).ok());
        match (bytes[at], hex) {
            (b'%', Some(byte)) => {
                out.push(byte);
                at += 3;
            }
            (b'+', _) => {
                out.push(b' ');
                at += 1;
            }
            (byte, _) => {
                out.push(byte);
                at += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// The text parts of a multipart body whose name is a secret's. Files are never searched.
fn multipart(text: &str, boundary: Option<&str>) -> Vec<Range<usize>> {
    let first = text.lines().next().unwrap_or_default().trim_end();
    let marker = boundary.map_or_else(|| first.to_owned(), |boundary| format!("--{boundary}"));
    if marker.len() < 3 {
        return Vec::new();
    }
    let mut found = Vec::new();
    // The name of the part whose head is being read, and where its content begins.
    let mut head: Option<(Option<String>, bool)> = None;
    let mut content: Option<(usize, bool)> = None;
    let mut offset = 0;
    for line in text.split_inclusive('\n') {
        let bare = line.trim_end_matches(['\r', '\n']);
        let at = offset;
        offset += line.len();
        if bare.starts_with(&marker) {
            if let Some((from, true)) = content.take() {
                found.push(from..(at - newline_before(text, at)).max(from));
            }
            head = Some((None, false));
            continue;
        }
        if let Some((name, file)) = &mut head {
            if bare.is_empty() {
                let secret = !*file && name.as_deref().is_some_and(looks_secret);
                content = Some((offset, secret));
                head = None;
            } else if bare.to_ascii_lowercase().starts_with("content-disposition") {
                *name = quoted(bare, "name");
                *file = quoted(bare, "filename").is_some();
            }
        }
    }
    found
}

/// The width of the line break that ends the line before `at`.
fn newline_before(text: &str, at: usize) -> usize {
    let before = &text.as_bytes()[..at];
    if before.ends_with(b"\r\n") {
        2
    } else {
        usize::from(before.ends_with(b"\n"))
    }
}

/// The value of the parameter `key` of a header line, unquoted: `name` in `form-data; name="a"`.
fn quoted(line: &str, key: &str) -> Option<String> {
    line.split(';').skip(1).find_map(|piece| {
        let (name, value) = piece.split_once('=')?;
        (name.trim() == key).then(|| value.trim().trim_matches('"').to_owned())
    })
}

/// The text of the elements of an XML document whose name is a secret's and that hold only text.
fn xml(text: &str) -> Vec<Range<usize>> {
    let mut found = Vec::new();
    let mut at = 0;
    while let Some(open) = text[at..].find('<').map(|offset| at + offset) {
        let Some(close) = text[open..].find('>').map(|offset| open + offset) else {
            break;
        };
        at = close + 1;
        let tag = &text[open + 1..close];
        if tag.starts_with(['/', '?', '!']) || tag.ends_with('/') {
            continue;
        }
        let name = tag.split_whitespace().next().unwrap_or_default();
        let name = name.rsplit(':').next().unwrap_or(name);
        if !looks_secret(name) {
            continue;
        }
        let Some(end) = text[at..].find('<').map(|offset| at + offset) else {
            break;
        };
        if text[end..].starts_with("</") {
            let value = &text[at..end];
            let from = at + (value.len() - value.trim_start().len());
            found.push(from..from + value.trim().len());
        }
    }
    found
}
