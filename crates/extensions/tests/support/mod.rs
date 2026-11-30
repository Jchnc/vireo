//! Shared by the integration tests: a host whose requests are collected,
//! and extensions written to a temporary folder.
#![allow(dead_code, clippy::unwrap_used)]

use std::fs;
use std::path::Path;
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use vireo_extensions::{Extension, Host, Limits, Request};

pub const WAIT: Duration = Duration::from_secs(20);

/// Requests received from extension threads, with the thread that sent each.
#[derive(Default)]
pub struct Collector {
    pub seen: Mutex<Vec<(Request, Option<String>)>>,
    pub changed: Condvar,
}

impl Collector {
    pub fn push(&self, request: Request) {
        let thread = thread::current().name().map(str::to_owned);
        self.seen.lock().unwrap().push((request, thread));
        self.changed.notify_all();
    }

    pub fn requests(&self) -> Vec<Request> {
        self.seen
            .lock()
            .unwrap()
            .iter()
            .map(|(request, _)| request.clone())
            .collect()
    }

    /// Blocks until `count` requests satisfying `keep` have arrived.
    pub fn wait_for(&self, count: usize, keep: impl Fn(&Request) -> bool) -> Vec<Request> {
        let deadline = Instant::now() + WAIT;
        let mut seen = self.seen.lock().unwrap();
        loop {
            let matching: Vec<Request> = seen
                .iter()
                .map(|(request, _)| request)
                .filter(|request| keep(request))
                .cloned()
                .collect();
            if matching.len() >= count {
                return matching;
            }
            let left = deadline.saturating_duration_since(Instant::now());
            assert!(
                !left.is_zero(),
                "timed out waiting for {count} requests; got {:?}",
                seen.iter().map(|(request, _)| request).collect::<Vec<_>>()
            );
            seen = self.changed.wait_timeout(seen, left).unwrap().0;
        }
    }

    pub fn wait_messages(&self, count: usize) -> Vec<String> {
        self.wait_for(count, |request| {
            matches!(request, Request::ShowMessage { .. })
        })
        .into_iter()
        .map(|request| match request {
            Request::ShowMessage { text, .. } => text,
            _ => unreachable!(),
        })
        .collect()
    }

    pub fn wait_error(&self) -> String {
        match self
            .wait_for(1, |request| matches!(request, Request::ScriptError { .. }))
            .remove(0)
        {
            Request::ScriptError { message, .. } => message,
            _ => unreachable!(),
        }
    }
}

pub fn host(limits: Limits) -> (Host, Arc<Collector>) {
    let collector = Arc::new(Collector::default());
    let sink = Arc::clone(&collector);
    (
        Host::with_limits(move |request| sink.push(request), limits),
        collector,
    )
}

pub fn quick_limits() -> Limits {
    Limits {
        time_budget: Duration::from_millis(300),
        ..Limits::default()
    }
}

/// Writes `<root>/<folder>/extension.toml` and `init.luau` and loads it.
pub fn make(root: &Path, id: &str, manifest_extra: &str, script: &str) -> Extension {
    let dir = root.join(id);
    fs::create_dir_all(&dir).unwrap();
    fs::write(
        dir.join("extension.toml"),
        format!(
            "id = \"{id}\"\nname = \"Test {id}\"\nversion = \"1.0.0\"\nmain = \"init.luau\"\n{manifest_extra}"
        ),
    )
    .unwrap();
    fs::write(dir.join("init.luau"), script).unwrap();
    Extension::load(&dir).unwrap()
}

pub fn command_manifest(id: &str, name: &str) -> String {
    format!("[[commands]]\nid = \"{id}.{name}\"\ntitle = \"{name}\"\n")
}
