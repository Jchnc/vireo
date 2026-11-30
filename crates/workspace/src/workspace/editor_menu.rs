//! What the menu of the right mouse button in an editor asks of the window.

use std::path::Path;
use std::rc::Rc;

use vireo_editor_view::{EditorView, MenuContext};
use vireo_extensions::MenuPlace;
use vireo_ui::gpui::{App, Context, Entity, Window};
use vireo_ui::menu::Menu;

use super::Workspace;
use crate::actions::OpenChanges;
use crate::extensions::menu_items;

impl Workspace {
    /// Lets `editor` ask this window what its right-click menu needs to know, each time the
    /// menu opens.
    pub(super) fn install_menu_context(editor: &Entity<EditorView>, cx: &mut Context<Self>) {
        let workspace = cx.weak_entity();
        let editor_handle = editor.downgrade();
        editor.update(cx, |view, _| {
            view.set_menu_extra(Some(Rc::new(|menu, editor, cx| {
                let path = editor.read(cx).path().map(Path::to_path_buf);
                let items = menu_items(MenuPlace::Editor, path.as_deref(), cx);
                if items.is_empty() {
                    return menu;
                }
                items.into_iter().fold(menu, Menu::item).separator()
            })));
            view.set_menu_context(
                move |cx| match (workspace.upgrade(), editor_handle.upgrade()) {
                    (Some(workspace), Some(editor)) => workspace.read(cx).menu_context(&editor, cx),
                    _ => MenuContext::default(),
                },
            );
        });
    }

    /// Compares the file of `editor`, which the right-click menu was opened in, with the last
    /// commit.
    pub(super) fn show_changes_of(
        &mut self,
        editor: &Entity<EditorView>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.activate_editor(editor, window, cx);
        self.open_changes(&OpenChanges, window, cx);
    }

    /// Lists the commits that changed the file of `editor`.
    pub(super) fn show_history_of(
        editor: &Entity<EditorView>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(path) = editor.read(cx).path().map(Path::to_path_buf) {
            Self::show_file_history(path, window, cx);
        }
    }

    fn menu_context(&self, editor: &Entity<EditorView>, cx: &App) -> MenuContext {
        MenuContext {
            language_server: self.has_language_server(editor),
            formatter: self.can_format(editor, cx),
            git: self.has_git_base(editor),
            relative_path: editor
                .read(cx)
                .path()
                .and_then(|path| self.relative_to_project(path)),
        }
    }
}
