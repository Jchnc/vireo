//! A debugger's side of the protocol for the tests: a client of the adapter that runs on a
//! thread of the test, and the programs to debug, which are compiled with the JDK of the machine.

#![allow(dead_code)]

use std::io::{BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use vireo_jvm::dap::read_message;
use vireo_jvm::jdk::{self, Jdk, Places};

/// How long the tests wait for the program to do something.
const WAIT: Duration = Duration::from_secs(60);

/// The JDK of this machine, when it has one that compiles.
pub fn jdk() -> Option<Jdk> {
    jdk::find(None, &Places::system()).filter(|jdk| jdk.javac().is_some())
}

/// Compiles the Java source `file` with debug information into `out`, and says where.
pub fn compile(jdk: &Jdk, file: &Path, out: &Path) -> PathBuf {
    std::fs::create_dir_all(out).expect("the output folder");
    let status = Command::new(jdk.javac().expect("javac"))
        .args(["-g", "-encoding", "UTF-8", "-d"])
        .arg(out)
        .arg(file)
        .status()
        .expect("javac runs");
    assert!(status.success(), "javac failed");
    out.to_path_buf()
}

/// A session with an adapter that runs in this process.
pub struct Session {
    stream: TcpStream,
    messages: Receiver<Value>,
    seq: i64,
    /// What came that nobody waited for yet, in order.
    backlog: Vec<Value>,
    /// The text the program printed.
    pub output: String,
}

impl Session {
    /// Starts an adapter and connects to it.
    pub fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("a port");
        let address = listener.local_addr().expect("an address");
        let server = std::thread::spawn(move || {
            let (stream, _) = listener.accept().expect("the client");
            let input = stream.try_clone().expect("a clone");
            vireo_jvm::adapter::serve(input, stream)
        });
        let stream = TcpStream::connect(address).expect("connects");
        let reader = stream.try_clone().expect("a clone");
        let (sender, messages) = mpsc::channel();
        std::thread::spawn(move || {
            let mut reader = BufReader::new(reader);
            while let Ok(Some(message)) = read_message(&mut reader) {
                if sender.send(message).is_err() {
                    return;
                }
            }
        });
        std::mem::forget(server);
        Self {
            stream,
            messages,
            seq: 0,
            backlog: Vec::new(),
            output: String::new(),
        }
    }

    fn send(&mut self, command: &str, arguments: &Value) -> i64 {
        self.seq += 1;
        let body =
            json!({"seq": self.seq, "type": "request", "command": command, "arguments": arguments})
                .to_string();
        write!(self.stream, "Content-Length: {}\r\n\r\n{body}", body.len())
            .expect("a request is sent");
        self.stream.flush().expect("flushed");
        self.seq
    }

    fn next(&mut self, deadline: Instant) -> Option<Value> {
        if !self.backlog.is_empty() {
            return Some(self.backlog.remove(0));
        }
        self.messages
            .recv_timeout(deadline.saturating_duration_since(Instant::now()))
            .ok()
    }

    /// Sends a request and waits for its answer: the body, or the reason it was refused.
    pub fn try_request(&mut self, command: &str, arguments: &Value) -> Result<Value, String> {
        let seq = self.send(command, arguments);
        let deadline = Instant::now() + WAIT;
        let mut kept = Vec::new();
        let answer = loop {
            let Some(message) = self.next(deadline) else {
                panic!("no answer to {command}");
            };
            if message["type"] == "response" && message["request_seq"] == seq {
                break message;
            }
            kept.push(message);
        };
        // What came meanwhile is for those who wait for it.
        for message in kept {
            self.note(&message);
            self.backlog.push(message);
        }
        if answer["success"] == true {
            Ok(answer.get("body").cloned().unwrap_or(Value::Null))
        } else {
            Err(answer["message"].as_str().unwrap_or("refused").to_owned())
        }
    }

    /// Sends a request that has to be answered well.
    pub fn request(&mut self, command: &str, arguments: &Value) -> Value {
        self.try_request(command, arguments)
            .unwrap_or_else(|reason| panic!("{command} was refused: {reason}"))
    }

    fn note(&mut self, message: &Value) {
        let body = &message["body"];
        if message["event"] == "output"
            && matches!(body["category"].as_str(), Some("stdout" | "stderr"))
            && let Some(text) = body["output"].as_str()
        {
            self.output.push_str(text);
        }
    }

    /// Waits for the event `name`; its body.
    pub fn event(&mut self, name: &str) -> Value {
        let deadline = Instant::now() + WAIT;
        let mut skipped = Vec::new();
        let found = loop {
            let Some(message) = self.next(deadline) else {
                panic!("no {name} event; the program printed: {}", self.output);
            };
            self.note(&message);
            if message["event"] == name {
                break message;
            }
            skipped.push(message);
        };
        // The events that were not wanted yet stay for later.
        for message in skipped.into_iter().rev() {
            if message["event"] != "output" {
                self.backlog.insert(0, message);
            }
        }
        found.get("body").cloned().unwrap_or(Value::Null)
    }

    /// Waits until the program has printed `text`.
    pub fn wait_for_output(&mut self, text: &str) {
        let deadline = Instant::now() + WAIT;
        let mut kept = Vec::new();
        while !self.output.contains(text) {
            let Some(message) = self.next(deadline) else {
                panic!(
                    "the program never printed {text:?}; it printed: {}",
                    self.output
                );
            };
            self.note(&message);
            if message["event"] != "output" {
                kept.push(message);
            }
        }
        // What came meanwhile is for those who wait for it.
        for message in kept.into_iter().rev() {
            self.backlog.insert(0, message);
        }
    }
}

/// The variables of the frame on top of the thread that stopped, by name.
pub fn locals(session: &mut Session, thread: u64) -> Vec<Value> {
    let trace = session.request("stackTrace", &json!({"threadId": thread}));
    let frame = trace["stackFrames"][0]["id"].clone();
    let scopes = session.request("scopes", &json!({"frameId": frame}));
    let reference = scopes["scopes"][0]["variablesReference"].clone();
    session.request("variables", &json!({"variablesReference": reference}))["variables"]
        .as_array()
        .cloned()
        .unwrap_or_default()
}

/// The value of the variable `name` among `variables`.
pub fn value_of(variables: &[Value], name: &str) -> String {
    variables
        .iter()
        .find(|variable| variable["name"] == name)
        .and_then(|variable| variable["value"].as_str())
        .unwrap_or_else(|| panic!("no variable {name} in {variables:?}"))
        .to_owned()
}
