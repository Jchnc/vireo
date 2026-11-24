//! JSON-RPC 2.0 over `Content-Length` framed byte streams.

use std::collections::HashMap;
use std::future::Future;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex, MutexGuard};

use futures::channel::oneshot;
use serde_json::{Value, json};

use crate::LspError;
use crate::uri::UriMap;

const JSON_RPC_METHOD_NOT_FOUND: i64 = -32601;

// Guards against a corrupt header asking for gigabytes.
const MAX_BODY_LEN: usize = 256 * 1024 * 1024;

pub(crate) type Callback = Box<dyn FnOnce(Result<Value, LspError>) + Send>;

/// Receives what the server sends that is not a response. Runs on the reader thread, so
/// calls arrive in the order the server wrote them and must not block.
pub(crate) trait Handler: Send + 'static {
    fn notification(&mut self, method: &str, params: Value);
    /// The answer to a request from the server, when the handler takes
    /// it; others get a default answer.
    fn request(&mut self, _method: &str, _params: &Value) -> Option<Value> {
        None
    }
    /// The stream ended; pending requests have been failed already.
    fn closed(self: Box<Self>);
}

#[derive(Default)]
struct Pending {
    closed: bool,
    callbacks: HashMap<i64, Callback>,
}

struct Shared {
    out: mpsc::Sender<Vec<u8>>,
    /// Rewrites the URIs of every message, when the server sees other paths.
    uri_map: Option<UriMap>,
    pending: Mutex<Pending>,
    next_id: AtomicI64,
}

/// One connection to a server. Cheap to clone; all clones talk to the same peer.
#[derive(Clone)]
pub(crate) struct Transport {
    shared: Arc<Shared>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    // The guarded data stays consistent when a callback panics, so a poisoned lock is usable.
    mutex
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

impl Transport {
    /// Starts the reader and writer threads over `reader` and `writer`.
    pub(crate) fn spawn<R, W>(
        name: &str,
        reader: R,
        writer: W,
        handler: Box<dyn Handler>,
        uri_map: Option<UriMap>,
    ) -> Result<Self, LspError>
    where
        R: Read + Send + 'static,
        W: Write + Send + 'static,
    {
        let (out, queue) = mpsc::channel();
        let shared = Arc::new(Shared {
            out,
            uri_map,
            pending: Mutex::new(Pending::default()),
            next_id: AtomicI64::new(1),
        });
        std::thread::Builder::new()
            .name(format!("lsp-{name}-writer"))
            .spawn(move || write_loop(writer, &queue))
            .map_err(|error| LspError::Spawn(error.to_string()))?;
        let transport = Self { shared };
        let for_reader = transport.clone();
        std::thread::Builder::new()
            .name(format!("lsp-{name}-reader"))
            .spawn(move || for_reader.read_loop(reader, handler))
            .map_err(|error| LspError::Spawn(error.to_string()))?;
        Ok(transport)
    }

    /// Sends a request; `callback` runs on the reader thread with the outcome, or right
    /// away when the connection is already gone.
    pub(crate) fn request(&self, method: &str, params: Value, callback: Callback) {
        let id = self.shared.next_id.fetch_add(1, Ordering::Relaxed);
        {
            let mut pending = lock(&self.shared.pending);
            if pending.closed {
                drop(pending);
                callback(Err(LspError::ServerExited));
                return;
            }
            pending.callbacks.insert(id, callback);
        }
        let mut message = json!({"jsonrpc": "2.0", "id": id, "method": method});
        message["params"] = params;
        if !self.send(message) {
            let callback = lock(&self.shared.pending).callbacks.remove(&id);
            if let Some(callback) = callback {
                callback(Err(LspError::ServerExited));
            }
        }
    }

    /// Sends a request and returns its answer as a future that does not borrow `self`.
    pub(crate) fn request_future(
        &self,
        method: &str,
        params: Value,
    ) -> impl Future<Output = Result<Value, LspError>> + Send + use<> {
        let (sender, receiver) = oneshot::channel();
        self.request(
            method,
            params,
            Box::new(move |result| {
                // The caller may have dropped the future; nothing to report then.
                let _ = sender.send(result);
            }),
        );
        async move { receiver.await.unwrap_or(Err(LspError::ServerExited)) }
    }

    /// Sends a notification. Ordered with every other message sent from the same thread.
    pub(crate) fn notify(&self, method: &str, params: Value) {
        let mut message = json!({"jsonrpc": "2.0", "method": method});
        message["params"] = params;
        self.send(message);
    }

    fn send(&self, mut message: Value) -> bool {
        if let Some(map) = &self.shared.uri_map {
            map.to_remote(&mut message);
        }
        let frame = encode_frame(&message);
        tracing::trace!(message = %String::from_utf8_lossy(&frame), "lsp send");
        self.shared.out.send(frame).is_ok()
    }

    fn fail_all(&self) {
        let callbacks = {
            let mut pending = lock(&self.shared.pending);
            pending.closed = true;
            std::mem::take(&mut pending.callbacks)
        };
        for callback in callbacks.into_values() {
            callback(Err(LspError::ServerExited));
        }
    }

    fn read_loop<R: Read>(&self, reader: R, mut handler: Box<dyn Handler>) {
        let mut reader = BufReader::new(reader);
        loop {
            match read_frame(&mut reader) {
                Ok(Frame::Message(body)) => {
                    tracing::trace!(message = %String::from_utf8_lossy(&body), "lsp receive");
                    match serde_json::from_slice::<Value>(&body) {
                        Ok(mut value) => {
                            if let Some(map) = &self.shared.uri_map {
                                map.to_local(&mut value);
                            }
                            self.dispatch(value, handler.as_mut());
                        }
                        Err(error) => tracing::warn!(%error, "dropping malformed lsp message"),
                    }
                }
                Ok(Frame::Malformed(reason)) => {
                    tracing::warn!(%reason, "dropping malformed lsp frame");
                }
                Ok(Frame::Eof) => break,
                Err(error) => {
                    tracing::debug!(%error, "lsp stream failed");
                    break;
                }
            }
        }
        self.fail_all();
        handler.closed();
    }

    fn dispatch(&self, mut message: Value, handler: &mut dyn Handler) {
        let id = message.get("id").filter(|id| !id.is_null()).cloned();
        let method = message
            .get("method")
            .and_then(Value::as_str)
            .map(str::to_owned);
        let params = message.get_mut("params").map_or(Value::Null, Value::take);
        match (method, id) {
            (Some(method), Some(id)) => self.answer_request(&method, &params, &id, handler),
            (Some(method), None) => handler.notification(&method, params),
            (None, Some(id)) => self.resolve(&id, &mut message),
            (None, None) => tracing::warn!("lsp message without method or id"),
        }
    }

    fn resolve(&self, id: &Value, message: &mut Value) {
        let callback = id
            .as_i64()
            .and_then(|id| lock(&self.shared.pending).callbacks.remove(&id));
        let Some(callback) = callback else {
            tracing::warn!(%id, "response to an unknown request");
            return;
        };
        let result = match message.get_mut("error") {
            Some(error) if !error.is_null() => Err(LspError::Response {
                code: error.get("code").and_then(Value::as_i64).unwrap_or(0),
                message: error
                    .get("message")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned(),
            }),
            _ => Ok(message.get_mut("result").map_or(Value::Null, Value::take)),
        };
        callback(result);
    }

    fn answer_request(&self, method: &str, params: &Value, id: &Value, handler: &mut dyn Handler) {
        let answer = handler
            .request(method, params)
            .or_else(|| client_reply(method, params));
        let reply = match answer {
            Some(result) => json!({"jsonrpc": "2.0", "id": id, "result": result}),
            None => json!({
                "jsonrpc": "2.0",
                "id": id,
                "error": {
                    "code": JSON_RPC_METHOD_NOT_FOUND,
                    "message": format!("method not supported: {method}"),
                },
            }),
        };
        self.send(reply);
    }
}

// Default answers to requests a server may send, for those the handler leaves.
fn client_reply(method: &str, params: &Value) -> Option<Value> {
    match method {
        "workspace/configuration" => {
            let items = params
                .get("items")
                .and_then(Value::as_array)
                .map_or(0, Vec::len);
            Some(Value::Array(vec![Value::Null; items]))
        }
        "window/workDoneProgress/create"
        | "client/registerCapability"
        | "client/unregisterCapability"
        | "window/showMessageRequest" => Some(Value::Null),
        "workspace/applyEdit" => Some(json!({"applied": false})),
        "window/showDocument" => Some(json!({"success": false})),
        _ => None,
    }
}

fn write_loop<W: Write>(mut writer: W, queue: &mpsc::Receiver<Vec<u8>>) {
    for frame in queue {
        if let Err(error) = writer.write_all(&frame).and_then(|()| writer.flush()) {
            tracing::debug!(%error, "lsp write failed");
            return;
        }
    }
}

/// Serializes `message` with its `Content-Length` header; the length counts bytes, not chars.
pub(crate) fn encode_frame(message: &Value) -> Vec<u8> {
    let body = message.to_string();
    let mut frame = format!("Content-Length: {}\r\n\r\n", body.len()).into_bytes();
    frame.extend_from_slice(body.as_bytes());
    frame
}

/// Result of reading one frame off a stream.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Frame {
    /// The body of a well-formed frame.
    Message(Vec<u8>),
    /// A frame that could not be understood; the stream is positioned at the next one.
    Malformed(String),
    /// Clean end of stream.
    Eof,
}

/// Reads the next frame. Headers other than `Content-Length` are ignored.
pub(crate) fn read_frame<R: BufRead>(reader: &mut R) -> io::Result<Frame> {
    let mut length = None;
    let mut problem = None;
    let mut seen_header = false;
    let mut line = Vec::new();
    loop {
        line.clear();
        if reader.read_until(b'\n', &mut line)? == 0 {
            return if seen_header {
                Err(io::ErrorKind::UnexpectedEof.into())
            } else {
                Ok(Frame::Eof)
            };
        }
        let text = String::from_utf8_lossy(&line);
        let text = text.trim_end_matches(['\r', '\n']);
        if text.is_empty() {
            // Stray blank lines between frames are skipped.
            if seen_header {
                break;
            }
            continue;
        }
        seen_header = true;
        match text.split_once(':') {
            Some((name, value)) if name.trim().eq_ignore_ascii_case("content-length") => {
                match value.trim().parse::<usize>() {
                    Ok(value) => length = Some(value),
                    Err(_) => problem = Some(format!("invalid Content-Length `{value}`")),
                }
            }
            Some(_) => {}
            None => problem = Some(format!("invalid header `{text}`")),
        }
    }
    let Some(length) = length else {
        return Ok(Frame::Malformed(
            problem.unwrap_or_else(|| "missing Content-Length".to_owned()),
        ));
    };
    if length > MAX_BODY_LEN {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("frame of {length} bytes is too large"),
        ));
    }
    let mut body = Vec::new();
    (&mut *reader).take(length as u64).read_to_end(&mut body)?;
    if body.len() != length {
        return Err(io::ErrorKind::UnexpectedEof.into());
    }
    Ok(match problem {
        Some(problem) => Frame::Malformed(problem),
        None => Frame::Message(body),
    })
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use futures::executor::block_on;

    use super::*;
    use crate::testing::{Event, RecordingHandler, pipes};

    // Hands out one byte per read, the worst case for a framing parser.
    struct Trickle(Cursor<Vec<u8>>);

    impl Read for Trickle {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            let limit = buf.len().min(1);
            self.0.read(&mut buf[..limit])
        }
    }

    fn bodies(stream: &[u8]) -> Vec<Value> {
        let mut reader = BufReader::with_capacity(4, Trickle(Cursor::new(stream.to_vec())));
        let mut out = Vec::new();
        while let Frame::Message(body) = read_frame(&mut reader).expect("frame") {
            out.push(serde_json::from_slice(&body).expect("json"));
        }
        out
    }

    #[test]
    fn content_length_counts_bytes_not_characters() {
        let message = json!({"text": "héllo 😀 日本"});
        let frame = encode_frame(&message);
        let text = String::from_utf8(frame.clone()).expect("utf8");
        let body = text.split("\r\n\r\n").nth(1).expect("body");
        assert!(text.starts_with(&format!("Content-Length: {}\r\n", body.len())));
        assert!(body.len() > body.chars().count());
        assert_eq!(bodies(&frame), vec![message]);
    }

    #[test]
    fn several_messages_in_one_buffer_are_split() {
        let messages: Vec<Value> = (0..5).map(|n| json!({"n": n, "s": "é"})).collect();
        let stream: Vec<u8> = messages.iter().flat_map(encode_frame).collect();
        let mut reader = BufReader::new(Cursor::new(stream));
        for message in &messages {
            let Frame::Message(body) = read_frame(&mut reader).expect("frame") else {
                panic!("expected a message");
            };
            assert_eq!(
                &serde_json::from_slice::<Value>(&body).expect("json"),
                message
            );
        }
        assert_eq!(read_frame(&mut reader).expect("eof"), Frame::Eof);
    }

    #[test]
    fn frames_survive_arbitrary_read_splits() {
        let messages = [json!({"a": "日本語"}), json!({"b": [1, 2, 3]})];
        let stream: Vec<u8> = messages.iter().flat_map(encode_frame).collect();
        assert_eq!(bodies(&stream), messages);
    }

    #[test]
    fn extra_headers_and_case_are_tolerated() {
        let body = br#"{"ok":true}"#;
        let mut stream = format!(
            "content-length: {}\r\nContent-Type: application/vscode-jsonrpc; charset=utf-8\r\n\r\n",
            body.len()
        )
        .into_bytes();
        stream.extend_from_slice(body);
        assert_eq!(bodies(&stream), vec![json!({"ok": true})]);
    }

    #[test]
    fn frame_without_length_is_reported_and_skipped() {
        let mut stream = b"Content-Type: x\r\n\r\n".to_vec();
        stream.extend(encode_frame(&json!({"after": 1})));
        let mut reader = BufReader::new(Cursor::new(stream));
        assert!(matches!(
            read_frame(&mut reader).expect("frame"),
            Frame::Malformed(_)
        ));
        assert!(matches!(
            read_frame(&mut reader).expect("frame"),
            Frame::Message(_)
        ));
    }

    #[test]
    fn truncated_body_is_an_error() {
        let mut reader = BufReader::new(Cursor::new(b"Content-Length: 10\r\n\r\nabc".to_vec()));
        assert!(read_frame(&mut reader).is_err());
    }

    #[test]
    fn oversized_length_is_rejected_without_allocating() {
        let header = format!("Content-Length: {}\r\n\r\n", MAX_BODY_LEN + 1);
        let mut reader = BufReader::new(Cursor::new(header.into_bytes()));
        assert!(read_frame(&mut reader).is_err());
    }

    fn connected() -> (Transport, crate::testing::Peer, mpsc::Receiver<Event>) {
        let (events, receiver) = mpsc::channel();
        let (client_reader, client_writer, peer) = pipes();
        let transport = Transport::spawn(
            "test",
            client_reader,
            client_writer,
            Box::new(RecordingHandler(events)),
            None,
        )
        .expect("spawn");
        (transport, peer, receiver)
    }

    #[test]
    fn responses_are_matched_by_id_even_out_of_order() {
        let (transport, mut peer, _events) = connected();
        let first = transport.request_future("first", json!({}));
        let second = transport.request_future("second", json!({}));
        let mut ids = HashMap::new();
        for _ in 0..2 {
            let request = peer.recv().expect("request");
            ids.insert(
                request["method"].as_str().expect("method").to_owned(),
                request["id"].clone(),
            );
        }
        peer.send(&json!({"jsonrpc": "2.0", "id": ids["second"], "result": "two"}));
        peer.send(&json!({"jsonrpc": "2.0", "id": ids["first"], "result": "one"}));
        assert_eq!(block_on(second), Ok(json!("two")));
        assert_eq!(block_on(first), Ok(json!("one")));
    }

    #[test]
    fn error_responses_become_errors() {
        let (transport, mut peer, _events) = connected();
        let answer = transport.request_future("boom", Value::Null);
        let request = peer.recv().expect("request");
        peer.send(&json!({
            "jsonrpc": "2.0",
            "id": request["id"],
            "error": {"code": -32803, "message": "content modified"},
        }));
        assert_eq!(
            block_on(answer),
            Err(LspError::Response {
                code: -32803,
                message: "content modified".to_owned()
            })
        );
    }

    #[test]
    fn server_requests_get_default_answers() {
        let (_transport, mut peer, _events) = connected();
        let cases = [
            (
                "workspace/configuration",
                json!({"items": [{}, {}, {}]}),
                json!([null, null, null]),
            ),
            (
                "window/workDoneProgress/create",
                json!({"token": "t"}),
                Value::Null,
            ),
            (
                "client/registerCapability",
                json!({"registrations": []}),
                Value::Null,
            ),
            (
                "client/unregisterCapability",
                json!({"unregisterations": []}),
                Value::Null,
            ),
            (
                "workspace/applyEdit",
                json!({"edit": {}}),
                json!({"applied": false}),
            ),
            (
                "window/showMessageRequest",
                json!({"type": 3, "message": "m"}),
                Value::Null,
            ),
        ];
        for (index, (method, params, expected)) in cases.into_iter().enumerate() {
            // Ids from the server are its own; strings must be echoed back untouched.
            let id = if index % 2 == 0 {
                json!(900 + index)
            } else {
                json!(format!("s{index}"))
            };
            peer.send(&json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}));
            let reply = peer.recv().expect("reply");
            assert_eq!(reply["id"], id, "{method}");
            assert_eq!(reply["result"], expected, "{method}");
            assert!(reply.get("error").is_none(), "{method}");
        }
    }

    #[test]
    fn unknown_server_requests_get_method_not_found() {
        let (_transport, mut peer, _events) = connected();
        peer.send(&json!({"jsonrpc": "2.0", "id": 5, "method": "custom/thing", "params": {}}));
        let reply = peer.recv().expect("reply");
        assert_eq!(reply["id"], 5);
        assert_eq!(reply["error"]["code"], JSON_RPC_METHOD_NOT_FOUND);
    }

    #[test]
    fn exit_fails_pending_and_later_requests() {
        let (transport, mut peer, events) = connected();
        let pending = transport.request_future("slow", Value::Null);
        peer.recv().expect("request");
        drop(peer);
        assert_eq!(block_on(pending), Err(LspError::ServerExited));
        assert_eq!(events.recv().expect("event"), Event::Closed);
        assert_eq!(
            block_on(transport.request_future("late", Value::Null)),
            Err(LspError::ServerExited)
        );
    }

    #[test]
    fn notifications_reach_the_handler_in_order_before_later_responses() {
        let (transport, mut peer, events) = connected();
        let answer = transport.request_future("ask", Value::Null);
        let request = peer.recv().expect("request");
        for n in 0..50 {
            peer.send(&json!({"jsonrpc": "2.0", "method": "note", "params": {"n": n}}));
        }
        peer.send(&json!({"jsonrpc": "2.0", "id": request["id"], "result": null}));
        assert_eq!(block_on(answer), Ok(Value::Null));
        // The response is handled after the notifications written before it.
        let received: Vec<Event> = events.try_iter().collect();
        let expected: Vec<Event> = (0..50)
            .map(|n| Event::Notification("note".to_owned(), json!({"n": n})))
            .collect();
        assert_eq!(received, expected);
    }

    #[test]
    fn client_messages_keep_their_send_order() {
        let (transport, mut peer, _events) = connected();
        transport.notify("a", json!({}));
        let _pending = transport.request_future("b", json!({}));
        transport.notify("c", json!({}));
        let methods: Vec<String> = (0..3)
            .map(|_| {
                peer.recv().expect("message")["method"]
                    .as_str()
                    .expect("method")
                    .to_owned()
            })
            .collect();
        assert_eq!(methods, ["a", "b", "c"]);
    }

    #[test]
    fn malformed_input_is_skipped() {
        let (transport, mut peer, events) = connected();
        peer.send_raw(b"Content-Length: 5\r\n\r\n{nope");
        peer.send_raw(b"Garbage\r\n\r\n");
        peer.send(&json!({"jsonrpc": "2.0", "method": "fine", "params": null}));
        let answer = transport.request_future("still-works", Value::Null);
        let request = peer.recv().expect("request");
        peer.send(&json!({"jsonrpc": "2.0", "id": request["id"], "result": 1}));
        assert_eq!(block_on(answer), Ok(json!(1)));
        assert_eq!(
            events.try_iter().collect::<Vec<_>>(),
            [Event::Notification("fine".to_owned(), Value::Null)]
        );
    }

    #[test]
    fn unknown_response_ids_are_ignored() {
        let (transport, mut peer, _events) = connected();
        peer.send(&json!({"jsonrpc": "2.0", "id": 4242, "result": null}));
        let answer = transport.request_future("x", Value::Null);
        let request = peer.recv().expect("request");
        peer.send(&json!({"jsonrpc": "2.0", "id": request["id"], "result": true}));
        assert_eq!(block_on(answer), Ok(json!(true)));
    }
}
