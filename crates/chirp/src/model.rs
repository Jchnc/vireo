//! What a request is, before and after its variables are filled in.

use std::time::Duration;

use serde::{Deserialize, Serialize};

/// A request as a `.http` file or the request tab holds it: its text may still name
/// `{{variables}}` and files to send.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Request {
    /// The method, in capitals: `GET`, `POST`, ...
    pub method: String,
    /// The address, with its query.
    pub url: String,
    /// The headers in the order they are sent, one per entry.
    pub headers: Vec<Header>,
    /// The body; empty when there is none. A line `< ./file` stands for the bytes of a file,
    /// whole or as a part of a multipart body.
    pub body: String,
    /// What this request asks of the engine beyond what it sends.
    pub settings: Settings,
}

/// A header, as written.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Header {
    /// The name, as typed.
    pub name: String,
    /// The value.
    pub value: String,
}

impl Header {
    /// A header of this name and value.
    pub fn new(name: impl Into<String>, value: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            value: value.into(),
        }
    }
}

/// What a request asks of the engine, from the `# @no-redirect` and the like of a `.http`
/// file; what is not set is up to the options of the send.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// Follow redirects, or stop at the first answer.
    pub follow_redirects: Option<bool>,
    /// Send the cookies of the session, and keep those that come back.
    pub use_cookies: Option<bool>,
    /// How long the whole exchange may take.
    pub timeout: Option<Duration>,
}

impl Request {
    /// A `GET` of `url`.
    pub fn get(url: impl Into<String>) -> Self {
        Self {
            method: "GET".to_owned(),
            url: url.into(),
            ..Self::default()
        }
    }

    /// The value of the first header called `name`, whatever the case.
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|header| header.name.eq_ignore_ascii_case(name))
            .map(|header| header.value.as_str())
    }

    /// Whether a header is called `name`.
    pub fn has_header(&self, name: &str) -> bool {
        self.header(name).is_some()
    }

    /// Sets the header `name`: replaces the first of that name, or adds one.
    pub fn set_header(&mut self, name: &str, value: impl Into<String>) {
        let value = value.into();
        match self
            .headers
            .iter_mut()
            .find(|header| header.name.eq_ignore_ascii_case(name))
        {
            Some(header) => header.value = value,
            None => self.headers.push(Header::new(name, value)),
        }
    }

    /// The media type the request says its body has, without its parameters, in lower case.
    pub fn content_type(&self) -> Option<String> {
        self.header("content-type")
            .map(|value| media_type(value).to_owned())
    }
}

/// The media type of a `Content-Type` value: `text/html; charset=utf-8` gives `text/html`.
pub fn media_type(value: &str) -> &str {
    value.split(';').next().unwrap_or_default().trim()
}

/// The value of the parameter `name` of a `Content-Type` value, unquoted.
pub fn parameter<'a>(value: &'a str, name: &str) -> Option<&'a str> {
    value.split(';').skip(1).find_map(|part| {
        let (key, text) = part.split_once('=')?;
        key.trim()
            .eq_ignore_ascii_case(name)
            .then(|| text.trim().trim_matches('"'))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn headers_are_found_whatever_their_case() {
        let mut request = Request::get("http://x");
        request.set_header("Content-Type", "application/json; charset=utf-8");
        assert_eq!(
            request.header("content-type").unwrap_or(""),
            "application/json; charset=utf-8"
        );
        assert_eq!(request.content_type().as_deref(), Some("application/json"));
        request.set_header("content-TYPE", "text/plain");
        assert_eq!(request.headers.len(), 1);
        assert_eq!(request.content_type().as_deref(), Some("text/plain"));
    }

    #[test]
    fn parameters_of_a_media_type() {
        let value = "multipart/form-data; boundary=\"AaB03x\"; charset=utf-8";
        assert_eq!(parameter(value, "boundary"), Some("AaB03x"));
        assert_eq!(parameter(value, "CHARSET"), Some("utf-8"));
        assert_eq!(parameter(value, "q"), None);
        assert_eq!(media_type(value), "multipart/form-data");
    }
}
