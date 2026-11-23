//! Going to a symbol: in the open file, from the language server's outline,
//! and anywhere in the workspace, from its symbol search.

use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use futures::future::join_all;
use vireo_editor_view::EditorView;
use vireo_lsp::lsp_types::{self, OneOf, SymbolKind};
use vireo_lsp::{LanguageServer, PositionEncoding, Symbol, path_from_uri};
use vireo_ui::gpui::component::WindowExt as _;
use vireo_ui::gpui::component::notification::Notification;
use vireo_ui::gpui::{Context, Entity, Task, Window};

use super::Workspace;
use super::lsp::lsp_range_to_offsets;
use super::remote::{QuickInputHooks, TypedHook};
use crate::actions::{GoToSymbolInFile, GoToSymbolInWorkspace};
use crate::quick_input::{QuickInputOptions, QuickItem};

/// How long typing pauses before the workspace is searched.
const SEARCH_DEBOUNCE: Duration = Duration::from_millis(150);

/// Where a symbol found in the workspace is, for opening it once chosen.
#[derive(Clone)]
struct Found {
    path: PathBuf,
    range: lsp_types::Range,
    encoding: PositionEncoding,
}

/// Whether a server capability is switched on.
pub(super) fn offered<T>(provider: Option<&OneOf<bool, T>>) -> bool {
    !matches!(provider, None | Some(OneOf::Left(false)))
}

/// What a symbol is, in a word.
fn kind_label(kind: SymbolKind) -> &'static str {
    match kind {
        SymbolKind::FILE => "file",
        SymbolKind::MODULE => "module",
        SymbolKind::NAMESPACE => "namespace",
        SymbolKind::PACKAGE => "package",
        SymbolKind::CLASS => "class",
        SymbolKind::METHOD => "method",
        SymbolKind::PROPERTY => "property",
        SymbolKind::FIELD => "field",
        SymbolKind::CONSTRUCTOR => "constructor",
        SymbolKind::ENUM => "enum",
        SymbolKind::INTERFACE => "interface",
        SymbolKind::FUNCTION => "function",
        SymbolKind::VARIABLE => "variable",
        SymbolKind::CONSTANT => "constant",
        SymbolKind::STRING => "string",
        SymbolKind::NUMBER => "number",
        SymbolKind::BOOLEAN => "boolean",
        SymbolKind::ARRAY => "array",
        SymbolKind::OBJECT => "object",
        SymbolKind::KEY => "key",
        SymbolKind::NULL => "null",
        SymbolKind::ENUM_MEMBER => "enum member",
        SymbolKind::STRUCT => "struct",
        SymbolKind::EVENT => "event",
        SymbolKind::OPERATOR => "operator",
        SymbolKind::TYPE_PARAMETER => "type parameter",
        _ => "symbol",
    }
}

/// The text after a symbol's name: its kind and where it sits.
fn describe(kind: SymbolKind, place: Option<&str>) -> String {
    match place {
        Some(place) => format!("{} · {place}", kind_label(kind)),
        None => kind_label(kind).to_owned(),
    }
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
            typed: None,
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

    /// Searches the symbols of the whole workspace as the user types, and
    /// opens the chosen one.
    pub(super) fn go_to_symbol_in_workspace(
        &mut self,
        _: &GoToSymbolInWorkspace,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let servers: Vec<Arc<LanguageServer>> = self
            .running_servers()
            .into_iter()
            .filter(|server| {
                server.capabilities().is_none_or(|capabilities| {
                    offered(capabilities.workspace_symbol_provider.as_ref())
                })
            })
            .collect();
        let (placeholder, empty_text) = if servers.is_empty() {
            let none = "No language server is running";
            (none, none)
        } else {
            ("Go to symbol in workspace", "No matching symbols")
        };
        let options = QuickInputOptions {
            placeholder: placeholder.into(),
            empty_text: Some(empty_text.into()),
            live: true,
            ..QuickInputOptions::default()
        };

        let found: Rc<RefCell<Vec<Found>>> = Rc::default();
        let pending: RefCell<Option<Task<()>>> = RefCell::default();
        let searched = Rc::clone(&found);
        let hooks = QuickInputHooks {
            typed: (!servers.is_empty()).then(|| {
                Box::new(
                    move |this: &mut Self,
                          query: &str,
                          window: &mut Window,
                          cx: &mut Context<Self>| {
                        this.search_symbols(&servers, query, &searched, &pending, window, cx);
                    },
                ) as TypedHook
            }),
            ..QuickInputHooks::default()
        };
        self.show_quick_input_full(
            options,
            window,
            cx,
            move |this, _, item, _, window, cx| {
                let chosen = item.and_then(|index| found.borrow().get(index).cloned());
                if let Some(Found {
                    path,
                    range,
                    encoding,
                }) = chosen
                {
                    this.open_lsp_location(&path, range, encoding, window, cx);
                }
            },
            hooks,
        );
    }

    /// Asks `servers` for the symbols matching `query` once typing pauses and
    /// fills the open picker with them. A newer search replaces the one
    /// `pending` holds, so only the latest answer is shown.
    fn search_symbols(
        &mut self,
        servers: &[Arc<LanguageServer>],
        query: &str,
        found: &Rc<RefCell<Vec<Found>>>,
        pending: &RefCell<Option<Task<()>>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(input) = self.quick_input.as_ref().map(|(input, _)| input.clone()) else {
            return;
        };
        let query = query.trim().to_owned();
        if query.is_empty() {
            pending.take();
            found.borrow_mut().clear();
            input.update(cx, |input, cx| input.set_items(Vec::new(), cx));
            return;
        }
        input.update(cx, |input, cx| input.set_empty_text("Searching…", cx));
        let servers = servers.to_vec();
        let found = Rc::clone(found);
        let task = cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(SEARCH_DEBOUNCE).await;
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
            let _ = this.update_in(cx, |this, _, cx| {
                let (items, results) = this.symbol_choices(symbols);
                *found.borrow_mut() = results;
                if let Some((input, _)) = &this.quick_input {
                    input.update(cx, |input, cx| {
                        input.set_empty_text("No matching symbols", cx);
                        input.set_items(items, cx);
                    });
                }
            });
        });
        pending.replace(Some(task));
    }

    /// The picker's rows for symbols found in the workspace, with where each
    /// one is.
    fn symbol_choices(
        &self,
        symbols: Vec<(Symbol, PositionEncoding)>,
    ) -> (Vec<QuickItem>, Vec<Found>) {
        symbols
            .into_iter()
            .filter_map(|(symbol, encoding)| {
                let path = path_from_uri(&symbol.uri)?;
                let place = self
                    .relative_to_project(&path)
                    .unwrap_or_else(|| path.display().to_string());
                let item = QuickItem {
                    label: symbol.name.into(),
                    detail: describe(symbol.kind, Some(&place)).into(),
                    ..QuickItem::default()
                };
                let found = Found {
                    path,
                    range: symbol.range,
                    encoding,
                };
                Some((item, found))
            })
            .unzip()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn symbols_are_described_by_kind_and_place() {
        assert_eq!(describe(SymbolKind::FUNCTION, None), "function");
        assert_eq!(
            describe(SymbolKind::METHOD, Some("Parser")),
            "method · Parser"
        );
        assert_eq!(describe(SymbolKind::ENUM_MEMBER, None), "enum member");
    }

    #[test]
    fn unannounced_features_are_still_tried() {
        assert!(offered(Some(&OneOf::<bool, ()>::Left(true))));
        assert!(offered(Some(&OneOf::<bool, ()>::Right(()))));
        assert!(!offered(Some(&OneOf::<bool, ()>::Left(false))));
        assert!(!offered::<()>(None));
    }
}
