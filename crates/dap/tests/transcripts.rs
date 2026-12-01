//! The sessions of `real_adapters.rs`, replayed from what the real adapters said.
//!
//! Each file of `fixtures/transcripts` is the traffic of one session, a message to a line:
//! `{"from": "sent" | "received", "message": {...}}`. The replaying adapter answers each
//! request with what the recording has after the same request, so a change to what the client
//! sends, or to how it reads what adapters send, shows here without any adapter installed.
//!
//! The folder the sample programs are in is `${WORK}` in the recordings, and the folders of the
//! person who recorded them are `C:\Users\dev`. Module lists, the sources an adapter loaded,
//! telemetry and sockets were left out. What the program wrote to the streams it shares with
//! `CodeLLDB` and Delve stands as the output events Vireo makes of it.
//!
//! A session that has children has a recording for each: `<name>.child<n>.jsonl` is the `n`th
//! connection the adapter was asked to open, which the replay opens when the client asks. Each
//! message has a number, `n`, which is its place among those of all the connections: the replay
//! says nothing before what came before it has been said or heard, so that the end of the
//! program is not reported while the program is still being looked at in another connection.

mod support;

use std::collections::{BTreeSet, HashMap};
use std::io::{BufReader, PipeWriter, Write as _, pipe};
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};

use serde_json::{Value, json};
use support::{Options, SCENARIOS, Scenario, attach_and_pause, node_attach_and_pause};
use vireo_dap::{Client, Events};
use vireo_lsp::{Frame, encode_frame, read_frame};

/// Where the sample programs are on the machine that replays.
const WORK: &str = "/work";

struct Recorded {
    sent: bool,
    /// Its place among the messages of the session, when the recording says.
    n: Option<u64>,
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
                n: entry["n"].as_u64(),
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

/// Which messages of a session have been said or heard, so that none is said before those that
/// came before it.
#[derive(Default)]
struct Clock {
    /// The first message that is not done, and those after it that are.
    done: Mutex<(u64, BTreeSet<u64>)>,
    changed: Condvar,
}

impl Clock {
    fn complete(&self, n: u64) {
        let (first, later) = &mut *self.done.lock().expect("the clock");
        later.insert(n);
        while later.remove(first) {
            *first += 1;
        }
        self.changed.notify_all();
    }

    /// Waits until everything before the message `n` is done.
    fn wait_for(&self, n: u64) {
        let mut done = self.done.lock().expect("the clock");
        while done.0 < n {
            done = self.changed.wait(done).expect("the clock");
        }
    }
}

/// What the connections of a replayed session have in common.
#[derive(Default)]
struct Session {
    /// How many children have been opened.
    opened: AtomicUsize,
    clock: Clock,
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
    fn emit_from(&mut self, recorded: &[Recorded], at: usize, clock: &Clock) {
        for entry in recorded[at..].iter().take_while(|entry| !entry.sent) {
            if let Some(n) = entry.n {
                clock.wait_for(n);
            }
            let text = entry.message.to_string().replace("${WORK}", WORK);
            let message = serde_json::from_str(&text).expect("a message");
            self.send(message);
            if let Some(n) = entry.n {
                clock.complete(n);
            }
        }
    }
}

/// Starts an adapter that replays the transcript `name`, and connects a client to it.
fn replay(name: &str) -> (Client, Events) {
    replay_connection(name, name, &Arc::new(Session::default()))
}

/// Starts an adapter that replays the transcript `file`, which is a connection of the session
/// `name`.
fn replay_connection(name: &str, file: &str, session: &Arc<Session>) -> (Client, Events) {
    let recorded = load(file);
    let shared = Arc::clone(session);
    let (client_in, writer) = pipe().expect("a pipe");
    let (reader, client_out) = pipe().expect("a pipe");
    let thread_name = file.to_owned();
    std::thread::spawn(move || {
        let mut adapter = Adapter {
            writer,
            seq: 0,
            seqs: HashMap::new(),
        };
        let mut reader = BufReader::new(reader);
        let mut used = vec![false; recorded.len()];
        adapter.emit_from(&recorded, 0, &shared.clock);
        while let Ok(Frame::Message(body)) = read_frame(&mut reader) {
            let request: Value = serde_json::from_slice(&body).expect("a request");
            let command = request["command"].as_str().unwrap_or_default().to_owned();
            // What the client says to a request of the adapter is a message of the recording as
            // well: what the adapter said next waited for it.
            let found = recorded.iter().enumerate().position(|(at, entry)| {
                entry.sent
                    && !used[at]
                    && entry.message["type"] == request["type"]
                    && entry.message["command"] == command.as_str()
            });
            let Some(at) = found else {
                if command == "cancel" {
                    continue;
                }
                panic!(
                    "{thread_name}: the client sent {command}, which the recording does not have"
                );
            };
            used[at] = true;
            let sent = &recorded[at].message;
            assert_eq!(
                normalized(&request["arguments"]),
                normalized(&sent["arguments"]),
                "{thread_name}: the arguments of {command}"
            );
            adapter.seqs.insert(
                sent["seq"].as_i64().unwrap_or_default(),
                request["seq"].as_i64().unwrap_or_default(),
            );
            if let Some(n) = recorded[at].n {
                shared.clock.complete(n);
            }
            adapter.emit_from(&recorded, at + 1, &shared.clock);
            if command == "disconnect" {
                return;
            }
        }
    });
    let (client, events) =
        Client::connect("replay", client_in, client_out, None).expect("a client");
    let (root, session) = (name.to_owned(), Arc::clone(session));
    client.set_opener(Arc::new(move |_| {
        let number = session.opened.fetch_add(1, Ordering::SeqCst) + 1;
        Ok(replay_connection(
            &root,
            &format!("{root}.child{number}"),
            &session,
        ))
    }));
    (client, events)
}

#[test]
fn every_recorded_session_replays_to_the_end() {
    for Scenario { name, plan, drive } in SCENARIOS {
        let run = support::Run::begin_with(replay(name), plan(Path::new(WORK)), Options::default());
        drive(run, Path::new(WORK));
    }
}

#[test]
fn attaching_to_a_program_that_waits_is_replayed() {
    let mut run = attach_and_pause(replay("debugpy-attach"), Path::new(WORK));
    run.root.close(false);
    run.until(|event| matches!(event, vireo_dap::Event::AdapterExited { .. }));
}

#[test]
fn attaching_to_a_node_program_through_its_inspector_is_replayed() {
    let mut run = node_attach_and_pause(
        replay("jsdebug-attach"),
        Path::new(WORK),
        Options::default(),
    );
    run.root.close(false);
    run.until(|event| matches!(event, vireo_dap::Event::AdapterExited { .. }));
}
