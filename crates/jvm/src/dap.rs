//! The server's side of the Debug Adapter Protocol: messages are JSON with a
//! `Content-Length` header before each, over a pair of streams.

use std::io::{self, BufRead, Write};
use std::sync::Mutex;

use serde_json::{Map, Value, json};

/// Reads the next message; `None` when the stream ends.
pub fn read_message(reader: &mut impl BufRead) -> io::Result<Option<Value>> {
    let mut length = None;
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line)? == 0 {
            return Ok(None);
        }
        let line = line.trim_end();
        if line.is_empty() {
            break;
        }
        if let Some((name, value)) = line
            .split_once(':')
            .filter(|(name, _)| name.eq_ignore_ascii_case("content-length"))
        {
            let _ = name;
            length = value.trim().parse::<usize>().ok();
        }
    }
    let Some(length) = length else {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "no Content-Length",
        ));
    };
    let mut body = vec![0; length];
    reader.read_exact(&mut body)?;
    serde_json::from_slice(&body)
        .map(Some)
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))
}

/// Writes messages, numbering them.
pub struct Output {
    stream: Mutex<(Box<dyn Write + Send>, i64)>,
}

impl Output {
    /// Messages go to `stream`.
    pub fn new(stream: Box<dyn Write + Send>) -> Self {
        Self {
            stream: Mutex::new((stream, 1)),
        }
    }

    fn write(&self, mut message: Map<String, Value>) {
        let mut guard = self
            .stream
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let (stream, seq) = &mut *guard;
        message.insert("seq".to_owned(), json!(*seq));
        *seq += 1;
        let body = Value::Object(message).to_string();
        let sent = write!(stream, "Content-Length: {}\r\n\r\n{body}", body.len())
            .and_then(|()| stream.flush());
        if let Err(error) = sent {
            tracing::debug!(%error, "the editor is gone");
        }
    }

    /// Answers `request` with `body`.
    pub fn respond(&self, request: &Value, body: Value) {
        let mut message = Map::new();
        message.insert("type".to_owned(), json!("response"));
        message.insert("request_seq".to_owned(), request["seq"].clone());
        message.insert("success".to_owned(), json!(true));
        message.insert("command".to_owned(), request["command"].clone());
        if !body.is_null() {
            message.insert("body".to_owned(), body);
        }
        self.write(message);
    }

    /// Refuses `request`, with `reason` for people to read.
    pub fn refuse(&self, request: &Value, reason: &str) {
        let mut message = Map::new();
        message.insert("type".to_owned(), json!("response"));
        message.insert("request_seq".to_owned(), request["seq"].clone());
        message.insert("success".to_owned(), json!(false));
        message.insert("command".to_owned(), request["command"].clone());
        message.insert("message".to_owned(), json!(reason));
        message.insert(
            "body".to_owned(),
            json!({"error": {"id": 1, "format": reason, "showUser": true}}),
        );
        self.write(message);
    }

    /// Reports `event`, with `body` when it has one.
    pub fn event(&self, event: &str, body: Value) {
        let mut message = Map::new();
        message.insert("type".to_owned(), json!("event"));
        message.insert("event".to_owned(), json!(event));
        if !body.is_null() {
            message.insert("body".to_owned(), body);
        }
        self.write(message);
    }

    /// Asks the editor for something, as `command` with `arguments`.
    pub fn ask(&self, command: &str, arguments: Value) {
        let mut message = Map::new();
        message.insert("type".to_owned(), json!("request"));
        message.insert("command".to_owned(), json!(command));
        message.insert("arguments".to_owned(), arguments);
        self.write(message);
    }

    /// Text for the debug console, in the `category` of `stdout`, `stderr` or `console`.
    pub fn output(&self, category: &str, text: &str) {
        self.event("output", json!({"category": category, "output": text}));
    }
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;
    use std::sync::Arc;

    use super::*;

    /// A stream whose bytes can be read back.
    #[derive(Clone, Default)]
    struct Shared(Arc<Mutex<Vec<u8>>>);

    impl Write for Shared {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            self.0.lock().expect("lock").extend_from_slice(bytes);
            Ok(bytes.len())
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn messages_are_framed_and_numbered() {
        let sink = Shared::default();
        let output = Output::new(Box::new(sink.clone()));
        output.respond(
            &json!({"seq": 7, "command": "threads"}),
            json!({"threads": []}),
        );
        output.event("initialized", Value::Null);
        output.output("stdout", "hi\n");

        let bytes = sink.0.lock().expect("lock").clone();
        let mut reader = Cursor::new(bytes);
        let response = read_message(&mut reader).expect("read").expect("a message");
        assert_eq!(response["request_seq"], 7);
        assert_eq!(response["seq"], 1);
        assert_eq!(response["success"], true);
        let event = read_message(&mut reader).expect("read").expect("a message");
        assert_eq!(event["event"], "initialized");
        assert_eq!(event["seq"], 2);
        let text = read_message(&mut reader).expect("read").expect("a message");
        assert_eq!(text["body"]["output"], "hi\n");
        assert!(read_message(&mut reader).expect("read").is_none());
    }

    #[test]
    fn a_refusal_carries_the_reason_for_people() {
        let sink = Shared::default();
        let output = Output::new(Box::new(sink.clone()));
        output.refuse(
            &json!({"seq": 2, "command": "evaluate"}),
            "no such variable",
        );
        let bytes = sink.0.lock().expect("lock").clone();
        let message = read_message(&mut Cursor::new(bytes))
            .expect("read")
            .expect("a message");
        assert_eq!(message["success"], false);
        assert_eq!(message["message"], "no such variable");
    }
}
