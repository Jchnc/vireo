//! Going to a place the go-to picker or a command names: a file, and a line
//! in it.

use std::path::Path;

use ropey::Rope;
use vireo_editor_core::Point;
use vireo_editor_view::EditorView;
use vireo_lsp::{PositionEncoding, Symbol};
use vireo_ui::gpui::component::WindowExt as _;
use vireo_ui::gpui::{
    AppContext as _, ClipboardItem, Context, Entity, Focusable as _, WeakEntity, Window,
};
use vireo_ui::toast::Toast;

use super::Workspace;
use super::branches::order;
use super::lsp::lsp_range_to_offsets;
use super::symbols::offered;
use super::visits::now;
use crate::actions::{CompareActiveFileWith, GoToFile, Open};
use crate::go_to::files::recent_hits;
use crate::go_to::query::Jump;
use crate::go_to::standing;
use crate::go_to::tools::MAX_SELECTION;
use crate::go_to::{GoTo, GoToEvent, Sources, SymbolEntry, Target};
use crate::group::{GroupId, Side};
use crate::scm_panel;
use crate::scratchpad::RefTarget;
use crate::workspace::file_name;

/// How many files and places the picker offers before anything is typed.
const RECENT: usize = 30;

impl Workspace {
    /// Opens the go-to picker over the files of the folder, as `Ctrl+P`
    /// does.
    pub(super) fn go_to_file(&mut self, _: &GoToFile, window: &mut Window, cx: &mut Context<Self>) {
        // With no folder there are no files to list: pick one to open.
        if self.projects.is_empty() {
            self.open(&Open, window, cx);
            return;
        }
        self.show_go_to(String::new(), window, cx);
    }

    /// Asks for the file to compare the active one with, from the picker of
    /// the folder's files, and shows the two side by side.
    pub(super) fn compare_active_file_with(
        &mut self,
        _: &CompareActiveFileWith,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(base) = self
            .active_editor()
            .and_then(|editor| editor.read(cx).path().map(Path::to_path_buf))
        else {
            window.push_notification(
                Toast::info("Open the file you want to compare first.")
                    .title("There is no file to compare"),
                cx,
            );
            return;
        };
        if self.projects.is_empty() {
            window.push_notification(
                Toast::info("Open the folder that holds the other file first.")
                    .title("There is no folder to pick from"),
                cx,
            );
            return;
        }
        self.show_go_to(String::new(), window, cx);
        // After the picker opened, which forgets any comparison asked before.
        self.comparing = Some(base);
    }

    /// Closes the hover popups and the completion menus of the editors, which a picker or a
    /// dialog that opens is over: they would be left showing, as the pointer or the keys that
    /// were with them are now with it.
    pub(super) fn dismiss_editor_popups(&self, cx: &mut Context<Self>) {
        for editor in self.items.iter().map(|item| &item.editor) {
            editor.update(cx, EditorView::dismiss_popups);
        }
    }

    /// Opens the picker with `query` in its box, such as a prefix.
    pub(super) fn show_go_to(
        &mut self,
        query: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.show_go_to_on(query, None, window, cx);
    }

    /// Opens the picker with `query` in its box and the selection on the
    /// symbol that starts at `start`, when one is given and listed.
    pub(super) fn show_go_to_on(
        &mut self,
        query: String,
        start: Option<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.scratch.referencing = None;
        self.open_go_to(query, start, false, window, cx);
    }

    /// Opens the picker over the files of the folders to choose one for a reference, which
    /// [`Self::reference_chosen`] then gives to `target`. It lists files only: no commands,
    /// no symbols and nothing of the file being edited.
    pub(super) fn pick_file_for(
        &mut self,
        target: RefTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_go_to(String::new(), None, true, window, cx);
        // After the picker opened, which forgets any pick asked before.
        self.scratch.referencing = Some(target);
    }

    /// Opens the picker; with `files_only` it lists the files and nothing else.
    fn open_go_to(
        &mut self,
        query: String,
        start: Option<usize>,
        files_only: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.dismiss_editor_popups(cx);
        // A picker still open is replaced: its editor goes back as it was.
        self.finish_preview(false, cx);
        self.comparing = None;
        let (folders, paths) = (self.picker_folders(), self.picker_paths());
        let visits = self.ranked_visits();
        let (habits, opened) = (self.remembered_habits(), now());
        let open = self.open_files(cx);
        let editor = self.active_editor().cloned();
        let path = editor
            .as_ref()
            .and_then(|editor| editor.read(cx).path().map(Path::to_path_buf));
        let relative = path.as_deref().and_then(|path| self.picked_path(path));
        let known = editor
            .as_ref()
            .and_then(|editor| self.cached_symbols(editor, cx));
        let sources = Sources {
            recent: recent_hits(&folders, &paths, &visits, relative.as_deref(), RECENT),
            boosts: standing::boosts(&paths, &visits, &open).into(),
            editing: (editor.is_some() && !files_only)
                .then(|| file_name(path.as_deref()).to_string()),
            symbols: if files_only {
                Vec::new()
            } else {
                known.clone().unwrap_or_default()
            },
            selection: editor
                .as_ref()
                .filter(|_| !files_only)
                .and_then(|editor| selected_text(editor.read(cx))),
            commands: if files_only {
                Vec::new()
            } else {
                Self::command_entries(&habits, opened, cx)
            },
            habits,
            now: opened,
            branches: Vec::new(),
            workspace: !files_only && !self.workspace_symbol_servers().is_empty(),
            folders,
            paths,
            query,
            files_only,
        };
        let picker = cx.new(|cx| GoTo::new(sources, window, cx));
        let events = cx.subscribe_in(&picker, window, |this, picker, event, window, cx| {
            match event {
                GoToEvent::SearchWorkspace(query) => {
                    this.search_workspace_symbols(&picker.downgrade(), query.clone(), window, cx);
                    return;
                }
                GoToEvent::Previewing(place) => {
                    this.preview_place(*place, cx);
                    return;
                }
                GoToEvent::Used(used) => {
                    this.record_habit(used, now(), cx);
                    return;
                }
                GoToEvent::Chosen { target, beside } => {
                    this.go_to_chosen(target, *beside, window, cx);
                }
                GoToEvent::Dismissed => {
                    this.go_to = None;
                    this.comparing = None;
                    this.scratch.referencing = None;
                    this.finish_preview(false, cx);
                    this.area.joining = None;
                    this.focus_active(window, cx);
                }
            }
            cx.notify();
        });
        if let Some(offset) = start {
            picker.update(cx, |picker, cx| picker.start_on(offset, cx));
        }
        let handle = picker.focus_handle(cx);
        window.focus(&handle, cx);
        if !files_only {
            if let (None, Some(editor)) = (known, editor) {
                self.request_symbols(&editor, picker.downgrade(), window, cx);
            }
            self.request_branches(picker.downgrade(), window, cx);
        }
        // The picker said what it rests on before this listened.
        self.preview_place(picker.read(cx).place(), cx);
        self.go_to = Some((picker, events));
        cx.notify();
    }

    /// Goes where the hit the picker's user chose leads, which also ends any
    /// pick of a file for a reference, a comparison or a tab group.
    fn go_to_chosen(
        &mut self,
        target: &Target,
        beside: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.go_to = None;
        self.finish_preview(true, cx);
        if let Some(wanted) = self.scratch.referencing.take() {
            if let Target::File { path, jump } = target {
                self.reference_chosen(wanted, path, *jump, window, cx);
            }
            return;
        }
        let comparing = self.comparing.take();
        match (self.area.joining.take(), target) {
            (_, Target::File { path, .. }) if comparing.is_some() => {
                if let Some(base) = comparing {
                    self.compare_files(base, path.clone(), window, cx);
                }
            }
            (Some((group, id)), Target::File { path, jump }) => {
                self.open_in_tab_group(path, *jump, (group, id), window, cx);
            }
            _ => self.go_to_target(target, beside, window, cx),
        }
    }

    /// Reads the branches of the repository in the background and gives them
    /// to `picker`, when the folder is in one.
    fn request_branches(
        &self,
        picker: WeakEntity<GoTo>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(root) = self.git_root(cx) else {
            return;
        };
        cx.spawn_in(window, async move |_, cx| {
            let read = cx
                .background_spawn(
                    async move { scm_panel::open(&root).and_then(|repo| repo.branches()) },
                )
                .await;
            // A folder that is no repository has no branches to offer.
            if let Ok(branches) = read {
                let _ = picker.update(cx, |picker, cx| picker.set_branches(order(branches), cx));
            }
        })
        .detach();
    }

    /// The symbols of `editor`'s file, as the outline last listed them.
    fn cached_symbols(
        &self,
        editor: &Entity<EditorView>,
        cx: &Context<Self>,
    ) -> Option<Vec<SymbolEntry>> {
        let (symbols, encoding) = self.outlines.symbols_of(self.doc_id(editor))?;
        let view = editor.read(cx);
        let buffer = view.editor().buffer();
        let rope = buffer.rope();
        Some(symbol_entries(&symbols, encoding, rope))
    }

    /// Asks the language server for the symbols of `editor`'s file, and gives
    /// them to `picker` when they come, for a file the outline holds none
    /// of, such as when breadcrumbs are off.
    fn request_symbols(
        &mut self,
        editor: &Entity<EditorView>,
        picker: WeakEntity<GoTo>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.lsp_changed(editor, cx);
        let Some((path, server)) = self.document_server(editor).filter(|(_, server)| {
            server
                .capabilities()
                .is_none_or(|capabilities| offered(capabilities.document_symbol_provider.as_ref()))
        }) else {
            // No server to ask: the language may list its items itself.
            let view = editor.read(cx);
            if let Some((items, rope)) = view.outline_items() {
                let symbols = super::tree_outline::symbols(&items, &rope, view.path());
                let entries = symbol_entries(&symbols, PositionEncoding::Utf8, &rope);
                picker
                    .update(cx, |picker, cx| picker.set_symbols(entries, cx))
                    .ok();
            }
            return;
        };
        let request = server.document_symbols(&path);
        let encoding = server.position_encoding();
        let rope = editor.read(cx).editor().buffer().rope().clone();
        cx.spawn_in(window, async move |_, cx| {
            let symbols = request.await.unwrap_or_else(|err| {
                tracing::debug!("document symbols failed: {err}");
                Vec::new()
            });
            let entries = symbol_entries(&symbols, encoding, &rope);
            let _ = picker.update(cx, |picker, cx| picker.set_symbols(entries, cx));
        })
        .detach();
    }

    /// Goes where a chosen hit leads.
    fn go_to_target(
        &mut self,
        target: &Target,
        beside: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match target {
            Target::File { path, jump } if beside => {
                self.open_jump_beside(path, *jump, window, cx);
            }
            Target::File { path, jump } => self.open_jump(path, *jump, window, cx),
            Target::Line(jump) => {
                if let Some(editor) = self.active_editor().cloned() {
                    Self::jump_in(&editor, *jump, window, cx);
                }
                self.focus_active(window, cx);
            }
            Target::Symbol(offset) => {
                if let Some(editor) = self.active_editor().cloned() {
                    editor.update(cx, |view, cx| {
                        view.select_range(*offset..*offset, window, cx);
                    });
                }
                self.focus_active(window, cx);
            }
            Target::Command(id) => self.run_command(id, window, cx),
            Target::Branch(branch) => self.switch_to(branch, window, cx),
            // The picker types these itself and stays open.
            Target::Fill(_) => {}
            Target::Answer { text, .. } => {
                cx.write_to_clipboard(ClipboardItem::new_string(text.to_string()));
                window.push_notification(
                    Toast::success(vireo_palette_tools::one_line(text)).title("Copied"),
                    cx,
                );
                self.focus_active(window, cx);
            }
            Target::Insert(text) => {
                if let Some(editor) = self.active_editor().cloned() {
                    editor.update(cx, |view, cx| view.insert_text(text, window, cx));
                }
                self.focus_active(window, cx);
            }
            Target::Location {
                path,
                range,
                encoding,
            } => {
                if beside {
                    self.open_beside(path, window, cx);
                }
                self.open_lsp_location(path, *range, *encoding, window, cx);
            }
        }
    }

    /// Puts the cursor of `editor` at `jump`, clamped to the text.
    pub(super) fn jump_in(
        editor: &Entity<EditorView>,
        jump: Jump,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        editor.update(cx, |view, cx| {
            let buffer = view.editor().buffer();
            let row = jump.line.min(buffer.line_count().saturating_sub(1));
            let line = buffer.line(row).to_string();
            // Columns count characters, as shown in the status bar.
            let column = line
                .char_indices()
                .nth(jump.column)
                .map_or(line.trim_end_matches('\n').len(), |(byte, _)| byte);
            let offset = buffer.point_to_offset(Point { row, column });
            drop(buffer);
            view.select_range(offset..offset, window, cx);
        });
    }

    /// Opens the file at `path`, at `jump` when there is one.
    pub(super) fn open_jump(
        &mut self,
        path: &Path,
        jump: Option<Jump>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_path(path.to_path_buf(), window, cx);
        let Some(jump) = jump else {
            return;
        };
        // A file that could not be opened leaves the one before it active.
        if let Some(editor) = self
            .active_editor()
            .filter(|editor| editor.read(cx).path() == Some(path))
            .cloned()
        {
            Self::jump_in(&editor, jump, window, cx);
        }
    }

    /// Opens the file at `path` in the group after the focused one, making
    /// a group on the right when that is the last, and goes to `jump`. A
    /// file that is open elsewhere is shown there in a view of its own, and
    /// stays where it is.
    pub(super) fn open_jump_beside(
        &mut self,
        path: &Path,
        jump: Option<Jump>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_beside(path, window, cx);
        self.open_jump(path, jump, window, cx);
    }

    /// Readies the group after the focused one for the file at `path`: the
    /// file is shown there if it is open, in a view of the document it has,
    /// otherwise the group is focused for the file to open in.
    pub(super) fn open_beside(&mut self, path: &Path, window: &mut Window, cx: &mut Context<Self>) {
        let beside = self.group_beside();
        if let Some(editor) = self.open_editor(path, cx) {
            let at = self.group(beside).map_or(0, |group| group.tabs.len());
            self.show_in_group(&editor, beside, at, window, cx);
        } else {
            self.focus_group(beside, window, cx);
        }
    }

    /// The group after the focused one, made when there is none. An empty
    /// focused group is the place itself: a split would leave it standing
    /// empty beside the file.
    pub(super) fn group_beside(&mut self) -> GroupId {
        let focused = self.focused_group();
        if self
            .group(focused)
            .is_some_and(|group| group.tabs.is_empty())
        {
            return focused;
        }
        let ids = self.area.groups.ids();
        ids.iter()
            .position(|&id| id == focused)
            .and_then(|at| ids.get(at + 1))
            .copied()
            .or_else(|| self.area.groups.split(focused, Side::Right))
            .unwrap_or(focused)
    }
}

/// The symbols as the picker lists them, with where each starts in the text
/// they were listed for.
fn symbol_entries(symbols: &[Symbol], encoding: PositionEncoding, rope: &Rope) -> Vec<SymbolEntry> {
    symbols
        .iter()
        .map(|symbol| SymbolEntry {
            name: symbol.name.clone().into(),
            container: symbol.container.clone().map(Into::into),
            kind: symbol.kind,
            offset: lsp_range_to_offsets(rope, symbol.range, encoding).start,
        })
        .collect()
}

/// The text the primary selection of `view` covers, when there is one and it
/// is not too large for the tools to work on.
fn selected_text(view: &EditorView) -> Option<String> {
    let editor = view.editor();
    let size: usize = editor
        .selections()
        .iter()
        .map(|selection| selection.range().len())
        .sum();
    if size == 0 || size > MAX_SELECTION {
        return None;
    }
    let copied = editor.copy();
    (!copied.line_mode).then_some(copied.text)
}
