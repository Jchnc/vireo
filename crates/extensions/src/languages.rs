//! Language features written in Luau: the providers a script registers with
//! `vireo.languages.register_*`, which the interface asks while a document is edited.
//!
//! A provider runs on its extension's thread. Every request carries a deadline, counted from the
//! moment it was made, and a cancellation the interface raises when the answer is no longer
//! wanted, because the document changed or another request replaced it. A request that waits in
//! the queue past either is dropped without running, so a slow provider never makes later ones
//! late and never makes the interface wait: the interface stops waiting at the deadline too.

mod kind;
mod results;
mod snippets;

use std::sync::RwLock;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, PoisonError};
use std::time::Duration;

use futures::channel::oneshot;
use ropey::Rope;

pub use self::kind::{ProviderKind, Selector};
pub(crate) use self::results::parse_diagnostics;
pub use self::results::{
    CodeAction, CompletionItem, CompletionList, DiagnosticFix, DiagnosticSeverity, DocumentSymbol,
    ExtensionDiagnostic, Fold, Hint, HintKind, ItemKind, Lens, Location, Provided, Signature, Span,
    SymbolKind,
};
pub use self::snippets::{Snippet, SnippetSet, parse_snippets};
use crate::snapshot::Position;

/// The shortest and the longest time a provider may ask for with `timeout_ms`.
pub const TIMEOUT_RANGE_MS: (u64, u64) = (50, 10_000);

/// A provider an extension registered, as the interface sees it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProviderInfo {
    /// Id of the extension.
    pub extension: String,
    /// Names the provider among those of the extension.
    pub id: u64,
    /// What it provides.
    pub kind: ProviderKind,
    /// Characters whose typing asks it for completions or the signature of a call.
    pub triggers: Vec<char>,
    /// How long a request has, from the moment it is made.
    pub deadline: Duration,
    /// For inline completions: whether typing asks it, after a pause of `delay`, in place of
    /// the person asking with a key.
    pub typing: bool,
    /// The pause after typing before an inline completion is asked for.
    pub delay: Duration,
}

/// The document a request is about, as it was when the request was made.
#[derive(Debug, Clone)]
pub struct Document {
    /// Path of the file, when it has one.
    pub path: Option<String>,
    /// Language of the file as Vireo names it.
    pub language: Option<String>,
    /// Changes whenever the text does.
    pub version: u64,
    /// The text; a shared rope, not a copy.
    pub text: Rope,
}

/// What a provider is asked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Query {
    /// About the whole document: its symbols, lenses, folds or formatting.
    Document,
    /// About the word at a place: a hover, a definition, references or signature help.
    Position(Position),
    /// Completions at a place; `trigger` is the character just typed, when that prompted them.
    Completion {
        /// The cursor.
        position: Position,
        /// What was typed.
        trigger: Option<char>,
    },
    /// About a stretch of the text: code actions, inlay hints or formatting that range.
    Range {
        /// Where it starts.
        from: Position,
        /// Where it ends.
        to: Position,
    },
    /// A suggestion to show after the cursor; `automatic` when typing asked, `false` when the
    /// person asked for it with a key.
    Inline {
        /// The cursor.
        position: Position,
        /// Whether typing, and not a key, asked.
        automatic: bool,
    },
}

/// Raises, from any thread, that the answer to a request is no longer wanted.
#[derive(Debug, Clone, Default)]
pub struct Cancel(Arc<AtomicBool>);

impl Cancel {
    /// A request that is wanted.
    pub fn new() -> Self {
        Self::default()
    }

    /// Says the answer is no longer wanted.
    pub fn cancel(&self) {
        self.0.store(true, Ordering::Relaxed);
    }

    /// Whether the answer is no longer wanted.
    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::Relaxed)
    }
}

/// A [`Cancel`] raised when this is dropped: keeping it alongside the task that waits for the
/// answer cancels the request when the task is replaced or dropped.
#[derive(Debug, Default)]
pub struct CancelOnDrop(Cancel);

impl CancelOnDrop {
    /// A request that is wanted until this is dropped.
    pub fn new() -> Self {
        Self::default()
    }

    /// The handle to give the request.
    pub fn handle(&self) -> Cancel {
        self.0.clone()
    }
}

impl Drop for CancelOnDrop {
    fn drop(&mut self) {
        self.0.cancel();
    }
}

/// A question for a provider.
#[derive(Debug, Clone)]
pub struct ProviderRequest {
    /// What the question is about.
    pub document: Document,
    /// What is asked of it.
    pub query: Query,
    /// Whether the answer is still wanted.
    pub cancel: Cancel,
    /// Formatting only: the width of a tab and whether it is spaces.
    pub indentation: Option<(u32, bool)>,
}

/// An answer on its way. The sender is dropped without answering when the extension is gone, the
/// request was cancelled or it ran out of time; the interface should stop waiting at `deadline`
/// whatever happens, since the extension may be busy with something else.
#[derive(Debug)]
pub struct Provision {
    /// Resolves with the answer, or an error describing what is wrong with the provider.
    pub answer: oneshot::Receiver<Result<Provided, String>>,
    /// How long the request has.
    pub deadline: Duration,
}

struct Entry {
    info: ProviderInfo,
    selector: Selector,
}

/// The providers of every running extension. Read by the interface to find who to ask, and
/// written by extension threads when their scripts register.
#[derive(Default)]
pub(crate) struct Providers {
    entries: RwLock<Vec<Entry>>,
    /// The kinds with at least one provider, so the interface can skip the lookup.
    kinds: AtomicU32,
}

impl Providers {
    pub(crate) fn add(&self, info: ProviderInfo, selector: Selector) {
        let mut entries = self.entries.write().unwrap_or_else(PoisonError::into_inner);
        entries.push(Entry { info, selector });
        Self::publish(&entries, &self.kinds);
    }

    /// Forgets what `extension` registered.
    pub(crate) fn remove(&self, extension: &str) {
        let mut entries = self.entries.write().unwrap_or_else(PoisonError::into_inner);
        entries.retain(|entry| entry.info.extension != extension);
        Self::publish(&entries, &self.kinds);
    }

    fn publish(entries: &[Entry], kinds: &AtomicU32) {
        let mask = entries
            .iter()
            .fold(0, |mask, entry| mask | entry.info.kind.bit());
        kinds.store(mask, Ordering::Release);
    }

    /// What `extension` provides, each kind with what it is for in words.
    pub(crate) fn of(&self, extension: &str) -> Vec<(ProviderKind, String)> {
        self.entries
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .filter(|entry| entry.info.extension == extension)
            .map(|entry| (entry.info.kind, entry.selector.describe().to_owned()))
            .collect()
    }

    pub(crate) fn any(&self, kind: ProviderKind) -> bool {
        self.kinds.load(Ordering::Acquire) & kind.bit() != 0
    }

    pub(crate) fn find(
        &self,
        kind: ProviderKind,
        language: Option<&str>,
        path: Option<&str>,
    ) -> Vec<ProviderInfo> {
        if !self.any(kind) {
            return Vec::new();
        }
        self.entries
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .filter(|entry| entry.info.kind == kind && entry.selector.matches(language, path))
            .map(|entry| entry.info.clone())
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn info(extension: &str, kind: ProviderKind) -> ProviderInfo {
        ProviderInfo {
            extension: extension.to_owned(),
            id: 1,
            kind,
            triggers: Vec::new(),
            deadline: kind.deadline(),
            typing: false,
            delay: Duration::ZERO,
        }
    }

    fn selector(language: &str) -> Selector {
        Selector::new(&[language.to_owned()], &[]).unwrap()
    }

    #[test]
    fn providers_are_found_by_kind_and_document() {
        let providers = Providers::default();
        providers.add(info("a.one", ProviderKind::Hover), selector("markdown"));
        providers.add(info("a.two", ProviderKind::Hover), selector("rust"));
        providers.add(info("a.one", ProviderKind::Folding), selector("markdown"));

        assert!(providers.any(ProviderKind::Hover));
        assert!(!providers.any(ProviderKind::Completion));
        let found = providers.find(ProviderKind::Hover, Some("Markdown"), None);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].extension, "a.one");
        let none = providers.find(ProviderKind::Completion, Some("Markdown"), None);
        assert_eq!(none, []);
    }

    #[test]
    fn removing_an_extension_forgets_its_providers() {
        let providers = Providers::default();
        providers.add(info("a.one", ProviderKind::Hover), selector("markdown"));
        providers.add(info("a.two", ProviderKind::Folding), selector("markdown"));
        providers.remove("a.one");
        assert!(!providers.any(ProviderKind::Hover));
        assert!(providers.any(ProviderKind::Folding));
    }

    #[test]
    fn dropping_the_guard_cancels_what_it_handed_out() {
        let guard = CancelOnDrop::new();
        let handle = guard.handle();
        assert!(!handle.is_cancelled());
        drop(guard);
        assert!(handle.is_cancelled());
    }
}
