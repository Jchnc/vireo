//! What the breadcrumbs need from the workspace: the symbols of each open
//! file, kept up to date as it is edited, and the pickers the segments open.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use futures::FutureExt as _;
use futures::future::BoxFuture;
use ropey::Rope;
use vireo_editor_core::Point;
use vireo_editor_view::EditorView;
use vireo_extensions::{Position, Provided, ProviderKind, Query, Span};
use vireo_lsp::{PositionEncoding, Symbol, lsp_types};
use vireo_project::{DirEntry, EntryKind, IgnoreCache, list_dir, list_dir_with};
use vireo_ui::gpui::component::WindowExt as _;
use vireo_ui::gpui::{App, AppContext as _, Context, Entity, EntityId, Task, Window};
use vireo_ui::toast::Toast;

use super::Workspace;
use super::ext_language::{Answer, GRACE, Round, offset_at, providers_for};
use super::lsp::lsp_range_to_offsets;
use super::symbols::offered;
use super::tree_outline;
use crate::breadcrumbs::{Entry, Outline};
use crate::quick_input::{QuickInputOptions, QuickItem};

/// How long edits must pause before the symbols are asked for again.
const SETTLE: Duration = Duration::from_millis(300);

/// How long to wait for the syntax tree of a file that is just opened, and how many times.
const TREE_WAIT: Duration = Duration::from_millis(100);
const TREE_TRIES: usize = 50;

/// The symbols of one file as the server last listed them.
struct Cached {
    symbols: Arc<[Symbol]>,
    encoding: PositionEncoding,
    outline: Outline,
}

/// The symbols of every open file with a language server, and the requests
/// that are on their way.
#[derive(Default)]
pub(super) struct Outlines {
    cached: HashMap<EntityId, Cached>,
    pending: HashMap<EntityId, Task<()>>,
}

impl Outlines {
    /// Drops what is known about an editor, and any request for it.
    pub(super) fn forget(&mut self, editor: EntityId) {
        self.cached.remove(&editor);
        self.pending.remove(&editor);
    }

    /// Drops everything.
    pub(super) fn clear(&mut self) {
        self.cached.clear();
        self.pending.clear();
    }

    /// The symbols last listed for `editor`, with the encoding of their
    /// columns.
    pub(super) fn symbols_of(&self, editor: EntityId) -> Option<(Arc<[Symbol]>, PositionEncoding)> {
        let cached = self.cached.get(&editor)?;
        Some((Arc::clone(&cached.symbols), cached.encoding))
    }
}

/// A request for the symbols of a file, with what is needed to read the
/// answer: the text it was made for.
struct Request {
    /// What the language server says, when there is one.
    symbols: BoxFuture<'static, Option<Vec<Symbol>>>,
    /// What providers of extensions say, when there are any.
    round: Option<Round>,
    path: PathBuf,
    encoding: PositionEncoding,
    rope: Rope,
}

/// The symbols providers listed, as symbols of a language server in `rope`, with columns in
/// `encoding`.
fn provided_symbols(
    answers: Vec<Answer>,
    path: &Path,
    rope: &Rope,
    encoding: PositionEncoding,
) -> Vec<Symbol> {
    let Ok(uri) = vireo_lsp::uri_from_path(path) else {
        return Vec::new();
    };
    let place = |at: Position| {
        let offset = offset_at(rope, at);
        let row = rope.byte_to_line(offset);
        let point = Point {
            row,
            column: offset - rope.line_to_byte(row),
        };
        vireo_lsp::lsp_position(rope, point, encoding)
    };
    let span = |span: Span| lsp_types::Range::new(place(span.from), place(span.to));
    answers
        .into_iter()
        .filter_map(|answer| match answer.provided {
            Provided::Symbols(symbols) => Some(symbols),
            _ => None,
        })
        .flatten()
        .map(|symbol| Symbol {
            name: symbol.name,
            kind: symbol_kind(symbol.kind),
            container: symbol.container,
            uri: uri.clone(),
            range: span(symbol.name_span),
            scope: span(symbol.scope),
        })
        .collect()
}

/// The kind of symbol a language server would call `kind`.
fn symbol_kind(kind: vireo_extensions::SymbolKind) -> lsp_types::SymbolKind {
    use lsp_types::SymbolKind as Lsp;
    use vireo_extensions::SymbolKind as Ext;
    match kind {
        Ext::File => Lsp::FILE,
        Ext::Module => Lsp::MODULE,
        Ext::Namespace => Lsp::NAMESPACE,
        Ext::Package => Lsp::PACKAGE,
        Ext::Class => Lsp::CLASS,
        Ext::Method => Lsp::METHOD,
        Ext::Property => Lsp::PROPERTY,
        Ext::Field => Lsp::FIELD,
        Ext::Constructor => Lsp::CONSTRUCTOR,
        Ext::Enum => Lsp::ENUM,
        Ext::Interface => Lsp::INTERFACE,
        Ext::Function => Lsp::FUNCTION,
        Ext::Variable => Lsp::VARIABLE,
        Ext::Constant => Lsp::CONSTANT,
        Ext::String => Lsp::STRING,
        Ext::Number => Lsp::NUMBER,
        Ext::Boolean => Lsp::BOOLEAN,
        Ext::Array => Lsp::ARRAY,
        Ext::Object => Lsp::OBJECT,
        Ext::Key => Lsp::KEY,
        Ext::Null => Lsp::NULL,
        Ext::EnumMember => Lsp::ENUM_MEMBER,
        Ext::Struct => Lsp::STRUCT,
        Ext::Event => Lsp::EVENT,
        Ext::Operator => Lsp::OPERATOR,
        Ext::TypeParameter => Lsp::TYPE_PARAMETER,
    }
}

impl Workspace {
    /// Asks for the symbols of `editor`'s file once edits have paused.
    pub(super) fn schedule_outline(
        &mut self,
        editor: &Entity<EditorView>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let id = self.doc_id(editor);
        // The symbols come from a language server the file has been told about or a provider of an
        // extension, or else from the outline query of the file's language.
        let served = self.document_server(editor).is_some()
            || !providers_for(ProviderKind::Symbols, editor, cx).is_empty();
        let from_tree = !served
            && editor
                .read(cx)
                .language()
                .is_some_and(|language| language.has_outline());
        if !self.window_settings.editor.breadcrumbs || !(served || from_tree) {
            self.outlines.forget(id);
            return;
        }
        let editor = editor.clone();
        let task = cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(SETTLE).await;
            if from_tree {
                // The tree of a file that was just opened is on its way.
                for _ in 0..TREE_TRIES {
                    let found = this.update(cx, |this, cx| this.cache_tree_outline(&editor, cx));
                    if found.unwrap_or(true) {
                        return;
                    }
                    cx.background_executor().timer(TREE_WAIT).await;
                }
                return;
            }
            let Ok(Some(request)) =
                this.update_in(cx, |this, _, cx| this.request_outline(&editor, cx))
            else {
                let _ = this.update(cx, |this, cx| {
                    this.outlines.forget(id);
                    cx.notify();
                });
                return;
            };
            let listed = request.symbols.await;
            let collected =
                Round::gather(request.round, Some(GRACE), cx.background_executor()).await;
            let _ = this.update(cx, |this, cx| {
                let mut symbols = listed.unwrap_or_default();
                symbols.extend(provided_symbols(
                    collected.into_answers(cx),
                    &request.path,
                    &request.rope,
                    request.encoding,
                ));
                this.outlines.pending.remove(&id);
                if symbols.is_empty() {
                    this.outlines.cached.remove(&id);
                } else {
                    symbols.sort_by_key(|symbol| {
                        (symbol.scope.start.line, symbol.scope.start.character)
                    });
                    this.outlines
                        .cached
                        .insert(id, cache(symbols, request.encoding, &request.rope));
                }
                cx.notify();
            });
        });
        self.outlines.pending.insert(id, task);
    }

    /// Takes the items of the outline query of `editor`'s language as its symbols, if its tree is
    /// there; whether it was.
    fn cache_tree_outline(&mut self, editor: &Entity<EditorView>, cx: &mut Context<Self>) -> bool {
        let view = editor.read(cx);
        let Some((items, rope)) = view.outline_items() else {
            return false;
        };
        let symbols = tree_outline::symbols(&items, &rope, view.path());
        let id = self.doc_id(editor);
        self.outlines.pending.remove(&id);
        self.outlines
            .cached
            .insert(id, cache(symbols, PositionEncoding::Utf8, &rope));
        cx.notify();
        true
    }

    /// Asks for the symbols of every open file again, as when a language
    /// server has just become ready.
    pub(super) fn refresh_outlines(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let editors: Vec<_> = self.hosts().cloned().collect();
        for editor in &editors {
            self.schedule_outline(editor, window, cx);
        }
    }

    /// Brings the symbols in line with the setting: asks for the missing
    /// ones when breadcrumbs are on, drops them when off.
    pub(super) fn sync_outlines(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.window_settings.editor.breadcrumbs {
            self.outlines.clear();
            return;
        }
        let missing: Vec<_> = self
            .hosts()
            .filter(|editor| {
                let id = self.doc_id(editor);
                !self.outlines.cached.contains_key(&id) && !self.outlines.pending.contains_key(&id)
            })
            .cloned()
            .collect();
        for editor in &missing {
            self.schedule_outline(editor, window, cx);
        }
    }

    /// The request for `editor`'s symbols, when a server or a provider can answer it.
    fn request_outline(
        &mut self,
        editor: &Entity<EditorView>,
        cx: &mut Context<Self>,
    ) -> Option<Request> {
        self.lsp_changed(editor, cx);
        let server = self.document_server(editor).filter(|(_, server)| {
            server
                .capabilities()
                .is_none_or(|capabilities| offered(capabilities.document_symbol_provider.as_ref()))
        });
        let round = Round::ask(ProviderKind::Symbols, editor, (Query::Document, None), cx);
        if server.is_none() && round.is_none() {
            return None;
        }
        let view = editor.read(cx);
        let rope = view.editor().buffer().rope().clone();
        let path = view.path()?.to_path_buf();
        let (symbols, encoding) = match server {
            Some((path, server)) => {
                let request = server.document_symbols(&path);
                let symbols = async move {
                    request
                        .await
                        .inspect_err(|err| tracing::debug!("document symbols failed: {err}"))
                        .ok()
                }
                .boxed();
                (symbols, server.position_encoding())
            }
            None => (async { None }.boxed(), PositionEncoding::Utf16),
        };
        Some(Request {
            symbols,
            round,
            path,
            encoding,
            rope,
        })
    }

    /// The symbols around the cursor of `editor`, outermost first.
    pub(crate) fn symbols_at_cursor(&self, editor: &Entity<EditorView>, cx: &App) -> Vec<Entry> {
        let Some(cached) = self.outlines.cached.get(&self.doc_id(editor)) else {
            return Vec::new();
        };
        let offset = editor.read(cx).editor().selections().newest().head;
        cached
            .outline
            .enclosing(offset)
            .into_iter()
            .cloned()
            .collect()
    }

    /// Lists the symbols of the active file in the go-to picker, with the one
    /// at `index` of the server's list selected, as for the segment of a
    /// breadcrumb.
    pub(crate) fn show_outline_symbols(
        &mut self,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(editor) = self.active_editor().cloned() else {
            return;
        };
        let start = self
            .outlines
            .cached
            .get(&self.doc_id(&editor))
            .and_then(|cached| {
                let symbol = cached.symbols.get(index)?;
                let view = editor.read(cx);
                let buffer = view.editor().buffer();
                let rope = buffer.rope();
                Some(lsp_range_to_offsets(rope, symbol.range, cached.encoding).start)
            });
        self.show_go_to_on("@".to_owned(), start, window, cx);
    }

    /// Lists what is in the folder `dir` and opens the one chosen: a file
    /// opens, a folder lists its own entries. `marked` is the entry to
    /// start on.
    pub(crate) fn show_folder_entries(
        &mut self,
        dir: PathBuf,
        marked: Option<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let remote = self.remote_fs(&dir);
        // Ignore files count from the open folder down.
        let root = self
            .root_for(&dir)
            .map_or_else(|| dir.clone(), Path::to_path_buf);
        let listing = cx.background_spawn({
            let dir = dir.clone();
            async move {
                match remote {
                    Some(fs) => list_dir_with(fs.as_ref(), &IgnoreCache::new(), &root, &dir).await,
                    None => list_dir(&root, &dir),
                }
            }
        });
        cx.spawn_in(window, async move |this, cx| {
            let listed = listing.await;
            let _ = this.update_in(cx, |this, window, cx| match listed {
                Ok(entries) => this.choose_entry(&dir, entries, marked.as_deref(), window, cx),
                Err(err) => window.push_notification(
                    Toast::warning(err.to_string()).title("The folder could not be listed"),
                    cx,
                ),
            });
        })
        .detach();
    }

    fn choose_entry(
        &mut self,
        dir: &Path,
        entries: Vec<DirEntry>,
        marked: Option<&Path>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let title = self
            .relative_to_project(dir)
            .filter(|name| !name.is_empty());
        let title = title.or_else(|| self.folder_name());
        let options = QuickInputOptions {
            title: title.map(Into::into),
            placeholder: "Go to a file or folder".into(),
            items: entries.iter().map(entry_item).collect(),
            highlighted: marked
                .and_then(|marked| entries.iter().position(|entry| entry.path == marked)),
            empty_text: Some(
                if entries.is_empty() {
                    "This folder is empty"
                } else {
                    "No matching files"
                }
                .into(),
            ),
            ..QuickInputOptions::default()
        };
        self.show_quick_input(options, window, cx, move |this, _, item, _, window, cx| {
            let Some(entry) = item.and_then(|index| entries.get(index)) else {
                return;
            };
            match entry.kind {
                EntryKind::Dir => this.show_folder_entries(entry.path.clone(), None, window, cx),
                EntryKind::File => this.open_path(entry.path.clone(), window, cx),
            }
        });
    }
}

/// The picker's row for a directory entry; folders end in a slash.
fn entry_item(entry: &DirEntry) -> QuickItem {
    QuickItem {
        label: match entry.kind {
            EntryKind::Dir => format!("{}/", entry.name),
            EntryKind::File => entry.name.clone(),
        }
        .into(),
        detail: if entry.ignored { "ignored" } else { "" }.into(),
        ..QuickItem::default()
    }
}

/// The symbols as the breadcrumbs keep them, with the offsets of their
/// scopes in the text they were listed for.
fn cache(symbols: Vec<Symbol>, encoding: PositionEncoding, rope: &Rope) -> Cached {
    let entries = symbols
        .iter()
        .enumerate()
        .map(|(index, symbol)| Entry {
            name: symbol.name.clone(),
            kind: symbol.kind,
            scope: lsp_range_to_offsets(rope, symbol.scope, encoding),
            index,
        })
        .collect();
    Cached {
        symbols: symbols.into(),
        encoding,
        outline: Outline::new(entries),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(name: &str, kind: EntryKind, ignored: bool) -> DirEntry {
        DirEntry {
            name: name.to_owned(),
            path: PathBuf::from(name),
            kind,
            is_symlink: false,
            ignored,
            hidden: false,
        }
    }

    #[test]
    fn folders_end_in_a_slash_and_ignored_entries_say_so() {
        let folder = entry_item(&entry("src", EntryKind::Dir, false));
        assert_eq!(
            (folder.label.as_ref(), folder.detail.as_ref()),
            ("src/", "")
        );
        let file = entry_item(&entry("out.log", EntryKind::File, true));
        assert_eq!(
            (file.label.as_ref(), file.detail.as_ref()),
            ("out.log", "ignored")
        );
    }
}
