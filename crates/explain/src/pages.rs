//! The sources that know no text of their own: a page the tool linked, and a web search.

use crate::{Env, Explanation, Origin, Provider, Subject};

/// A code whose tool linked a page that documents it, as language servers do with
/// `codeDescription`.
#[derive(Debug, Clone, Copy)]
pub struct LinkedPage;

impl Provider for LinkedPage {
    fn explain(&self, subject: &Subject, _: Env<'_>) -> Option<Explanation> {
        let url = subject.docs_url.clone()?;
        let by = subject
            .source
            .as_deref()
            .map_or_else(|| "The tool".to_owned(), |source| format!("`{source}`"));
        let name = subject
            .code
            .as_deref()
            .map_or_else(|| "this diagnostic".to_owned(), |code| format!("`{code}`"));
        Some(Explanation::new(
            subject,
            Origin::Page,
            format!(
                "{by} documents {name} on a page of its own. It is not kept on this machine, so \
                 it opens in the browser."
            ),
            Some(url),
        ))
    }
}

/// The last resort, which takes any diagnostic: a web search for it.
#[derive(Debug, Clone, Copy)]
pub struct WebSearch;

impl Provider for WebSearch {
    fn explain(&self, subject: &Subject, _: Env<'_>) -> Option<Explanation> {
        Some(Explanation::new(
            subject,
            Origin::Nothing,
            "No explanation of this diagnostic is available on this machine. Searching the web \
             for its code and message is the quickest way to find what others made of it.",
            None,
        ))
    }
}
