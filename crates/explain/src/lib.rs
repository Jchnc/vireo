//! Explanations of the codes that diagnostics carry.
//!
//! A diagnostic such as `E0425` or `clippy::needless_pass_by_value` names a rule that its tool
//! documents. [`explain`] asks each source it knows in turn, [`PROVIDERS`], and the first that
//! recognizes the code answers. The answer is the text the tools on this machine print for the
//! code, or, where they cannot, a page that documents it or a web search for it. Nothing is
//! fetched: the pages are opened by the caller, in the browser, when the user asks.
//!
//! Adding a source means writing a [`Provider`] and listing it in [`PROVIDERS`] before the
//! sources that accept anything.

#![warn(missing_docs)]

mod cache;
mod pages;
mod run;
mod rust;
mod text;
mod tool;

pub use cache::Cache;
pub use pages::{LinkedPage, WebSearch};
pub use run::{Output, Process, RunError, Runner};
pub use rust::{ClippyLints, RustcErrors, docs_page};

/// A diagnostic to explain, as its tool reported it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Subject {
    /// What the tool said.
    pub message: String,
    /// The tool that said it, such as `rustc` or `clippy`.
    pub source: Option<String>,
    /// The tool's code for it, such as `E0308`.
    pub code: Option<String>,
    /// A page that documents the code, when the tool linked one.
    pub docs_url: Option<String>,
}

impl Subject {
    /// What to call the explanation: the code, or a plain word without one.
    #[must_use]
    pub fn title(&self) -> &str {
        self.code.as_deref().unwrap_or("Diagnostic")
    }
}

/// Where the text of an explanation came from, which tells how far to trust it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Origin {
    /// What a tool installed here printed for the code; holds the command.
    Tool(String),
    /// Nothing is known beyond a page that documents the code.
    Page,
    /// Nothing is known beyond the diagnostic itself.
    Nothing,
}

/// What is known about a diagnostic.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Explanation {
    /// What the explanation is about, such as `E0425`.
    pub title: String,
    /// Where the text came from.
    pub origin: Origin,
    /// The explanation as Markdown; code blocks name their language.
    pub markdown: String,
    /// A page with the full documentation, when one is known.
    pub docs_url: Option<String>,
    /// A web search for the diagnostic, which is always possible.
    pub search_url: String,
}

impl Explanation {
    /// An explanation of `subject`, with the search for it filled in.
    fn new(
        subject: &Subject,
        origin: Origin,
        markdown: impl Into<String>,
        docs_url: Option<String>,
    ) -> Self {
        Self {
            title: subject.title().to_owned(),
            origin,
            markdown: markdown.into(),
            docs_url,
            search_url: text::search_url(subject),
        }
    }
}

/// What a source may use to answer.
#[derive(Clone, Copy)]
pub struct Env<'a> {
    /// Runs the tools installed on the machine.
    pub runner: &'a dyn Runner,
    /// Keeps what the tools printed, so that asking again is instant.
    pub cache: &'a Cache,
}

/// One place that knows what some codes mean.
pub trait Provider: Sync {
    /// Explains `subject`, or `None` when this source does not know its code.
    fn explain(&self, subject: &Subject, env: Env<'_>) -> Option<Explanation>;
}

/// The sources, asked in this order.
pub static PROVIDERS: [&dyn Provider; 4] = [&RustcErrors, &ClippyLints, &LinkedPage, &WebSearch];

/// Explains `subject` with the first source that knows it. Runs tools, so it waits for them:
/// call it off the interface thread.
#[must_use]
pub fn explain(subject: &Subject, env: Env<'_>) -> Explanation {
    PROVIDERS
        .iter()
        .find_map(|provider| provider.explain(subject, env))
        .unwrap_or_else(|| {
            // `WebSearch` takes anything; this keeps the answer total if it is ever unlisted.
            Explanation::new(subject, Origin::Nothing, String::new(), None)
        })
}

#[cfg(test)]
mod tests;
