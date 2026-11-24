//! Going to a place the go-to picker or a command names: a file, and a line
//! in it.

use std::path::Path;
use std::sync::Arc;

use vireo_editor_core::Point;
use vireo_editor_view::EditorView;
use vireo_ui::gpui::{AppContext as _, Context, Entity, Focusable as _, Window};

use super::Workspace;
use super::groups::TabKey;
use crate::actions::{GoToFile, Open};
use crate::go_to::files::recent_hits;
use crate::go_to::query::Jump;
use crate::go_to::standing;
use crate::go_to::{GoTo, GoToEvent, Sources, Target};
use crate::group::{GroupId, Side};

/// How many files and places the picker offers before anything is typed.
const RECENT: usize = 30;

impl Workspace {
    /// Opens the go-to picker over the files of the folder, as `Ctrl+P`
    /// does.
    pub(super) fn go_to_file(&mut self, _: &GoToFile, window: &mut Window, cx: &mut Context<Self>) {
        self.show_go_to(String::new(), window, cx);
    }

    /// Opens the picker with `query` in its box, such as a prefix.
    pub(super) fn show_go_to(
        &mut self,
        query: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(project) = &self.project else {
            self.open(&Open, window, cx);
            return;
        };
        let paths: Arc<[Arc<str>]> = project
            .index
            .as_ref()
            .map_or_else(|| Arc::from([]), |index| index.paths().into());
        let root = project.root.clone();
        let visits = self.ranked_visits();
        let open = self.open_files(cx);
        let editing = self.active_editor().and_then(|editor| {
            let path = editor.read(cx).path()?;
            Some((
                self.relative_to_project(path)?,
                path.file_name()?.to_string_lossy().into_owned(),
            ))
        });
        let sources = Sources {
            recent: recent_hits(
                &root,
                &paths,
                &visits,
                editing.as_ref().map(|(relative, _)| relative.as_str()),
                RECENT,
            ),
            boosts: standing::boosts(&paths, &visits, &open).into(),
            editing: editing.map(|(_, name)| name),
            root,
            paths,
            query,
        };
        let picker = cx.new(|cx| GoTo::new(sources, window, cx));
        let events = cx.subscribe_in(&picker, window, |this, _, event, window, cx| {
            this.go_to = None;
            match event {
                GoToEvent::Chosen { target, beside } => {
                    this.go_to_target(target, *beside, window, cx);
                }
                GoToEvent::Dismissed => this.focus_active(window, cx),
            }
            cx.notify();
        });
        let handle = picker.focus_handle(cx);
        window.focus(&handle, cx);
        self.go_to = Some((picker, events));
        cx.notify();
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
    /// file that is open elsewhere moves over, as one tab holds its text.
    pub(super) fn open_jump_beside(
        &mut self,
        path: &Path,
        jump: Option<Jump>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let beside = self.group_beside();
        if let Some(editor) = self.open_editor(path, cx) {
            let at = self.group(beside).map_or(0, |group| group.tabs.len());
            self.move_tab(TabKey::Editor(editor.entity_id()), beside, at, window, cx);
        } else {
            self.focus_group(beside, window, cx);
        }
        self.open_jump(path, jump, window, cx);
    }

    /// The group after the focused one, made when there is none.
    fn group_beside(&mut self) -> GroupId {
        let focused = self.focused_group();
        let ids = self.area.groups.ids();
        ids.iter()
            .position(|&id| id == focused)
            .and_then(|at| ids.get(at + 1))
            .copied()
            .or_else(|| self.area.groups.split(focused, Side::Right))
            .unwrap_or(focused)
    }
}
