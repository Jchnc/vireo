//! Writing a request as `.http` text, which [`crate::parse`] reads back.

use crate::model::Request;
use std::fmt::Write as _;

/// The text of `request` as one block of a `.http` file: a `###` line with its `title`, the
/// directives, the request line, the headers, and the body after a blank line. It ends in a
/// line break.
pub fn request_text(title: Option<&str>, request: &Request) -> String {
    let mut out = String::new();
    out.push_str("###");
    if let Some(title) = title.map(str::trim).filter(|title| !title.is_empty()) {
        out.push(' ');
        out.push_str(&title.replace(['\r', '\n'], " "));
    }
    out.push('\n');
    if request.settings.follow_redirects == Some(false) {
        out.push_str("# @no-redirect\n");
    }
    if request.settings.use_cookies == Some(false) {
        out.push_str("# @no-cookie-jar\n");
    }
    if let Some(timeout) = request.settings.timeout {
        let _ = writeln!(out, "# @timeout {}ms", timeout.as_millis());
    }
    let method = if request.method.is_empty() {
        "GET"
    } else {
        &request.method
    };
    let _ = writeln!(out, "{method} {}", request.url.trim());
    for header in &request.headers {
        let _ = writeln!(out, "{}: {}", header.name, header.value);
    }
    if !request.body.is_empty() {
        out.push('\n');
        out.push_str(&request.body);
        out.push('\n');
    }
    out
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;
    use crate::model::Header;
    use crate::parse::parse;

    #[test]
    fn a_written_request_reads_back_the_same() {
        let mut request = Request {
            method: "POST".to_owned(),
            url: "{{host}}/users?x=1".to_owned(),
            headers: vec![
                Header::new("Content-Type", "application/json"),
                Header::new("Authorization", "Bearer {{token}}"),
            ],
            body: "{\n  \"a\": 1\n}".to_owned(),
            ..Request::default()
        };
        request.settings.follow_redirects = Some(false);
        request.settings.timeout = Some(Duration::from_millis(1500));
        let text = request_text(Some("Create user"), &request);
        assert!(text.starts_with("### Create user\n# @no-redirect\n"));
        let document = parse(&text);
        assert_eq!(document.entries.len(), 1);
        assert_eq!(document.entries[0].title.as_deref(), Some("Create user"));
        assert_eq!(document.entries[0].request, request);
    }

    #[test]
    fn a_request_without_a_body_or_title_is_short() {
        let request = Request::get("http://x/y");
        assert_eq!(request_text(None, &request), "###\nGET http://x/y\n");
        assert_eq!(
            parse(&request_text(None, &request)).entries[0].request,
            request
        );
    }
}
