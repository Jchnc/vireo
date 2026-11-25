//! Reading `.http` and `.rest` files: the format of `JetBrains` HTTP Client and of the REST
//! Client of VS Code.
//!
//! A file is a list of requests separated by `###` lines. A request is an optional run of
//! comments and `@name = value` variables, a request line (`POST https://host/path`), headers,
//! a blank line and a body. The directives `# @name`, `# @no-redirect`, `# @no-cookie-jar` and
//! `# @timeout` come from the comments before the request line. Response handlers (`> {% ... %}`,
//! `> file`) and response references (`<> file`) after a body are read and left out, since they
//! are for tools that run scripts.

use std::ops::Range;
use std::time::Duration;

use crate::model::{Header, Request, Settings};

/// A parsed `.http` file.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Document {
    /// The `@name = value` lines, in file order.
    pub variables: Vec<Variable>,
    /// The requests, in file order.
    pub entries: Vec<Entry>,
}

/// A variable a file declares with `@name = value`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Variable {
    /// The name, without the `@`.
    pub name: String,
    /// The value as written, which may name other variables.
    pub value: String,
    /// The line it is on, counted from 0.
    pub line: usize,
}

/// A request of a file, with where it is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    /// What follows `###` on the line that opens it.
    pub title: Option<String>,
    /// The name `# @name` gives it, which others can refer to.
    pub name: Option<String>,
    /// The request.
    pub request: Request,
    /// The line its request line is on, counted from 0.
    pub line: usize,
    /// The request line as it is written, without the space around it.
    pub source: String,
    /// The lines of the whole block: from the `###` line, or the first line of the file, to the
    /// line before the next `###`.
    pub block: Range<usize>,
}

impl Entry {
    /// What names the request across edits, which the button of its line in the editor goes by:
    /// its title, or else its request line as written.
    pub fn key(&self) -> String {
        format!("request:{}", self.title.as_deref().unwrap_or(&self.source))
    }

    /// The name to show for the request: its title, its `@name`, or its method and address.
    pub fn label(&self) -> String {
        self.title
            .clone()
            .or_else(|| self.name.clone())
            .unwrap_or_else(|| format!("{} {}", self.request.method, self.request.url))
    }
}

impl Document {
    /// The request whose block holds `line`; the nearest one above it when the line is in a
    /// block without a request, which a stray comment makes.
    pub fn entry_at(&self, line: usize) -> Option<&Entry> {
        self.entries
            .iter()
            .find(|entry| entry.block.contains(&line))
            .or_else(|| {
                self.entries
                    .iter()
                    .rev()
                    .find(|entry| entry.block.end <= line)
            })
    }

    /// The variables that are declared above `line`, which are the ones the request there sees.
    pub fn variables_above(&self, line: usize) -> impl Iterator<Item = &Variable> {
        self.variables
            .iter()
            .filter(move |variable| variable.line < line)
    }
}

/// The methods a request line may start with. Any other word in capitals is taken as a method
/// when an address follows it, which `WebDAV` and the like need.
const METHODS: &[&str] = &[
    "GET", "POST", "PUT", "PATCH", "DELETE", "HEAD", "OPTIONS", "TRACE", "CONNECT",
];

/// Reads `text` as a `.http` file. Nothing in a file is an error: what is not understood is
/// skipped, so a file being typed always shows its other requests.
pub fn parse(text: &str) -> Document {
    let lines: Vec<&str> = text.lines().collect();
    let mut document = Document::default();
    let mut start = 0;
    for index in 0..=lines.len() {
        let at_end = index == lines.len();
        if !at_end && !lines[index].starts_with("###") {
            continue;
        }
        if index > start || at_end {
            block(&lines, start..index, &mut document);
        }
        start = index;
    }
    document
}

/// Reads the lines of one block between two `###` lines.
fn block(lines: &[&str], range: Range<usize>, document: &mut Document) {
    let mut at = range.start;
    let mut title = None;
    if lines.get(at).is_some_and(|line| line.starts_with("###")) {
        let text = lines[at].trim_start_matches('#').trim();
        title = (!text.is_empty()).then(|| text.to_owned());
        at += 1;
    }
    let mut name = None;
    let mut settings = Settings::default();
    // Comments, directives and variables come before the request line.
    while at < range.end {
        let line = lines[at].trim();
        if line.is_empty() {
            at += 1;
        } else if let Some(comment) = comment_text(line) {
            directive(comment, &mut name, &mut settings);
            at += 1;
        } else if let Some(variable) = declaration(line, at) {
            document.variables.push(variable);
            at += 1;
        } else {
            break;
        }
    }
    if at >= range.end {
        return;
    }
    let line = at;
    let (method, mut url) = request_line(lines[at].trim());
    at += 1;
    // A query may go on over the lines below, each starting with `?` or `&`.
    while at < range.end {
        let next = lines[at].trim();
        if next.starts_with(['?', '&']) {
            url.push_str(next);
            at += 1;
        } else {
            break;
        }
    }
    let mut headers = Vec::new();
    while at < range.end {
        let text = lines[at];
        if text.trim().is_empty() {
            at += 1;
            break;
        }
        if comment_text(text.trim()).is_none()
            && let Some((header_name, value)) = text.split_once(':')
        {
            headers.push(Header::new(header_name.trim(), value.trim()));
        }
        at += 1;
    }
    let body = body_text(&lines[at.min(range.end)..range.end]);
    document.entries.push(Entry {
        title,
        name,
        request: Request {
            method,
            url,
            headers,
            body,
            settings,
        },
        line,
        source: lines[line].trim().to_owned(),
        block: range,
    });
}

/// The text of a comment line, `# note` or `// note`, without its marker.
fn comment_text(line: &str) -> Option<&str> {
    line.strip_prefix('#')
        .or_else(|| line.strip_prefix("//"))
        .map(str::trim)
}

/// Takes the directive a comment holds: `@name login`, `@no-redirect`, `@timeout 30s`.
fn directive(comment: &str, name: &mut Option<String>, settings: &mut Settings) {
    let Some(rest) = comment.strip_prefix('@') else {
        return;
    };
    let (key, value) = rest
        .split_once(|c: char| c.is_whitespace() || c == '=')
        .map_or((rest, ""), |(key, value)| (key, value.trim()));
    match key {
        "name" if !value.is_empty() => *name = Some(value.to_owned()),
        "no-redirect" => settings.follow_redirects = Some(false),
        "no-cookie-jar" => settings.use_cookies = Some(false),
        "timeout" => settings.timeout = duration(value),
        _ => {}
    }
}

/// A length of time such as `30`, `500ms`, `30s` or `2m`; a bare number is seconds.
fn duration(text: &str) -> Option<Duration> {
    let text = text.trim();
    let (number, unit) = text.split_at(
        text.find(|c: char| !c.is_ascii_digit() && c != '.')
            .unwrap_or(text.len()),
    );
    let number: f64 = number.parse().ok()?;
    let seconds = match unit.trim() {
        "" | "s" => number,
        "ms" => number / 1000.0,
        "m" => number * 60.0,
        _ => return None,
    };
    (seconds.is_finite() && seconds > 0.0).then(|| Duration::from_secs_f64(seconds))
}

/// A `@name = value` line.
fn declaration(line: &str, at: usize) -> Option<Variable> {
    let rest = line.strip_prefix('@')?;
    let (name, value) = rest.split_once('=')?;
    let name = name.trim();
    if name.is_empty() || name.contains(char::is_whitespace) {
        return None;
    }
    Some(Variable {
        name: name.to_owned(),
        value: value.trim().to_owned(),
        line: at,
    })
}

/// The method and address of a request line, `GET https://host HTTP/1.1`; the method is
/// `GET` when the line is only an address.
fn request_line(line: &str) -> (String, String) {
    let mut text = line;
    // The protocol version at the end is not part of the address.
    if let Some((before, version)) = text.rsplit_once(char::is_whitespace)
        && is_version(version)
    {
        text = before.trim_end();
    }
    if let Some((first, rest)) = text.split_once(char::is_whitespace) {
        let rest = rest.trim();
        let looks_like_method = METHODS.contains(&first)
            || (first.len() > 1 && first.chars().all(|c| c.is_ascii_uppercase()));
        if looks_like_method && !rest.is_empty() {
            return (first.to_owned(), rest.to_owned());
        }
    }
    ("GET".to_owned(), text.to_owned())
}

fn is_version(word: &str) -> bool {
    word.strip_prefix("HTTP/").is_some_and(|rest| {
        !rest.is_empty() && rest.chars().all(|c| c.is_ascii_digit() || c == '.')
    })
}

/// The body of the lines after the blank line that ends the headers: without the response
/// handler and the response reference that may follow it, and without trailing blank lines.
fn body_text(lines: &[&str]) -> String {
    let mut end = lines.len();
    let mut in_script = false;
    for (index, line) in lines.iter().enumerate() {
        let trimmed = line.trim_start();
        if in_script {
            in_script = !trimmed.contains("%}");
            continue;
        }
        let handler = trimmed.starts_with("> ")
            || trimmed.starts_with(">>")
            || trimmed.starts_with("<> ")
            || trimmed == ">";
        if handler {
            end = end.min(index);
            in_script = trimmed.contains("{%") && !trimmed.contains("%}");
        }
    }
    let mut body = &lines[..end];
    while body.last().is_some_and(|line| line.trim().is_empty()) {
        body = &body[..body.len() - 1];
    }
    body.join(
        "
",
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = "\
# Users
@host = https://api.test
@token=abc

### List
# @name list
GET {{host}}/users?page=1 HTTP/1.1
Authorization: Bearer {{token}}
Accept: application/json

### Create
// @no-redirect
POST {{host}}/users
Content-Type: application/json

{
  \"name\": \"Ada\"
}

> {% client.test(\"x\", () => {}); %}

###
https://example.test/plain
";

    #[test]
    fn requests_are_split_at_triple_hashes() {
        let document = parse(SAMPLE);
        assert_eq!(document.entries.len(), 3);
        assert_eq!(document.entries[0].title.as_deref(), Some("List"));
        assert_eq!(document.entries[1].title.as_deref(), Some("Create"));
        assert_eq!(document.entries[2].title, None);
    }

    #[test]
    fn a_request_has_method_url_headers_and_a_body() {
        let document = parse(SAMPLE);
        let list = &document.entries[0];
        assert_eq!(list.request.method, "GET");
        assert_eq!(list.request.url, "{{host}}/users?page=1");
        assert_eq!(list.name.as_deref(), Some("list"));
        assert_eq!(list.request.headers.len(), 2);
        assert_eq!(list.request.header("accept"), Some("application/json"));
        assert_eq!(list.request.body, "");
        let create = &document.entries[1];
        assert_eq!(create.request.method, "POST");
        assert_eq!(create.request.body, "{\n  \"name\": \"Ada\"\n}");
        assert_eq!(create.request.settings.follow_redirects, Some(false));
    }

    #[test]
    fn a_line_with_only_an_address_is_a_get() {
        let document = parse(SAMPLE);
        assert_eq!(document.entries[2].request.method, "GET");
        assert_eq!(
            document.entries[2].request.url,
            "https://example.test/plain"
        );
    }

    #[test]
    fn variables_and_lines_are_recorded() {
        let document = parse(SAMPLE);
        let names: Vec<_> = document
            .variables
            .iter()
            .map(|v| (v.name.as_str(), v.value.as_str(), v.line))
            .collect();
        assert_eq!(
            names,
            [("host", "https://api.test", 1), ("token", "abc", 2)]
        );
        assert_eq!(document.entries[0].line, 6);
        assert_eq!(document.entries[0].block, 4..10);
        assert_eq!(document.variables_above(6).count(), 2);
    }

    #[test]
    fn a_request_is_named_for_its_button_by_its_title_or_its_line() {
        let document = parse(SAMPLE);
        assert_eq!(document.entries[0].key(), "request:List");
        assert_eq!(
            document.entries[2].key(),
            "request:https://example.test/plain"
        );
        assert_eq!(
            document.entries[0].source,
            "GET {{host}}/users?page=1 HTTP/1.1"
        );
    }

    #[test]
    fn the_request_at_a_line_is_the_one_whose_block_holds_it() {
        let document = parse(SAMPLE);
        assert_eq!(
            document.entry_at(8).map(Entry::label).as_deref(),
            Some("List")
        );
        assert_eq!(
            document.entry_at(16).map(Entry::label).as_deref(),
            Some("Create")
        );
        // Above the first block's request: the file's head belongs to nothing but the block.
        assert_eq!(document.entry_at(0).map(Entry::label), None);
    }

    #[test]
    fn handlers_and_trailing_blank_lines_are_not_the_body() {
        let text = "POST http://x\n\nhello\n\n> ./check.js\n<> out.json\n";
        let document = parse(text);
        assert_eq!(document.entries[0].request.body, "hello");
    }

    #[test]
    fn queries_may_continue_on_the_next_lines() {
        let text = "GET http://x/search\n    ?q=a\n    &page=2\nAccept: */*\n";
        let document = parse(text);
        assert_eq!(
            document.entries[0].request.url,
            "http://x/search?q=a&page=2"
        );
        assert_eq!(document.entries[0].request.headers.len(), 1);
    }

    #[test]
    fn comments_among_the_headers_are_skipped() {
        let text = "GET http://x\n# not a header: really\nAccept: */*\n";
        let document = parse(text);
        assert_eq!(
            document.entries[0].request.headers,
            [Header::new("Accept", "*/*")]
        );
    }

    #[test]
    fn unusual_methods_and_files_without_requests() {
        let document = parse("PROPFIND http://x/dav\n");
        assert_eq!(document.entries[0].request.method, "PROPFIND");
        assert_eq!(parse("# nothing here\n@a = 1\n").entries, []);
        assert_eq!(parse("").entries, []);
    }

    #[test]
    fn timeouts_have_units() {
        assert_eq!(duration("30"), Some(Duration::from_secs(30)));
        assert_eq!(duration("500ms"), Some(Duration::from_millis(500)));
        assert_eq!(duration("2m"), Some(Duration::from_secs(120)));
        assert_eq!(duration("soon"), None);
        let document = parse("# @timeout 5s\n# @no-cookie-jar\nGET http://x\n");
        let settings = &document.entries[0].request.settings;
        assert_eq!(settings.timeout, Some(Duration::from_secs(5)));
        assert_eq!(settings.use_cookies, Some(false));
    }

    #[test]
    fn body_that_looks_like_a_comment_stays() {
        let text = "POST http://x\nContent-Type: text/plain\n\n# heading\ntext\n";
        assert_eq!(parse(text).entries[0].request.body, "# heading\ntext");
    }
}
