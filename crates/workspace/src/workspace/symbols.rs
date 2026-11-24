//! Going to a symbol: in the open file, and anywhere in the workspace from
//! the language servers' symbol search, both through the go-to picker.

use std::sync::Arc;

use futures::future::join_all;
use vireo_lsp::lsp_types::OneOf;
use vireo_lsp::{LanguageServer, PositionEncoding, Symbol, path_from_uri};
use vireo_ui::gpui::{Context, WeakEntity, Window};

use super::Workspace;
use crate::actions::{GoToSymbolInFile, GoToSymbolInWorkspace};
use crate::go_to::{GoTo, WorkspaceEntry};

/// Whether a server capability is switched on.
pub(super) fn offered<T>(provider: Option<&OneOf<bool, T>>) -> bool {
    !matches!(provider, None | Some(OneOf::Left(false)))
}

impl Workspace {
    /// Opens the go-to picker asking for the symbols of the active file.
    pub(super) fn go_to_symbol_in_file(
        &mut self,
        _: &GoToSymbolInFile,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.show_go_to("@".to_owned(), window, cx);
    }

    /// Opens the go-to picker asking for the symbols of the workspace.
    pub(super) fn go_to_symbol_in_workspace(
        &mut self,
        _: &GoToSymbolInWorkspace,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.show_go_to("#".to_owned(), window, cx);
    }

    /// The running language servers that can list the symbols of the
    /// workspace.
    pub(super) fn workspace_symbol_servers(&self) -> Vec<Arc<LanguageServer>> {
        self.running_servers()
            .into_iter()
            .filter(|server| {
                server.capabilities().is_none_or(|capabilities| {
                    offered(capabilities.workspace_symbol_provider.as_ref())
                })
            })
            .collect()
    }

    /// Asks the language servers for the symbols matching `query` and gives
    /// the answer to `picker`. The request is held by the picker, which
    /// drops it when it asks for something newer.
    pub(super) fn search_workspace_symbols(
        &mut self,
        picker: &WeakEntity<GoTo>,
        query: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let servers = self.workspace_symbol_servers();
        let target = picker.clone();
        let task = cx.spawn_in(window, async move |this, cx| {
            let answers = join_all(servers.iter().map(|server| {
                let request = server.workspace_symbols(&query);
                let encoding = server.position_encoding();
                async move { (request.await, encoding) }
            }))
            .await;
            let mut symbols: Vec<(Symbol, PositionEncoding)> = Vec::new();
            for (answer, encoding) in answers {
                match answer {
                    Ok(list) => symbols.extend(list.into_iter().map(|symbol| (symbol, encoding))),
                    Err(err) => tracing::debug!("workspace symbols failed: {err}"),
                }
            }
            let Ok(entries) = this.update(cx, |this, _| this.workspace_entries(symbols)) else {
                return;
            };
            let _ = target.update(cx, |picker, cx| {
                picker.set_workspace_symbols(&query, entries, cx);
            });
        });
        let _ = picker.update(cx, |picker, _| picker.hold_lookup(task));
    }

    /// The picker's entries for symbols found in the workspace, with where
    /// each one is.
    fn workspace_entries(&self, symbols: Vec<(Symbol, PositionEncoding)>) -> Vec<WorkspaceEntry> {
        symbols
            .into_iter()
            .filter_map(|(symbol, encoding)| {
                let path = path_from_uri(&symbol.uri)?;
                let place = self
                    .relative_to_project(&path)
                    .unwrap_or_else(|| path.display().to_string());
                Some(WorkspaceEntry {
                    name: symbol.name.into(),
                    kind: symbol.kind,
                    place: place.into(),
                    path,
                    range: symbol.range,
                    encoding,
                })
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unannounced_features_are_still_tried() {
        assert!(offered(Some(&OneOf::<bool, ()>::Left(true))));
        assert!(offered(Some(&OneOf::<bool, ()>::Right(()))));
        assert!(!offered(Some(&OneOf::<bool, ()>::Left(false))));
        assert!(!offered::<()>(None));
    }
}
