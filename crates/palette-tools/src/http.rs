//! What an HTTP status code means.

use crate::args::after_keyword;
use crate::{Answer, Glyph, PaletteTool, Request, Rng, Usage};

pub(crate) struct Http;

/// The codes of the standards and of the usual extensions, with what each
/// says in a line.
static STATUSES: &[(u16, &str, &str)] = &[
    (
        100,
        "Continue",
        "The request so far is fine; the client should carry on.",
    ),
    (
        101,
        "Switching Protocols",
        "The server agrees to change protocol, as for a WebSocket.",
    ),
    (
        102,
        "Processing",
        "The server has the request and is still working on it.",
    ),
    (
        103,
        "Early Hints",
        "Headers to preload while the final response is prepared.",
    ),
    (200, "OK", "The request succeeded."),
    (
        201,
        "Created",
        "The request succeeded and made a new resource.",
    ),
    (202, "Accepted", "The request is taken but not yet done."),
    (
        203,
        "Non-Authoritative Information",
        "The response comes from a proxy's copy, not the origin.",
    ),
    (
        204,
        "No Content",
        "The request succeeded and there is nothing to send back.",
    ),
    (
        205,
        "Reset Content",
        "The request succeeded; the client should reset its view.",
    ),
    (
        206,
        "Partial Content",
        "Only the range of bytes that was asked for.",
    ),
    (
        207,
        "Multi-Status",
        "Several results in one body, as WebDAV gives.",
    ),
    (
        300,
        "Multiple Choices",
        "The resource has several representations to choose from.",
    ),
    (
        301,
        "Moved Permanently",
        "The resource has a new address for good.",
    ),
    (302, "Found", "The resource is at another address for now."),
    (
        303,
        "See Other",
        "Get the result from another address with GET.",
    ),
    (304, "Not Modified", "The cached copy is still good."),
    (
        307,
        "Temporary Redirect",
        "Repeat the request, same method, at another address.",
    ),
    (
        308,
        "Permanent Redirect",
        "Repeat the request, same method, at the new address for good.",
    ),
    (
        400,
        "Bad Request",
        "The server cannot read the request: bad syntax or framing.",
    ),
    (401, "Unauthorized", "The request needs valid credentials."),
    (
        402,
        "Payment Required",
        "Reserved for payment schemes; some APIs use it for quotas.",
    ),
    (
        403,
        "Forbidden",
        "The server understood and refuses; credentials do not help.",
    ),
    (404, "Not Found", "There is nothing at this address."),
    (
        405,
        "Method Not Allowed",
        "The resource does not support this method.",
    ),
    (
        406,
        "Not Acceptable",
        "No representation matches the Accept headers.",
    ),
    (
        407,
        "Proxy Authentication Required",
        "The proxy needs credentials first.",
    ),
    (
        408,
        "Request Timeout",
        "The server gave up waiting for the request.",
    ),
    (
        409,
        "Conflict",
        "The request clashes with the state of the resource.",
    ),
    (
        410,
        "Gone",
        "The resource used to be here and is gone for good.",
    ),
    (
        411,
        "Length Required",
        "The request needs a Content-Length.",
    ),
    (
        412,
        "Precondition Failed",
        "A condition in the request headers was not met.",
    ),
    (
        413,
        "Content Too Large",
        "The body is larger than the server accepts.",
    ),
    (
        414,
        "URI Too Long",
        "The address is longer than the server accepts.",
    ),
    (
        415,
        "Unsupported Media Type",
        "The server does not take this content type.",
    ),
    (
        416,
        "Range Not Satisfiable",
        "The range asked for lies outside the resource.",
    ),
    (
        417,
        "Expectation Failed",
        "The server cannot meet the Expect header.",
    ),
    (
        418,
        "I'm a teapot",
        "A joke of 1998 that stayed: the server is a teapot and will not brew coffee.",
    ),
    (
        421,
        "Misdirected Request",
        "The request was sent to a server that cannot answer it.",
    ),
    (
        422,
        "Unprocessable Content",
        "The syntax is fine, but the content cannot be processed.",
    ),
    (423, "Locked", "The resource is locked."),
    (
        424,
        "Failed Dependency",
        "The request failed because another one did.",
    ),
    (
        425,
        "Too Early",
        "The server will not risk a request that could be replayed.",
    ),
    (
        426,
        "Upgrade Required",
        "The client must switch to another protocol.",
    ),
    (
        428,
        "Precondition Required",
        "The request must be conditional.",
    ),
    (
        429,
        "Too Many Requests",
        "Rate limited: slow down and try again later.",
    ),
    (
        431,
        "Request Header Fields Too Large",
        "The headers are too big.",
    ),
    (451, "Unavailable For Legal Reasons", "Blocked by law."),
    (
        500,
        "Internal Server Error",
        "The server failed in a way it cannot name.",
    ),
    (
        501,
        "Not Implemented",
        "The server does not support the method at all.",
    ),
    (
        502,
        "Bad Gateway",
        "A gateway got a bad response from upstream.",
    ),
    (
        503,
        "Service Unavailable",
        "The server is overloaded or down for maintenance.",
    ),
    (
        504,
        "Gateway Timeout",
        "A gateway waited too long for upstream.",
    ),
    (
        505,
        "HTTP Version Not Supported",
        "The server does not speak this version of HTTP.",
    ),
    (
        506,
        "Variant Also Negotiates",
        "A misconfigured content negotiation loops.",
    ),
    (
        507,
        "Insufficient Storage",
        "The server has no room to store what the request needs.",
    ),
    (508, "Loop Detected", "The server found an infinite loop."),
    (510, "Not Extended", "The request needs further extensions."),
    (
        511,
        "Network Authentication Required",
        "The client must sign in to the network, as at a captive portal.",
    ),
    (
        520,
        "Web Server Returned an Unknown Error",
        "Cloudflare: the origin answered in a way it cannot read.",
    ),
    (
        521,
        "Web Server Is Down",
        "Cloudflare: the origin refused the connection.",
    ),
];

/// The class a code belongs to.
fn class(code: u16) -> &'static str {
    match code / 100 {
        1 => "Informational",
        2 => "Success",
        3 => "Redirection",
        4 => "Client error",
        _ => "Server error",
    }
}

fn answer((code, name, about): (u16, &str, &str)) -> Answer {
    Answer::new(
        Glyph::Info,
        format!("{} · {about}", class(code)),
        format!("{code} {name}"),
    )
}

/// The codes `text` asks about: one by number, or those whose name has every
/// word of it.
fn find(text: &str) -> Vec<(u16, &'static str, &'static str)> {
    let text = text.trim().to_ascii_lowercase();
    if let Ok(code) = text.parse::<u16>() {
        return STATUSES
            .iter()
            .copied()
            .filter(|status| status.0 == code)
            .collect();
    }
    if text.is_empty() {
        return Vec::new();
    }
    STATUSES
        .iter()
        .copied()
        .filter(|(_, name, _)| {
            let name = name.to_ascii_lowercase();
            text.split_whitespace().all(|word| name.contains(word))
        })
        .take(4)
        .collect()
}

impl PaletteTool for Http {
    fn name(&self) -> &'static str {
        "HTTP status"
    }

    fn remembers_request(&self) -> bool {
        true
    }

    fn about(&self) -> &'static str {
        "What an HTTP status code means"
    }

    fn glyph(&self) -> Glyph {
        Glyph::Info
    }

    fn usage(&self) -> &'static [Usage] {
        const USAGE: &[Usage] = &[
            Usage::new("http", "<code | phrase>", "http 404"),
            Usage::new("", "<code>", "503"),
        ];
        USAGE
    }

    fn answer(&self, request: &Request<'_>, _: &mut dyn Rng) -> Vec<Answer> {
        let text = request.text.trim();
        let found = match after_keyword(text, &["http", "status"]) {
            Some(rest) => find(rest),
            // A code alone is a code, if it is one of the codes.
            None if text.len() == 3 && text.bytes().all(|byte| byte.is_ascii_digit()) => find(text),
            None => Vec::new(),
        };
        found.into_iter().map(answer).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::ask;

    #[test]
    fn a_code_alone_is_explained() {
        let answers = ask("404");
        assert_eq!(answers.len(), 1);
        assert_eq!(answers[0].text, "404 Not Found");
        assert!(answers[0].detail.starts_with("Client error · "));
    }

    #[test]
    fn a_code_with_a_keyword_or_a_name_is_found() {
        assert_eq!(ask("http 503")[0].text, "503 Service Unavailable");
        assert_eq!(ask("status teapot")[0].text, "418 I'm a teapot");
        let many = ask("http too");
        assert!(many.len() > 1 && many.len() <= 4);
        assert!(
            many.iter()
                .all(|answer| answer.text.to_lowercase().contains("too"))
        );
        assert_eq!(ask("http not found")[0].text, "404 Not Found");
    }

    #[test]
    fn numbers_that_are_no_status_are_left_alone() {
        assert!(ask("123").is_empty());
        assert!(ask("999").is_empty());
        assert!(ask("40").is_empty());
        assert!(ask("http").is_empty());
        assert!(ask("http banana").is_empty());
    }

    #[test]
    fn the_table_is_sorted_and_has_no_code_twice() {
        assert!(STATUSES.windows(2).all(|pair| pair[0].0 < pair[1].0));
    }
}
