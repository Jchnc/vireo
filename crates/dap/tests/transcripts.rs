//! The sessions of `real_adapters.rs`, replayed from what the real adapters said.
//!
//! Each file of `fixtures/transcripts` is the traffic of one session, a message to a line:
//! `{"from": "sent" | "received", "message": {...}}`. The replaying adapter answers each
//! request with what the recording has after the same request, so a change to what the client
//! sends, or to how it reads what adapters send, shows here without any adapter installed.
//!
//! The folder the sample programs are in is `${WORK}` in the recordings. Module lists,
//! telemetry and sockets were left out. What the program wrote to the streams it shares with
//! `CodeLLDB` stands as the output events Vireo makes of it.

mod support;

use std::collections::HashMap;
use std::io::{BufReader, PipeWriter, Write as _, pipe};
use std::path::Path;

use serde_json::{Value, json};
use support::{SCENARIOS, Scenario, attach_and_pause};
use vireo_dap::{Client, Events};
use vireo_lsp::{Frame, encode_frame, read_frame};

/// Where the sample programs are on the machine that replays.
const WORK: &str = "/work";

struct Recorded {
    sent: bool,
    message: Value,
}

fn load(name: &str) -> Vec<Recorded> {
    let file = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/transcripts")
        .join(format!("{name}.jsonl"));
    let text = std::fs::read_to_string(&file)
        .unwrap_or_else(|error| panic!("{}: {error}", file.display()));
    text.lines()
        .map(|line| {
            let mut entry: Value = serde_json::from_str(line).expect("a transcript line");
            Recorded {
                sent: entry["from"] == "sent",
                message: entry["message"].take(),
            }
        })
        .collect()
}

/// `value` with the folder of the sample programs and the kind of slash made the same on every
/// machine, so that what was sent can be compared with what was recorded.
fn normalized(value: &Value) -> Value {
    match value {
        Value::String(text) => json!(
            text.replace("${WORK}", "<work>")
                .replace(WORK, "<work>")
                .replace('\\', "/")
        ),
        Value::Array(items) => Value::Array(items.iter().map(normalized).collect()),
        Value::Object(fields) => Value::Object(
            fields
                .iter()
                .map(|(name, value)| (name.clone(), normalized(value)))
                .collect(),
        ),
        other => other.clone(),
    }
}

struct Adapter {
    writer: PipeWriter,
    seq: i64,
    /// What each request of the recording became in this run.
    seqs: HashMap<i64, i64>,
}

impl Adapter {
    fn send(&mut self, mut message: Value) {
        self.seq += 1;
        message["seq"] = json!(self.seq);
        if let Some(request) = message.get("request_seq").and_then(Value::as_i64)
            && let Some(actual) = self.seqs.get(&request)
        {
            message["request_seq"] = json!(actual);
        }
        // The client may be gone, in a test that ends before the recording does.
        let _ = self
            .writer
            .write_all(&encode_frame(&message))
            .and_then(|()| self.writer.flush());
    }

    /// Says what the recording has from `at` until the client speaks again.
    fn emit_from(&mut self, recorded: &[Recorded], at: usize) {
        for entry in recorded[at..].iter().take_while(|entry| !entry.sent) {
            let text = entry.message.to_string().replace("${WORK}", WORK);
            let message = serde_json::from_str(&text).expect("a message");
            self.send(message);
        }
    }
}

/// Starts an adapter that replays the transcript `name`, and connects a client to it.
fn replay(name: &str) -> (Client, Events) {
    let recorded = load(name);
    let (client_in, writer) = pipe().expect("a pipe");
    let (reader, client_out) = pipe().expect("a pipe");
    let name = name.to_owned();
    std::thread::spawn(move || {
        let mut adapter = Adapter {
            writer,
            seq: 0,
            seqs: HashMap::new(),
        };
        let mut reader = BufReader::new(reader);
        let mut used = vec![false; recorded.len()];
        adapter.emit_from(&recorded, 0);
        while let Ok(Frame::Message(body)) = read_frame(&mut reader) {
            let request: Value = serde_json::from_slice(&body).expect("a request");
            let command = request["command"].as_str().unwrap_or_default().to_owned();
            let found = recorded.iter().enumerate().position(|(at, entry)| {
                entry.sent && !used[at] && entry.message["command"] == command.as_str()
            });
            let Some(at) = found else {
                if command == "cancel" {
                    continue;
                }
                panic!("{name}: the client sent {command}, which the recording does not have");
            };
            used[at] = true;
            let sent = &recorded[at].message;
            assert_eq!(
                normalized(&request["arguments"]),
                normalized(&sent["arguments"]),
                "{name}: the arguments of {command}"
            );
            adapter.seqs.insert(
                sent["seq"].as_i64().unwrap_or_default(),
                request["seq"].as_i64().unwrap_or_default(),
            );
            adapter.emit_from(&recorded, at + 1);
            if command == "disconnect" {
                return;
            }
        }
    });
    Client::connect("replay", client_in, client_out, None).expect("a client")
}

#[test]
fn every_recorded_session_replays_to_the_end() {
    for Scenario { name, plan, drive } in SCENARIOS {
        let run = support::Run::begin(replay(name), plan(Path::new(WORK)));
        drive(run, Path::new(WORK));
    }
}

#[test]
fn attaching_to_a_program_that_waits_is_replayed() {
    let mut run = attach_and_pause(replay("debugpy-attach"), Path::new(WORK));
    run.client.close(false);
    run.until(|event| matches!(event, vireo_dap::Event::AdapterExited { .. }));
}
