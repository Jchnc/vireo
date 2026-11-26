//! The request as the request tab edits it: a method, an address with its parameters, headers, a
//! body of one of several kinds, and the way to sign in. [`Draft::to_request`] writes it as the
//! request a `.http` file would hold, and [`Draft::from_request`] reads one back, so a request
//! can go from a file to the tab and from the tab to a file.

use crate::model::{Header, Request, media_type, parameter};
use crate::parse::parse;
use std::fmt::Write as _;

/// The boundary of the multipart bodies the tab writes.
const BOUNDARY: &str = "VireoFormBoundary";

/// A row of a table of names and values, which can be turned off without being lost.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pair {
    /// Whether it is sent.
    pub enabled: bool,
    /// The name.
    pub key: String,
    /// The value.
    pub value: String,
}

impl Pair {
    /// An enabled row.
    pub fn new(key: impl Into<String>, value: impl Into<String>) -> Self {
        Self {
            enabled: true,
            key: key.into(),
            value: value.into(),
        }
    }
}

/// What the body of a request is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum BodyKind {
    /// No body.
    #[default]
    None,
    /// JSON text.
    Json,
    /// Plain text.
    Text,
    /// XML text.
    Xml,
    /// A form of names and values, sent as `application/x-www-form-urlencoded`.
    Form,
    /// A form with parts, which may be files.
    Multipart,
    /// The bytes of a file.
    File,
}

impl BodyKind {
    /// Whether the body is text, typed in an editor.
    pub fn is_text(self) -> bool {
        matches!(self, Self::Json | Self::Text | Self::Xml)
    }

    /// Every kind, in the order the tab lists them.
    pub const ALL: [Self; 7] = [
        Self::None,
        Self::Json,
        Self::Text,
        Self::Xml,
        Self::Form,
        Self::Multipart,
        Self::File,
    ];

    /// The name the tab shows.
    pub fn label(self) -> &'static str {
        match self {
            Self::None => "None",
            Self::Json => "JSON",
            Self::Text => "Text",
            Self::Xml => "XML",
            Self::Form => "Form",
            Self::Multipart => "Multipart",
            Self::File => "File",
        }
    }

    /// The `Content-Type` the kind implies, which a header of the same name overrides.
    pub fn content_type(self) -> Option<&'static str> {
        match self {
            Self::Json => Some("application/json"),
            Self::Text => Some("text/plain"),
            Self::Xml => Some("application/xml"),
            Self::Form => Some("application/x-www-form-urlencoded"),
            Self::None | Self::Multipart | Self::File => None,
        }
    }
}

/// A part of a multipart body.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Part {
    /// Whether it is sent.
    pub enabled: bool,
    /// The name of the field.
    pub name: String,
    /// The text of the field, or the path of the file.
    pub value: String,
    /// Whether the value is the path of a file.
    pub file: bool,
}

/// How a request signs in.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum Auth {
    /// It does not.
    #[default]
    None,
    /// With a token in the `Authorization` header.
    Bearer(String),
    /// With a user and a password.
    Basic {
        /// The user.
        user: String,
        /// The password.
        password: String,
    },
    /// With a key in a header or in the query.
    ApiKey {
        /// The name of the header or parameter.
        name: String,
        /// The key.
        value: String,
        /// Whether it goes in the query instead of a header.
        in_query: bool,
    },
}

/// A request being composed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Draft {
    /// The method.
    pub method: String,
    /// The address, with the query of the enabled parameters in it.
    pub url: String,
    /// The parameters of the query, with those that are turned off.
    pub params: Vec<Pair>,
    /// The headers.
    pub headers: Vec<Pair>,
    /// What the body is.
    pub body_kind: BodyKind,
    /// The text of a JSON, text or XML body.
    pub text: String,
    /// The fields of a form.
    pub form: Vec<Pair>,
    /// The parts of a multipart form.
    pub parts: Vec<Part>,
    /// The path of the file of a file body.
    pub file: String,
    /// How it signs in.
    pub auth: Auth,
}

impl Default for Draft {
    fn default() -> Self {
        Self {
            method: "GET".to_owned(),
            url: String::new(),
            params: Vec::new(),
            headers: Vec::new(),
            body_kind: BodyKind::None,
            text: String::new(),
            form: Vec::new(),
            parts: Vec::new(),
            file: String::new(),
            auth: Auth::None,
        }
    }
}

/// The methods the picker lists.
pub const METHODS: [&str; 7] = ["GET", "POST", "PUT", "PATCH", "DELETE", "HEAD", "OPTIONS"];

impl Draft {
    /// Sets the address as typed, and takes the parameters from its query; those that were
    /// turned off stay in the list.
    pub fn set_url(&mut self, url: &str) {
        let kept: Vec<Pair> = self
            .params
            .iter()
            .filter(|pair| !pair.enabled)
            .cloned()
            .collect();
        url.clone_into(&mut self.url);
        let (_, query, _) = split_url(url);
        self.params = parse_query(query)
            .into_iter()
            .map(|(key, value)| Pair::new(key, value))
            .chain(kept)
            .collect();
    }

    /// Sets the parameters, and writes the enabled ones into the query of the address.
    pub fn set_params(&mut self, params: Vec<Pair>) {
        self.params = params;
        let (base, _, fragment) = split_url(&self.url);
        let query = self
            .params
            .iter()
            .filter(|pair| pair.enabled && !(pair.key.is_empty() && pair.value.is_empty()))
            .map(|pair| join_pair(&pair.key, &pair.value))
            .collect::<Vec<_>>()
            .join("&");
        let mut url = base.to_owned();
        if !query.is_empty() {
            url.push('?');
            url.push_str(&query);
        }
        url.push_str(fragment);
        self.url = url;
    }

    /// The request this draft sends.
    pub fn to_request(&self) -> Request {
        let mut request = Request {
            method: self.method.trim().to_ascii_uppercase(),
            url: self.url.trim().to_owned(),
            headers: self
                .headers
                .iter()
                .filter(|pair| pair.enabled && !pair.key.trim().is_empty())
                .map(|pair| Header::new(pair.key.trim(), pair.value.trim()))
                .collect(),
            ..Request::default()
        };
        self.sign(&mut request);
        self.write_body(&mut request);
        request
    }

    fn sign(&self, request: &mut Request) {
        match &self.auth {
            Auth::Bearer(token) if !token.is_empty() => {
                request.set_header("Authorization", format!("Bearer {token}"));
            }
            Auth::Basic { user, password } if !user.is_empty() || !password.is_empty() => {
                request.set_header("Authorization", format!("Basic {user}:{password}"));
            }
            Auth::ApiKey {
                name,
                value,
                in_query: true,
            } if !name.is_empty() => {
                let (base, query, fragment) = split_url(&request.url);
                let pair = join_pair(name, value);
                let query = if query.is_empty() {
                    pair
                } else {
                    format!("{query}&{pair}")
                };
                request.url = format!("{base}?{query}{fragment}");
            }
            Auth::ApiKey { name, value, .. } if !name.is_empty() => {
                request.set_header(name, value.clone());
            }
            _ => {}
        }
    }

    fn write_body(&self, request: &mut Request) {
        let implied = self.body_kind.content_type();
        match self.body_kind {
            BodyKind::None => return,
            BodyKind::Json | BodyKind::Text | BodyKind::Xml => request.body.clone_from(&self.text),
            BodyKind::Form => {
                request.body = self
                    .form
                    .iter()
                    .filter(|pair| pair.enabled && !pair.key.is_empty())
                    .map(|pair| join_pair(&pair.key, &pair.value))
                    .collect::<Vec<_>>()
                    .join("&");
            }
            BodyKind::Multipart => {
                request.body = multipart_text(&self.parts);
                if !request.has_header("content-type") {
                    request.set_header(
                        "Content-Type",
                        format!("multipart/form-data; boundary={BOUNDARY}"),
                    );
                }
            }
            BodyKind::File => {
                if self.file.trim().is_empty() {
                    return;
                }
                request.body = format!("< {}", self.file.trim());
            }
        }
        if let Some(kind) = implied
            && !request.has_header("content-type")
        {
            request.set_header("Content-Type", kind);
        }
    }

    /// The draft that sends `request`, as nearly as the tab can show it.
    pub fn from_request(request: &Request) -> Self {
        let mut draft = Self {
            method: if request.method.is_empty() {
                "GET".to_owned()
            } else {
                request.method.to_ascii_uppercase()
            },
            ..Self::default()
        };
        draft.set_url(&request.url);
        let content_type = request.header("content-type").map(str::to_owned);
        let kind = body_kind_of(request, content_type.as_deref());
        draft.body_kind = kind;
        match kind {
            BodyKind::None => {}
            BodyKind::Json | BodyKind::Text | BodyKind::Xml => draft.text.clone_from(&request.body),
            BodyKind::Form => {
                draft.form = parse_query(&request.body.replace(['\r', '\n'], ""))
                    .into_iter()
                    .map(|(key, value)| Pair::new(key, value))
                    .collect();
            }
            BodyKind::Multipart => {
                let boundary = content_type
                    .as_deref()
                    .and_then(|value| parameter(value, "boundary"))
                    .unwrap_or(BOUNDARY);
                draft.parts = parts_of(&request.body, boundary);
            }
            BodyKind::File => {
                request
                    .body
                    .trim()
                    .trim_start_matches('<')
                    .trim()
                    .clone_into(&mut draft.file);
            }
        }
        for header in &request.headers {
            if header.name.eq_ignore_ascii_case("authorization")
                && matches!(draft.auth, Auth::None)
                && let Some(auth) = auth_of(&header.value)
            {
                draft.auth = auth;
                continue;
            }
            let implied = header.name.eq_ignore_ascii_case("content-type")
                && match kind {
                    BodyKind::Multipart => media_type(&header.value) == "multipart/form-data",
                    other => other.content_type() == Some(media_type(&header.value)),
                };
            if !implied {
                draft
                    .headers
                    .push(Pair::new(header.name.clone(), header.value.clone()));
            }
        }
        draft
    }
}

/// The kind the body of `request` is.
fn body_kind_of(request: &Request, content_type: Option<&str>) -> BodyKind {
    if request.body.trim().is_empty() {
        return BodyKind::None;
    }
    let lone_reference = !request.body.trim().contains('\n')
        && request.body.trim().starts_with('<')
        && !request.body.trim().starts_with("<?")
        && request
            .body
            .trim()
            .chars()
            .nth(1)
            .is_some_and(|c| c == ' ' || c == '@');
    if lone_reference {
        return BodyKind::File;
    }
    let kind = content_type.map(|value| media_type(value).to_ascii_lowercase());
    match kind.as_deref() {
        Some("application/x-www-form-urlencoded") => BodyKind::Form,
        Some(kind) if kind.starts_with("multipart/") => BodyKind::Multipart,
        Some(kind) if kind.contains("json") => BodyKind::Json,
        Some(kind) if kind.contains("xml") => BodyKind::Xml,
        Some(_) => BodyKind::Text,
        None => {
            let first = request.body.trim_start().chars().next();
            if matches!(first, Some('{' | '[')) {
                BodyKind::Json
            } else {
                BodyKind::Text
            }
        }
    }
}

/// The sign-in an `Authorization` value stands for, if the tab has a place for it.
fn auth_of(value: &str) -> Option<Auth> {
    if let Some(token) = value.strip_prefix("Bearer ") {
        return Some(Auth::Bearer(token.trim().to_owned()));
    }
    let credentials = value.strip_prefix("Basic ")?.trim();
    let (user, password) = credentials.split_once(':')?;
    Some(Auth::Basic {
        user: user.to_owned(),
        password: password.to_owned(),
    })
}

/// The base, the query and the fragment of an address; the query keeps no `?`, the fragment
/// keeps its `#`.
fn split_url(url: &str) -> (&str, &str, &str) {
    let (before, fragment) = match url.find('#') {
        Some(at) => url.split_at(at),
        None => (url, ""),
    };
    match before.split_once('?') {
        Some((base, query)) => (base, query, fragment),
        None => (before, "", fragment),
    }
}

/// The names and values of a query, as written.
fn parse_query(query: &str) -> Vec<(String, String)> {
    query
        .split('&')
        .filter(|part| !part.is_empty())
        .map(|part| match part.split_once('=') {
            Some((key, value)) => (key.to_owned(), value.to_owned()),
            None => (part.to_owned(), String::new()),
        })
        .collect()
}

/// `key=value`, written so that it can sit in a query: what would end it early is encoded, and
/// what is already encoded, or is a `{{variable}}`, is left alone.
fn join_pair(key: &str, value: &str) -> String {
    format!("{}={}", escape(key), escape(value))
}

fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(open) = rest.find("{{") {
        escape_plain(&rest[..open], &mut out);
        if let Some(close) = rest[open..].find("}}") {
            out.push_str(&rest[open..open + close + 2]);
            rest = &rest[open + close + 2..];
        } else {
            rest = &rest[open..];
            break;
        }
    }
    escape_plain(rest, &mut out);
    out
}

fn escape_plain(text: &str, out: &mut String) {
    for byte in text.bytes() {
        match byte {
            b' ' | b'&' | b'=' | b'#' | b'"' | b'<' | b'>' | 0x00..=0x1f | 0x7f..=0xff => {
                let _ = write!(out, "%{byte:02X}");
            }
            other => out.push(char::from(other)),
        }
    }
}

/// The text of a multipart body of `parts`.
fn multipart_text(parts: &[Part]) -> String {
    let mut out = String::new();
    for part in parts
        .iter()
        .filter(|part| part.enabled && !part.name.is_empty())
    {
        let _ = write!(
            out,
            "--{BOUNDARY}\nContent-Disposition: form-data; name=\"{}\"",
            part.name
        );
        if part.file {
            let path = part.value.trim();
            let file_name = path.rsplit(['/', '\\']).next().unwrap_or(path);
            let _ = writeln!(out, "; filename=\"{file_name}\"\n\n< {path}");
        } else {
            let _ = writeln!(out, "\n\n{}", part.value);
        }
    }
    let _ = write!(out, "--{BOUNDARY}--");
    out
}

/// The parts of a multipart body written with `boundary`.
fn parts_of(body: &str, boundary: &str) -> Vec<Part> {
    let marker = format!("--{boundary}");
    let mut parts = Vec::new();
    for chunk in body.replace("\r\n", "\n").split(&marker).skip(1) {
        let chunk = chunk.trim_start_matches('\n');
        if chunk.starts_with("--") || chunk.trim().is_empty() {
            continue;
        }
        let Some((head, content)) = chunk.split_once("\n\n") else {
            continue;
        };
        let disposition = head
            .lines()
            .find(|line| line.to_ascii_lowercase().starts_with("content-disposition"))
            .unwrap_or_default();
        let field = |key: &str| {
            disposition.split(';').find_map(|piece| {
                let (name, text) = piece.split_once('=')?;
                (name.trim() == key).then(|| text.trim().trim_matches('"').to_owned())
            })
        };
        let Some(name) = field("name") else {
            continue;
        };
        let content = content.trim_end_matches('\n');
        let reference = content
            .trim()
            .strip_prefix('<')
            .map(|path| path.trim().to_owned());
        let is_file = field("filename").is_some() || reference.is_some();
        parts.push(Part {
            enabled: true,
            name,
            value: reference.unwrap_or_else(|| content.to_owned()),
            file: is_file && content.trim().starts_with('<'),
        });
    }
    parts
}

/// Reads the first request of `text`, a `.http` file or a snippet of one.
pub fn first_request(text: &str) -> Option<Request> {
    parse(text)
        .entries
        .into_iter()
        .next()
        .map(|entry| entry.request)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn draft(url: &str) -> Draft {
        let mut draft = Draft::default();
        draft.set_url(url);
        draft
    }

    #[test]
    fn the_query_of_the_address_fills_the_parameters_and_back() {
        let mut one = draft("http://x/search?q=rust&page=2#top");
        assert_eq!(one.params, [Pair::new("q", "rust"), Pair::new("page", "2")]);
        let mut params = one.params.clone();
        params[1].enabled = false;
        params.push(Pair::new("lang", "en us"));
        one.set_params(params);
        assert_eq!(one.url, "http://x/search?q=rust&lang=en%20us#top");
        // The parameter turned off is kept when the address is edited.
        one.set_url("http://x/other?q=go");
        assert_eq!(one.params[0], Pair::new("q", "go"));
        assert!(
            one.params
                .iter()
                .any(|pair| pair.key == "page" && !pair.enabled)
        );
        one.set_params(Vec::new());
        assert_eq!(one.url, "http://x/other");
    }

    #[test]
    fn variables_in_a_query_are_not_encoded() {
        let mut one = draft("http://x/a");
        one.set_params(vec![Pair::new("token", "{{token}}"), Pair::new("n", "a&b")]);
        assert_eq!(one.url, "http://x/a?token={{token}}&n=a%26b");
    }

    #[test]
    fn a_json_draft_writes_its_content_type_and_reads_back() {
        let mut one = draft("http://x/users");
        one.method = "post".to_owned();
        one.body_kind = BodyKind::Json;
        one.text = "{\"a\": 1}".to_owned();
        one.headers.push(Pair::new("X-Note", "hi"));
        one.headers.push(Pair {
            enabled: false,
            key: "X-Off".to_owned(),
            value: "no".to_owned(),
        });
        let request = one.to_request();
        assert_eq!(request.method, "POST");
        assert_eq!(request.content_type().as_deref(), Some("application/json"));
        assert_eq!(request.headers.len(), 2);
        let back = Draft::from_request(&request);
        assert_eq!(back.body_kind, BodyKind::Json);
        assert_eq!(back.text, one.text);
        assert_eq!(back.headers, [Pair::new("X-Note", "hi")]);
        assert_eq!(back.to_request(), request);
    }

    #[test]
    fn a_header_of_the_same_name_wins_over_the_kind() {
        let mut one = draft("http://x");
        one.body_kind = BodyKind::Json;
        one.text = "[]".to_owned();
        one.headers
            .push(Pair::new("content-type", "application/vnd.api+json"));
        let request = one.to_request();
        assert_eq!(
            request.content_type().as_deref(),
            Some("application/vnd.api+json")
        );
        assert_eq!(request.headers.len(), 1);
    }

    #[test]
    fn forms_are_encoded_and_read_back() {
        let mut one = draft("http://x/login");
        one.method = "POST".to_owned();
        one.body_kind = BodyKind::Form;
        one.form = vec![Pair::new("user", "ada lovelace"), Pair::new("pw", "a=b&c")];
        let request = one.to_request();
        assert_eq!(request.body, "user=ada%20lovelace&pw=a%3Db%26c");
        assert_eq!(
            request.content_type().as_deref(),
            Some("application/x-www-form-urlencoded")
        );
        let back = Draft::from_request(&request);
        assert_eq!(back.body_kind, BodyKind::Form);
        assert_eq!(back.to_request(), request);
    }

    #[test]
    fn multipart_parts_and_files_are_written_and_read_back() {
        let mut one = draft("http://x/up");
        one.method = "POST".to_owned();
        one.body_kind = BodyKind::Multipart;
        one.parts = vec![
            Part {
                enabled: true,
                name: "title".to_owned(),
                value: "a cat".to_owned(),
                file: false,
            },
            Part {
                enabled: true,
                name: "pic".to_owned(),
                value: "./img/cat.png".to_owned(),
                file: true,
            },
        ];
        let request = one.to_request();
        assert!(
            request
                .body
                .contains("filename=\"cat.png\"\n\n< ./img/cat.png\n")
        );
        let back = Draft::from_request(&request);
        assert_eq!(back.body_kind, BodyKind::Multipart);
        assert_eq!(back.parts, one.parts);
        assert_eq!(back.to_request(), request);
    }

    #[test]
    fn a_file_body_is_a_reference() {
        let mut one = draft("http://x/up");
        one.body_kind = BodyKind::File;
        one.file = "./payload.bin".to_owned();
        let request = one.to_request();
        assert_eq!(request.body, "< ./payload.bin");
        assert_eq!(Draft::from_request(&request).file, "./payload.bin");
    }

    #[test]
    fn signing_in_adds_a_header_or_a_parameter() {
        let mut one = draft("http://x/a");
        one.auth = Auth::Bearer("t0k".to_owned());
        assert_eq!(one.to_request().header("authorization"), Some("Bearer t0k"));
        assert_eq!(Draft::from_request(&one.to_request()).auth, one.auth);
        one.auth = Auth::Basic {
            user: "ada".to_owned(),
            password: "pw".to_owned(),
        };
        assert_eq!(
            one.to_request().header("authorization"),
            Some("Basic ada:pw")
        );
        assert_eq!(Draft::from_request(&one.to_request()).auth, one.auth);
        one.auth = Auth::ApiKey {
            name: "X-Key".to_owned(),
            value: "k".to_owned(),
            in_query: false,
        };
        assert_eq!(one.to_request().header("x-key"), Some("k"));
        one.auth = Auth::ApiKey {
            name: "key".to_owned(),
            value: "a b".to_owned(),
            in_query: true,
        };
        assert_eq!(one.to_request().url, "http://x/a?key=a%20b");
        let mut with_query = draft("http://x/a?x=1");
        with_query.auth = one.auth.clone();
        assert_eq!(with_query.to_request().url, "http://x/a?x=1&key=a%20b");
    }

    #[test]
    fn requests_of_a_file_open_in_the_tab() {
        let request =
            first_request("### t\nPUT http://x/1\nContent-Type: text/plain\n\nhello\n").unwrap();
        let draft = Draft::from_request(&request);
        assert_eq!(draft.method, "PUT");
        assert_eq!(draft.body_kind, BodyKind::Text);
        assert_eq!(draft.text, "hello");
        assert_eq!(first_request("# nothing"), None);
    }
}
