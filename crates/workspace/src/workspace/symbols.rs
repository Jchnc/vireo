//! Going to a symbol: in the open file, from the language server's outline,
//! and anywhere in the workspace, from its symbol search.

use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;

use futures::future::join_all;
use vireo_editor_view::EditorView;
use vireo_lsp::lsp_types::OneOf;
use vireo_lsp::{LanguageServer, PositionEncoding, Symbol, path_from_uri};
use vireo_ui::gpui::component::WindowExt as _;
use vireo_ui::gpui::component::notification::Notification;
use vireo_ui::gpui::{Context, Entity, WeakEntity, Window};

use super::Workspace;
use super::lsp::lsp_range_to_offsets;
use super::remote::QuickInputHooks;
use crate::actions::{GoToSymbolInFile, GoToSymbolInWorkspace};
use crate::go_to::{GoTo, WorkspaceEntry, describe};
use crate::quick_input::{QuickInputOptions, QuickItem};

/// Whether a server capability is switched on.
pub(super) fn offered<T>(provider: Option<&OneOf<bool, T>>) -> bool {
    !matches!(provider, None | Some(OneOf::Left(false)))
}

impl Workspace {
    /// Lists the symbols of the active file and moves to the chosen one.
    pub(super) fn go_to_symbol_in_file(
        &mut self,
        _: &GoToSymbolInFile,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(editor) = self.active_editor().cloned() else {
            return;
        };
        self.lsp_changed(&editor, cx);
        let server = self.document_server(&editor).filter(|(_, server)| {
            server
                .capabilities()
                .is_none_or(|capabilities| offered(capabilities.document_symbol_provider.as_ref()))
        });
        let Some((path, server)) = server else {
            window.push_notification(
                Notification::warning("No language server lists the symbols of this file."),
                cx,
            );
            return;
        };
        let request = server.document_symbols(&path);
        let encoding = server.position_encoding();
        cx.spawn_in(window, async move |this, cx| {
            let symbols = request.await.unwrap_or_else(|err| {
                tracing::debug!("document symbols failed: {err}");
                Vec::new()
            });
            let _ = this.update_in(cx, |this, window, cx| {
                this.choose_symbol_in_file(&editor, &symbols, encoding, None, window, cx);
            });
        })
        .detach();
    }

    /// Shows the symbols of `editor`'s file, starting on `highlighted`.
    /// Moving through the list scrolls the editor to each one; Escape goes
    /// back to where it was.
    pub(super) fn choose_symbol_in_file(
        &mut self,
        editor: &Entity<EditorView>,
        symbols: &[Symbol],
        encoding: PositionEncoding,
        highlighted: Option<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if symbols.is_empty() {
            window.push_notification(Notification::info("No symbols in this file."), cx);
            return;
        }
        let view = editor.read(cx);
        let rope = view.editor().buffer().rope();
        let targets: Rc<[usize]> = symbols
            .iter()
            .map(|symbol| lsp_range_to_offsets(rope, symbol.range, encoding).start)
            .collect();
        let before = (view.editor().selections().newest().range(), view.top_line());
        let items = symbols
            .iter()
            .map(|symbol| QuickItem {
                label: symbol.name.clone().into(),
                detail: describe(symbol.kind, symbol.container.as_deref()).into(),
                ..QuickItem::default()
            })
            .collect();
        let options = QuickInputOptions {
            placeholder: "Go to symbol in file".into(),
            items,
            empty_text: Some("No matching symbols".into()),
            highlighted,
            ..QuickInputOptions::default()
        };

        let moved = Rc::new(Cell::new(false));
        let hooks = QuickInputHooks {
            highlighted: Some(Box::new({
                let (editor, targets, moved) =
                    (editor.clone(), Rc::clone(&targets), Rc::clone(&moved));
                move |_, index, window, cx| {
                    if let Some(&offset) = targets.get(index) {
                        moved.set(true);
                        editor.update(cx, |view, cx| view.select_range(offset..offset, window, cx));
                    }
                }
            })),
            dismissed: Some(Box::new({
                let editor = editor.clone();
                move |_, window, cx| {
                    if moved.get() {
                        let (selection, top_line) = before;
                        editor.update(cx, |view, cx| {
                            view.select_range(selection, window, cx);
                            view.scroll_to_line(top_line, cx);
                        });
                    }
                }
            })),
            ..QuickInputHooks::default()
        };
        let editor = editor.clone();
        self.show_quick_input_full(
            options,
            window,
            cx,
            move |_, _, item, _, window, cx| {
                if let Some(&offset) = item.and_then(|index| targets.get(index)) {
                    editor.update(cx, |view, cx| view.select_range(offset..offset, window, cx));
                }
            },
            hooks,
        );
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
