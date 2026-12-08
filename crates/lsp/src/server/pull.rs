//! Diagnostics the client asks for.
//!
//! Most servers publish the diagnostics of a document when they have them. Some, the native
//! TypeScript among them, only answer `textDocument/diagnostic`, and say that something may have
//! changed with `workspace/diagnostic/refresh`. For those the client asks again after each change
//! to a document and each refresh, and reports the answer as the diagnostics a server would have
//! published.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use lsp_types::{Diagnostic, Uri};
use serde_json::{Value, json};

use super::{Emit, ServerEvent, lock};
use crate::LspError;
use crate::transport::Transport;

/// Where a document is in being asked about.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Stage {
    /// Nothing is being asked.
    Idle,
    /// A request is out.
    Running,
    /// A request is out and the document changed since: the answer is stale, and one more
    /// request follows it.
    Behind,
}

struct Document {
    uri: Uri,
    /// The version of the text the next request is about.
    version: i32,
    stage: Stage,
}

/// The documents that are asked about, and the connection to ask over.
pub(super) struct Pull {
    transport: OnceLock<Transport>,
    emit: Emit,
    /// Whether the server said it answers `textDocument/diagnostic`.
    enabled: AtomicBool,
    documents: Mutex<HashMap<String, Document>>,
}

impl Pull {
    pub(super) fn new(emit: Emit) -> Arc<Self> {
        Arc::new(Self {
            transport: OnceLock::new(),
            emit,
            enabled: AtomicBool::new(false),
            documents: Mutex::new(HashMap::new()),
        })
    }

    /// The connection the requests go over, which exists only after the handler that asks for
    /// refreshes does.
    pub(super) fn attach(&self, transport: Transport) {
        let _ = self.transport.set(transport);
    }

    /// The server answers `textDocument/diagnostic`: from now on documents are asked about.
    pub(super) fn enable(&self) {
        self.enabled.store(true, Ordering::Release);
    }

    /// The document is open or changed to `version`, or saved when `version` is `None`.
    pub(super) fn document(self: &Arc<Self>, uri: &Uri, version: Option<i32>) {
        if !self.enabled.load(Ordering::Acquire) {
            return;
        }
        {
            let mut documents = lock(&self.documents);
            let document = documents
                .entry(uri.as_str().to_owned())
                .or_insert_with(|| Document {
                    uri: uri.clone(),
                    version: version.unwrap_or(1),
                    stage: Stage::Idle,
                });
            if let Some(version) = version {
                document.version = version;
            }
        }
        self.ask(uri);
    }

    /// The document is closed, and is no longer asked about.
    pub(super) fn forget(&self, uri: &Uri) {
        lock(&self.documents).remove(uri.as_str());
    }

    /// The server says what it knows of every document may have changed.
    pub(super) fn refresh(self: &Arc<Self>) {
        if !self.enabled.load(Ordering::Acquire) {
            return;
        }
        let uris: Vec<Uri> = lock(&self.documents)
            .values()
            .map(|document| document.uri.clone())
            .collect();
        for uri in &uris {
            self.ask(uri);
        }
    }

    /// Asks about `uri`, unless a request about it is out already, which is asked again when
    /// it is answered.
    fn ask(self: &Arc<Self>, uri: &Uri) {
        let Some(transport) = self.transport.get() else {
            return;
        };
        let version = {
            let mut documents = lock(&self.documents);
            let Some(document) = documents.get_mut(uri.as_str()) else {
                return;
            };
            if document.stage != Stage::Idle {
                document.stage = Stage::Behind;
                return;
            }
            document.stage = Stage::Running;
            document.version
        };
        let this = Arc::clone(self);
        let answered = uri.clone();
        transport.request(
            "textDocument/diagnostic",
            json!({"textDocument": {"uri": uri.as_str()}}),
            Box::new(move |result| this.answered(&answered, version, result)),
        );
    }

    fn answered(self: &Arc<Self>, uri: &Uri, version: i32, result: Result<Value, LspError>) {
        let stale = result.as_ref().is_err_and(LspError::is_stale);
        let behind = {
            let mut documents = lock(&self.documents);
            let Some(document) = documents.get_mut(uri.as_str()) else {
                return;
            };
            let behind = document.stage == Stage::Behind;
            document.stage = Stage::Idle;
            behind
        };
        // The text changed under the request, so what it says is of a text that is gone.
        if !behind && let Some(diagnostics) = result.ok().as_ref().and_then(report) {
            self.emit.send(ServerEvent::Diagnostics {
                uri: uri.clone(),
                version: Some(version),
                diagnostics,
            });
        }
        if behind || stale {
            self.ask(uri);
        }
    }
}

/// The diagnostics of a full report, `None` for any other answer.
fn report(answer: &Value) -> Option<Vec<Diagnostic>> {
    if answer.get("kind")?.as_str()? != "full" {
        return None;
    }
    serde_json::from_value(answer.get("items")?.clone()).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_full_report_has_the_diagnostics_and_an_unchanged_one_has_none() {
        let full = json!({
            "kind": "full",
            "items": [{
                "range": {
                    "start": {"line": 1, "character": 0},
                    "end": {"line": 1, "character": 4},
                },
                "message": "Type 'number' is not assignable to type 'string'.",
            }],
        });
        let items = report(&full).expect("a full report");
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].range.start.line, 1);
        assert_eq!(
            report(&json!({"kind": "full", "items": []})),
            Some(Vec::new())
        );
        assert_eq!(report(&json!({"kind": "unchanged", "resultId": "1"})), None);
        assert_eq!(report(&Value::Null), None);
    }
}
