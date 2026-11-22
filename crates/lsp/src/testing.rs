//! In-process stand-in for a language server, speaking the protocol over pipes.

use std::io::{BufReader, PipeReader, PipeWriter, Write, pipe};
use std::sync::{Arc, Mutex, mpsc};
use std::thread::JoinHandle;

use serde_json::{Value, json};

use crate::transport::{Frame, Handler, encode_frame, read_frame};

/// The server's side of the connection.
pub(crate) struct Peer {
    reader: BufReader<PipeReader>,
    writer: PipeWriter,
    /// Set by a callback to make the fake server stop and drop its end of the pipes.
    pub(crate) hang_up: bool,
}

impl Peer {
    /// Next well-formed message, or `None` once the client is gone.
    pub(crate) fn recv(&mut self) -> Option<Value> {
        loop {
            match read_frame(&mut self.reader) {
                Ok(Frame::Message(body)) => return serde_json::from_slice(&body).ok(),
                Ok(Frame::Malformed(_)) => {}
                Ok(Frame::Eof) | Err(_) => return None,
            }
        }
    }

    pub(crate) fn send(&mut self, message: &Value) {
        self.send_raw(&encode_frame(message));
    }

    pub(crate) fn send_raw(&mut self, bytes: &[u8]) {
        // The client may already have gone away in tests that end abruptly.
        let _ = self
            .writer
            .write_all(bytes)
            .and_then(|()| self.writer.flush());
    }

    pub(crate) fn reply(&mut self, request: &Value, result: Value) {
        let mut message = json!({"jsonrpc": "2.0", "id": request["id"]});
        message["result"] = result;
        self.send(&message);
    }
}

/// Connected pipes: the client's reader and writer, and the server's [`Peer`].
pub(crate) fn pipes() -> (PipeReader, PipeWriter, Peer) {
    let (client_in, server_out) = pipe().expect("pipe");
    let (server_in, client_out) = pipe().expect("pipe");
    let peer = Peer {
        reader: BufReader::new(server_in),
        writer: server_out,
        hang_up: false,
    };
    (client_in, client_out, peer)
}

#[derive(Debug, PartialEq)]
pub(crate) enum Event {
    Notification(String, Value),
    Closed,
}

/// Reports everything the transport hands to its handler.
pub(crate) struct RecordingHandler(pub(crate) mpsc::Sender<Event>);

impl Handler for RecordingHandler {
    fn notification(&mut self, method: &str, params: Value) {
        let _ = self.0.send(Event::Notification(method.to_owned(), params));
    }

    fn closed(self: Box<Self>) {
        let _ = self.0.send(Event::Closed);
    }
}

/// A server thread that answers the handshake and hands every other message to a callback.
pub(crate) struct Fake {
    received: Arc<Mutex<Vec<Value>>>,
    thread: Option<JoinHandle<()>>,
}

impl Fake {
    /// Waits for the server to see `exit` (or lose its client) and returns all it received.
    pub(crate) fn finish(mut self) -> Vec<Value> {
        if let Some(thread) = self.thread.take() {
            thread.join().expect("fake server panicked");
        }
        self.received.lock().expect("lock").clone()
    }
}

pub(crate) struct FakeOptions {
    /// Sent as `capabilities` in the `initialize` result.
    pub(crate) capabilities: Value,
    /// When set, `initialize` is answered only after this channel yields (or closes).
    pub(crate) hold_initialize: Option<mpsc::Receiver<()>>,
    /// Answer `initialize` with this error instead of a result.
    pub(crate) fail_initialize: bool,
}

impl FakeOptions {
    pub(crate) fn new(capabilities: Value) -> Self {
        Self {
            capabilities,
            hold_initialize: None,
            fail_initialize: false,
        }
    }
}

/// Starts a fake server. `on_message` sees every message except the ones the fake handles
/// itself (`initialize`, `shutdown`, `exit`); requests it does not answer stay unanswered.
pub(crate) fn fake_server(
    options: FakeOptions,
    mut on_message: impl FnMut(&Value, &mut Peer) + Send + 'static,
) -> (PipeReader, PipeWriter, Fake) {
    let (client_reader, client_writer, mut peer) = pipes();
    let received = Arc::new(Mutex::new(Vec::new()));
    let log = Arc::clone(&received);
    let thread = std::thread::spawn(move || {
        while let Some(message) = peer.recv() {
            log.lock().expect("lock").push(message.clone());
            match message["method"].as_str() {
                Some("initialize") => {
                    if let Some(hold) = &options.hold_initialize {
                        let _ = hold.recv();
                    }
                    if options.fail_initialize {
                        peer.send(&json!({
                            "jsonrpc": "2.0",
                            "id": message["id"],
                            "error": {"code": -32002, "message": "nope"},
                        }));
                        // A server that fails to initialize is of no further use.
                        peer.hang_up = true;
                    } else {
                        let result = json!({"capabilities": options.capabilities});
                        peer.reply(&message, result);
                    }
                }
                Some("shutdown") => peer.reply(&message, Value::Null),
                Some("exit") => break,
                _ => on_message(&message, &mut peer),
            }
            if peer.hang_up {
                break;
            }
        }
    });
    let fake = Fake {
        received,
        thread: Some(thread),
    };
    (client_reader, client_writer, fake)
}
