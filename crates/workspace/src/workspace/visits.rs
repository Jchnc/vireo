//! Noting which files are reached and where they are left, for the go-to
//! picker to offer them first: a file counts as visited when it becomes the
//! active tab, and the place in it when another one takes over.

use std::time::{SystemTime, UNIX_EPOCH};

use vireo_editor_view::EditorView;
use vireo_ui::gpui::{Context, Entity, WeakEntity};

use super::Workspace;
use crate::go_to::frecency::{Ranked, Spot};
use crate::go_to::kind_label;
use crate::go_to::standing::OpenFile;

/// The longest text of a line kept to say where a place is.
const LINE_LABEL: usize = 60;

/// Seconds since the Unix epoch.
pub(super) fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs())
}

impl Workspace {
    /// Notes the file that is active now, if it is not the one noted last,
    /// and where the one before it was left.
    pub(super) fn track_visit(&mut self, cx: &mut Context<Self>) {
        self.request_nav_sync(cx);
        if self.restoring {
            return;
        }
        let active = self.active_editor().cloned();
        let before = self.visited.as_ref().and_then(WeakEntity::upgrade);
        if active == before {
            return;
        }
        if let Some(left) = &before {
            self.visit_place(left, cx);
        }
        self.visited = active.as_ref().map(Entity::downgrade);
        if let Some(editor) = active {
            self.visit_file(&editor, cx);
        }
    }

    /// Notes the place of `editor` as its tab closes.
    pub(super) fn leave_visit(&mut self, editor: &Entity<EditorView>, cx: &mut Context<Self>) {
        if self.restoring {
            return;
        }
        if self.visited.as_ref().and_then(WeakEntity::upgrade).as_ref() == Some(editor) {
            self.visited = None;
            self.visit_place(editor, cx);
        }
    }

    /// `editor`'s file relative to the open folder, when it is inside it.
    fn visited_path(&self, editor: &Entity<EditorView>, cx: &Context<Self>) -> Option<String> {
        self.relative_to_project(editor.read(cx).path()?)
    }

    fn visit_file(&mut self, editor: &Entity<EditorView>, cx: &mut Context<Self>) {
        let Some(path) = self.visited_path(editor, cx) else {
            return;
        };
        self.note_visit(
            Spot {
                path: &path,
                line: None,
                label: "",
            },
            cx,
        );
    }

    /// Notes the line the cursor of `editor` is on, with the symbol around it
    /// or else the text of the line.
    fn visit_place(&mut self, editor: &Entity<EditorView>, cx: &mut Context<Self>) {
        let Some(path) = self.visited_path(editor, cx) else {
            return;
        };
        let view = editor.read(cx);
        let row = view.editor().cursor_point().row;
        // A cursor at the top is where every file starts: nothing to return to.
        let (Some(line), true) = (u32::try_from(row).ok(), row > 0) else {
            return;
        };
        let label = if let Some(entry) = self.symbols_at_cursor(editor, cx).pop() {
            format!("{} {}", kind_label(entry.kind), entry.name)
        } else {
            let text = view.editor().buffer().line(row).to_string();
            text.trim().chars().take(LINE_LABEL).collect()
        };
        self.note_visit(
            Spot {
                path: &path,
                line: Some(line),
                label: &label,
            },
            cx,
        );
    }

    fn note_visit(&mut self, spot: Spot<'_>, cx: &mut Context<Self>) {
        let Some(root) = self.project_root().map(ToOwned::to_owned) else {
            return;
        };
        self.record_visit(&root, spot, now(), cx);
    }

    /// The files and places visited in the open folder, best first.
    pub(super) fn ranked_visits(&mut self) -> Vec<Ranked> {
        let Some(root) = self.project_root().map(ToOwned::to_owned) else {
            return Vec::new();
        };
        self.remembered_visits(&root, now())
    }

    /// The files open in a tab inside the folder, and which of them an
    /// editor group is showing.
    pub(super) fn open_files(&self, cx: &Context<Self>) -> Vec<OpenFile> {
        let mut files = Vec::new();
        for group in self.area.groups.groups() {
            for (index, key) in group.tabs.iter().enumerate() {
                let Some(editor) = self.editor_for(*key) else {
                    continue;
                };
                if let Some(path) = self.visited_path(editor, cx) {
                    let visible = index == group.active;
                    // A file shown in several groups is one file.
                    match files
                        .iter_mut()
                        .find(|file: &&mut OpenFile| file.path == path)
                    {
                        Some(known) => known.visible |= visible,
                        None => files.push(OpenFile { path, visible }),
                    }
                }
            }
        }
        files
    }
}
