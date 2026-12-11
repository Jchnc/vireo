//! What the window needs to know to show an answer: what kind of body it has, how big and how
//! slow it was said in words, the events of a stream, and the name to save it under.

use std::time::Duration;

use crate::engine::Head;
use crate::model::media_type;

/// A body this size or smaller is formatted for reading; a larger one is shown as it came.
pub const PRETTY_LIMIT: usize = 2 << 20;
/// A body this size or smaller is shown at all; for a larger one the window offers to save it.
pub const SHOWN_LIMIT: usize = 8 << 20;

/// What a body is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// JSON.
    Json,
    /// XML, including SVG.
    Xml,
    /// HTML.
    Html,
    /// A picture a window can draw: the `Content-Type` or the first bytes say so.
    Image,
    /// Other text.
    Text,
    /// Bytes that are not text.
    Binary,
}

/// What a body is, by its `Content-Type` and, for a body that has none or a wrong one, its first
/// bytes.
pub fn kind(content_type: Option<&str>, body: &[u8]) -> Kind {
    let declared = content_type.map(|value| media_type(value).to_ascii_lowercase());
    if image_extension(body).is_some() {
        return Kind::Image;
    }
    match declared.as_deref() {
        Some(kind) if kind.contains("json") => return Kind::Json,
        Some("text/html" | "application/xhtml+xml") => return Kind::Html,
        Some("image/svg+xml") => return Kind::Xml,
        Some(kind) if kind.contains("xml") => return Kind::Xml,
        Some(kind) if kind.starts_with("image/") => return Kind::Binary,
        _ => {}
    }
    let Some(text) = text(body) else {
        return Kind::Binary;
    };
    let start = text.trim_start();
    let first = start.chars().next();
    let declared_plain = declared.as_deref().is_none_or(|kind| {
        matches!(
            kind,
            "text/plain" | "application/octet-stream" | "binary/octet-stream"
        )
    });
    if !declared_plain {
        return Kind::Text;
    }
    match first {
        Some('{' | '[') if serde_json::from_str::<serde_json::Value>(start).is_ok() => Kind::Json,
        Some('<') if start.starts_with("<!DOCTYPE html") || start.starts_with("<html") => {
            Kind::Html
        }
        Some('<') if start.starts_with("<?xml") => Kind::Xml,
        _ => Kind::Text,
    }
}

/// The extension of the picture whose first bytes `body` has.
pub fn image_extension(body: &[u8]) -> Option<&'static str> {
    const SIGNATURES: [(&[u8], &str); 5] = [
        (b"\x89PNG\r\n\x1a\n", "png"),
        (b"\xff\xd8\xff", "jpg"),
        (b"GIF87a", "gif"),
        (b"GIF89a", "gif"),
        (b"BM", "bmp"),
    ];
    for (signature, extension) in SIGNATURES {
        if body.starts_with(signature) && (extension != "bmp" || body.len() > 26) {
            return Some(extension);
        }
    }
    (body.len() > 12 && &body[..4] == b"RIFF" && &body[8..12] == b"WEBP").then_some("webp")
}

/// The body as text, or `None` when it is bytes: it holds a NUL, or most of it is not UTF-8.
/// A byte order mark is dropped, and what is not UTF-8 shows as the replacement character.
pub fn text(body: &[u8]) -> Option<String> {
    let head = &body[..body.len().min(8192)];
    if head.contains(&0) {
        return None;
    }
    let body = body.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(body);
    let text = String::from_utf8_lossy(body);
    let (total, bad) = text
        .chars()
        .take(8192)
        .fold((0_usize, 0_usize), |(total, bad), ch| {
            (total + 1, bad + usize::from(ch == '\u{FFFD}'))
        });
    // A few stray bytes are text in another encoding; a body full of them is bytes.
    (bad <= 8 || bad * 20 <= total).then(|| text.into_owned())
}

/// A count of bytes in words: `830 B`, `1.2 KB`, `4.0 MB`.
#[expect(clippy::cast_precision_loss, reason = "a size shown to one decimal")]
pub fn size(bytes: u64) -> String {
    const UNITS: [&str; 4] = ["B", "KB", "MB", "GB"];
    if bytes < 1024 {
        return format!("{bytes} B");
    }
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit + 1 < UNITS.len() {
        value /= 1024.0;
        unit += 1;
    }
    format!("{value:.1} {}", UNITS[unit])
}

/// A length of time in words: `85 ms`, `1.42 s`, `2 m 5 s`.
pub fn duration(time: Duration) -> String {
    let ms = time.as_millis();
    if ms < 1000 {
        format!("{ms} ms")
    } else if ms < 60_000 {
        format!("{:.2} s", time.as_secs_f64())
    } else {
        format!("{} m {} s", time.as_secs() / 60, time.as_secs() % 60)
    }
}

/// How an answer went, by the hundred its status is in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    /// 1xx.
    Informational,
    /// 2xx.
    Success,
    /// 3xx.
    Redirect,
    /// 4xx.
    ClientError,
    /// 5xx and what is beyond.
    ServerError,
}

impl Outcome {
    /// The outcome of `status`.
    pub fn of(status: u16) -> Self {
        match status {
            0..=199 => Self::Informational,
            200..=299 => Self::Success,
            300..=399 => Self::Redirect,
            400..=499 => Self::ClientError,
            _ => Self::ServerError,
        }
    }
}

/// An event of a stream of server-sent events.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Event {
    /// Its type; `message` when the server named none.
    pub name: String,
    /// Its data, the lines joined by line breaks.
    pub data: String,
    /// Its id, when it has one.
    pub id: Option<String>,
}

/// The longest line of a stream that is kept: a longer one is dropped, as it is no event but a
/// body that never breaks its lines, which would be read again from its start with each piece.
const LINE_LIMIT: usize = 1 << 20;

/// Reads server-sent events from the pieces of a body as they arrive.
#[derive(Debug, Default)]
pub struct EventParser {
    pending: Vec<u8>,
    /// How much of `pending` was looked through for the end of a line, so that a piece is not
    /// searched again with what came before it.
    scanned: usize,
    /// Whether the rest of the line that is going on is dropped, for it passed [`LINE_LIMIT`].
    skipping: bool,
    name: String,
    data: Vec<String>,
    id: Option<String>,
    started: bool,
}

impl EventParser {
    /// Takes the next piece of the stream, and returns the events it completes.
    pub fn push(&mut self, chunk: &[u8]) -> Vec<Event> {
        self.pending.extend_from_slice(chunk);
        let mut events = Vec::new();
        loop {
            let from = self.scanned;
            let Some(end) = self.pending[from..]
                .iter()
                .position(|byte| matches!(byte, b'\n' | b'\r'))
                .map(|at| from + at)
            else {
                self.scanned = self.pending.len();
                break;
            };
            // A line ends in `\n`, `\r` or `\r\n`; a `\r` at the end may be half of the last.
            if self.pending[end] == b'\r' && end + 1 == self.pending.len() {
                self.scanned = end;
                break;
            }
            let skip = if self.pending[end] == b'\r' && self.pending[end + 1] == b'\n' {
                2
            } else {
                1
            };
            let line = String::from_utf8_lossy(&self.pending[..end]).into_owned();
            self.pending.drain(..end + skip);
            self.scanned = 0;
            if std::mem::take(&mut self.skipping) {
                continue;
            }
            if let Some(event) = self.line(&line) {
                events.push(event);
            }
        }
        if self.pending.len() > LINE_LIMIT {
            self.pending.clear();
            self.scanned = 0;
            self.skipping = true;
        }
        events
    }

    fn line(&mut self, line: &str) -> Option<Event> {
        if line.is_empty() {
            if !self.started {
                return None;
            }
            self.started = false;
            let name = std::mem::take(&mut self.name);
            return Some(Event {
                name: if name.is_empty() {
                    "message".to_owned()
                } else {
                    name
                },
                data: std::mem::take(&mut self.data).join("\n"),
                id: self.id.take(),
            });
        }
        if line.starts_with(':') {
            return None;
        }
        let (field, value) = line.split_once(':').unwrap_or((line, ""));
        let value = value.strip_prefix(' ').unwrap_or(value);
        match field {
            "event" => value.clone_into(&mut self.name),
            "data" => self.data.push(value.to_owned()),
            "id" => self.id = Some(value.to_owned()),
            _ => return None,
        }
        self.started = true;
        None
    }
}

/// The name to offer when saving an answer: the file name the server gives, the last part of the
/// address when it has an extension, else `response` with the extension of its type.
pub fn save_name(head: &Head) -> String {
    if let Some(value) = head.header("content-disposition")
        && let Some(name) = value.split(';').find_map(|part| {
            let (key, text) = part.split_once('=')?;
            key.trim()
                .eq_ignore_ascii_case("filename")
                .then(|| text.trim().trim_matches('"').to_owned())
        })
    {
        let name = name.rsplit(['/', '\\']).next().unwrap_or(&name).to_owned();
        if !name.is_empty() {
            return name;
        }
    }
    let path = head.url.split(['?', '#']).next().unwrap_or_default();
    let last = path.rsplit('/').next().unwrap_or_default();
    if last.contains('.') && !last.starts_with('.') && !last.ends_with('.') {
        return last.to_owned();
    }
    let extension = match head.media_type().as_deref() {
        Some("application/json") => "json",
        Some("text/html") => "html",
        Some("text/css") => "css",
        Some("text/csv") => "csv",
        Some("text/plain") => "txt",
        Some("application/pdf") => "pdf",
        Some("application/zip") => "zip",
        Some("image/png") => "png",
        Some("image/jpeg") => "jpg",
        Some("image/gif") => "gif",
        Some("image/webp") => "webp",
        Some("image/svg+xml") => "svg",
        Some(kind) if kind.contains("json") => "json",
        Some(kind) if kind.contains("xml") => "xml",
        Some(kind) if kind.contains("javascript") => "js",
        _ => "bin",
    };
    format!("response.{extension}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Header;

    #[test]
    fn bodies_are_known_by_their_type_or_their_first_bytes() {
        assert_eq!(
            kind(Some("application/json; charset=utf-8"), b"{}"),
            Kind::Json
        );
        assert_eq!(kind(Some("application/problem+json"), b"{}"), Kind::Json);
        assert_eq!(kind(Some("text/html"), b"<p>"), Kind::Html);
        assert_eq!(kind(Some("application/atom+xml"), b"<a/>"), Kind::Xml);
        assert_eq!(kind(Some("image/svg+xml"), b"<svg/>"), Kind::Xml);
        assert_eq!(kind(None, b"  {\"a\": [1]}"), Kind::Json);
        assert_eq!(kind(Some("text/plain"), b"[1, 2]"), Kind::Json);
        assert_eq!(kind(None, b"<!DOCTYPE html><p>"), Kind::Html);
        assert_eq!(kind(None, b"<?xml version=\"1.0\"?><a/>"), Kind::Xml);
        assert_eq!(kind(None, b"{ not json"), Kind::Text);
        assert_eq!(kind(Some("text/css"), b"a{}"), Kind::Text);
        assert_eq!(kind(None, b"\x00\x01\x02"), Kind::Binary);
        assert_eq!(
            kind(Some("application/octet-stream"), &[0xff, 0, 1]),
            Kind::Binary
        );
    }

    #[test]
    fn pictures_are_known_by_their_signature() {
        let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
        png.extend_from_slice(&[0; 20]);
        assert_eq!(kind(Some("application/octet-stream"), &png), Kind::Image);
        assert_eq!(image_extension(b"\xff\xd8\xff\xe0 jfif"), Some("jpg"));
        assert_eq!(image_extension(b"GIF89a...."), Some("gif"));
        assert_eq!(
            image_extension(b"RIFF\x00\x00\x00\x00WEBPVP8 "),
            Some("webp")
        );
        assert_eq!(image_extension(b"BMP is not a picture"), None);
        assert_eq!(kind(Some("image/png"), b"not a png"), Kind::Binary);
    }

    #[test]
    fn text_is_text_unless_it_is_bytes() {
        assert_eq!(text(b"\xEF\xBB\xBFhi").as_deref(), Some("hi"));
        assert_eq!(text("héllo".as_bytes()).as_deref(), Some("héllo"));
        assert_eq!(text(b"a\x00b"), None);
        assert_eq!(text(&[0xff; 200]), None);
        assert_eq!(text(b"ok \xff ok").as_deref(), Some("ok \u{FFFD} ok"));
    }

    #[test]
    fn sizes_and_times_are_in_words() {
        assert_eq!(size(0), "0 B");
        assert_eq!(size(830), "830 B");
        assert_eq!(size(1536), "1.5 KB");
        assert_eq!(size(4 << 20), "4.0 MB");
        assert_eq!(duration(Duration::from_millis(85)), "85 ms");
        assert_eq!(duration(Duration::from_millis(1420)), "1.42 s");
        assert_eq!(duration(Duration::from_secs(125)), "2 m 5 s");
    }

    #[test]
    fn statuses_have_outcomes() {
        assert_eq!(Outcome::of(204), Outcome::Success);
        assert_eq!(Outcome::of(302), Outcome::Redirect);
        assert_eq!(Outcome::of(404), Outcome::ClientError);
        assert_eq!(Outcome::of(503), Outcome::ServerError);
        assert_eq!(Outcome::of(101), Outcome::Informational);
    }

    #[test]
    fn a_line_that_never_ends_is_dropped_and_the_events_after_it_are_read() {
        let mut parser = EventParser::default();
        let piece = vec![b'x'; 16 * 1024];
        for _ in 0..(2 * LINE_LIMIT / piece.len()) {
            assert_eq!(parser.push(&piece), []);
        }
        assert!(parser.pending.len() <= LINE_LIMIT + piece.len());
        // The rest of that line is dropped with it, then the stream goes on as it should.
        let events = parser.push(b"tail of the long line\ndata: ok\n\n");
        assert_eq!(
            events,
            [Event {
                name: "message".to_owned(),
                data: "ok".to_owned(),
                id: None,
            }]
        );
    }

    #[test]
    fn events_are_read_across_pieces() {
        let mut parser = EventParser::default();
        let mut events = parser.push(b": hello\nevent: tick\ndata: 1\n");
        assert_eq!(events, []);
        events.extend(parser.push(b"\nid: 7\ndata: a\r\ndata: b\r\n\r\n"));
        events.extend(parser.push(b"data: split"));
        events.extend(parser.push(b"\r"));
        events.extend(parser.push(b"\n\n"));
        assert_eq!(
            events,
            [
                Event {
                    name: "tick".to_owned(),
                    data: "1".to_owned(),
                    id: None,
                },
                Event {
                    name: "message".to_owned(),
                    data: "a\nb".to_owned(),
                    id: Some("7".to_owned()),
                },
                Event {
                    name: "message".to_owned(),
                    data: "split".to_owned(),
                    id: None,
                },
            ]
        );
    }

    fn head(url: &str, headers: &[(&str, &str)]) -> Head {
        Head {
            status: 200,
            reason: "OK".to_owned(),
            version: "HTTP/1.1".to_owned(),
            url: url.to_owned(),
            headers: headers.iter().map(|(k, v)| Header::new(*k, *v)).collect(),
            hops: Vec::new(),
            elapsed: Duration::ZERO,
        }
    }

    #[test]
    fn answers_are_saved_under_a_sensible_name() {
        let named = head(
            "http://x/dl?id=1",
            &[("Content-Disposition", "attachment; filename=\"r.pdf\"")],
        );
        assert_eq!(save_name(&named), "r.pdf");
        assert_eq!(
            save_name(&head("http://x/files/logo.png?v=2", &[])),
            "logo.png"
        );
        assert_eq!(
            save_name(&head(
                "http://x/api/users",
                &[("Content-Type", "application/json")]
            )),
            "response.json"
        );
        assert_eq!(save_name(&head("http://x/", &[])), "response.bin");
    }
}
