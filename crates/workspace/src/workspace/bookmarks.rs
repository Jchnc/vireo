//! Bookmarks of the window: marking the line of the cursor, walking from one
//! marked line to the next, naming and clearing them.
//!
//! The editors only draw what they are given and tell where the lines went as
//! text was edited; the bookmarks are kept here by file. A line that an edit
//! rewrote is found again by its text, which is also how a file that was read
//! from disk again, or that a later run opens, gets its bookmarks back on the
//! lines they were on.

use std::path::{Path, PathBuf};

use vireo_editor_view::{BookmarkMark, EditorView};
use vireo_ui::confirm::{Prompt, confirm};
use vireo_ui::gpui::assets::IconName;
use vireo_ui::gpui::{
    AppContext as _, Context, Div, Entity, InteractiveElement as _, SharedString, Subscription,
    Window,
};

use super::remote::QuickInputHooks;
use super::tasks::notify;
use super::{Workspace, sidebar::SidebarView};
use crate::actions::{
    ClearAllBookmarks, ClearFileBookmarks, EditBookmarkLabel, GoToBookmark, NextBookmark,
    PreviousBookmark, ShowBookmarks, ToggleBookmark,
};
use crate::bookmarks::{
    Bookmark, Bookmarks, MAX_LABEL, MAX_PER_FOLDER, Place, Toggled, caption, find_anchor, reanchor,
};
use crate::bookmarks_panel::{BookmarksEvent, BookmarksPanel, ListedTag, MarkedFile};
use crate::file_icons;
use crate::go_to::Place as Peek;
use crate::quick_input::{QuickInputOptions, QuickItem};
use crate::roots;
use crate::settings::comment_tags;

/// What the window keeps of bookmarks.
pub(super) struct BookmarkState {
    /// The bookmarks of the files of the folders.
    marks: Bookmarks,
    /// The sidebar view that lists them, and the things left to do.
    pub(super) panel: Entity<BookmarksPanel>,
    /// Whether the panel was told that the view is on screen.
    shown: bool,
    _events: Subscription,
}

impl Workspace {
    /// The bookmarks of a window that has none yet, with the sidebar view that lists them.
    pub(super) fn new_bookmarks(window: &mut Window, cx: &mut Context<Self>) -> BookmarkState {
        let languages = vireo_editor_view::languages(cx);
        let panel = cx.new(|cx| BookmarksPanel::new(languages, cx));
        let events = cx.subscribe_in(&panel, window, |this, _, event, window, cx| {
            this.bookmarks_event(event, window, cx);
        });
        BookmarkState {
            marks: Bookmarks::default(),
            panel,
            shown: false,
            _events: events,
        }
    }

    /// The editor of the file in view, the file's path, and the line of the cursor.
    fn bookmark_target(&self, cx: &Context<Self>) -> Option<(Entity<EditorView>, PathBuf, usize)> {
        let editor = self
            .active_editor()
            .filter(|_| !self.is_visiting_welcome())?
            .clone();
        let view = editor.read(cx);
        let path = view.path()?.to_path_buf();
        let line = {
            let at = view.editor().selections().newest().head;
            view.editor().buffer().offset_to_point(at).row
        };
        Some((editor, path, line))
    }

    /// Registers the bookmark commands on the workspace's root element.
    pub(super) fn bookmark_actions(root: Div, cx: &mut Context<Self>) -> Div {
        root.on_action(cx.listener(Self::toggle_bookmark))
            .on_action(cx.listener(Self::edit_bookmark_label))
            .on_action(cx.listener(Self::next_bookmark))
            .on_action(cx.listener(Self::previous_bookmark))
            .on_action(cx.listener(Self::go_to_bookmark))
            .on_action(cx.listener(Self::show_bookmarks))
            .on_action(cx.listener(Self::clear_file_bookmarks))
            .on_action(cx.listener(Self::clear_all_bookmarks))
    }

    // --- Commands --------------------------------------------------------

    pub(super) fn toggle_bookmark(
        &mut self,
        _: &ToggleBookmark,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.toggle_bookmark_at_cursor(window, cx);
    }

    /// Puts a bookmark on the line of the cursor, or takes the one there away. The path and the
    /// line when there is one now.
    fn toggle_bookmark_at_cursor(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<(PathBuf, usize)> {
        let Some((editor, path, line)) = self.bookmark_target(cx) else {
            if self.active_editor().is_some() {
                notify(window, cx, "Save the file to put bookmarks in it.");
            }
            return None;
        };
        let text = line_text(&editor, line, cx);
        let toggled = self.bookmarks.marks.toggle(&path, line, &text);
        if toggled.is_none() {
            notify(
                window,
                cx,
                &format!("A folder keeps {MAX_PER_FOLDER} bookmarks at most."),
            );
            return None;
        }
        self.bookmarks_changed(&path, cx);
        (toggled == Some(Toggled::Added)).then_some((path, line))
    }

    pub(super) fn edit_bookmark_label(
        &mut self,
        _: &EditBookmarkLabel,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((_, path, line)) = self.bookmark_target(cx) else {
            return;
        };
        // A line with no bookmark gets one, which is what is named.
        if self.bookmarks.marks.at(&path, line).is_none()
            && self.toggle_bookmark_at_cursor(window, cx).is_none()
        {
            return;
        }
        self.ask_bookmark_label(path, line, window, cx);
    }

    /// Asks what to call the bookmark on `line` of `path`; empty leaves it unnamed.
    fn ask_bookmark_label(
        &mut self,
        path: PathBuf,
        line: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let current = self
            .bookmarks
            .marks
            .at(&path, line)
            .and_then(|mark| mark.label.clone())
            .unwrap_or_default();
        let options = QuickInputOptions {
            title: Some(format!("Bookmark \u{2014} line {}", line + 1).into()),
            placeholder: format!("A name, up to {MAX_LABEL} letters. Empty for none").into(),
            initial: current,
            ..QuickInputOptions::default()
        };
        self.show_quick_input(options, window, cx, move |this, text, _, _, window, cx| {
            if this.bookmarks.marks.set_label(&path, line, &text) {
                this.bookmarks_changed(&path, cx);
            }
            this.focus_active(window, cx);
        });
    }

    pub(super) fn next_bookmark(
        &mut self,
        _: &NextBookmark,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.step_bookmark(true, window, cx);
    }

    pub(super) fn previous_bookmark(
        &mut self,
        _: &PreviousBookmark,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.step_bookmark(false, window, cx);
    }

    /// Goes to the bookmark after the cursor, or before it, in this file and then in the others.
    fn step_bookmark(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        let (path, line) = self
            .bookmark_target(cx)
            .map_or((PathBuf::new(), 0), |(_, path, line)| (path, line));
        let place = if forward {
            self.bookmarks.marks.next(&path, line)
        } else {
            self.bookmarks.marks.previous(&path, line)
        };
        match place {
            Some(place) => self.jump_to_bookmark(&place, window, cx),
            None => notify(window, cx, "There are no bookmarks yet."),
        }
    }

    /// Opens the file of `place` at its line. A file opened now has its bookmarks put on the lines
    /// they belong to first, so the nearest to `place` is the one.
    fn jump_to_bookmark(&mut self, place: &Place, window: &mut Window, cx: &mut Context<Self>) {
        self.open_file_at(
            &place.path,
            Some(to_one_based(place.line)),
            None,
            window,
            cx,
        );
        let line = self
            .bookmarks
            .marks
            .of(&place.path)
            .iter()
            .map(|mark| mark.line)
            .min_by_key(|line| line.abs_diff(place.line));
        if let Some(line) = line.filter(|line| *line != place.line) {
            self.open_file_at(&place.path, Some(to_one_based(line)), None, window, cx);
        }
    }

    pub(super) fn show_bookmarks(
        &mut self,
        _: &ShowBookmarks,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.show_sidebar_view(SidebarView::Bookmarks, window, cx);
    }

    pub(super) fn clear_file_bookmarks(
        &mut self,
        _: &ClearFileBookmarks,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((_, path, _)) = self.bookmark_target(cx) else {
            return;
        };
        if self.clear_bookmarks_of(&path, cx) == 0 {
            notify(window, cx, "This file has no bookmarks.");
        }
    }

    /// Takes the bookmarks of `path` away; how many there were.
    fn clear_bookmarks_of(&mut self, path: &Path, cx: &mut Context<Self>) -> usize {
        let count = self.bookmarks.marks.of(path).len();
        if self.bookmarks.marks.clear_file(path) {
            self.bookmarks_changed(path, cx);
        }
        count
    }

    pub(super) fn clear_all_bookmarks(
        &mut self,
        _: &ClearAllBookmarks,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let count = self.bookmarks.marks.len();
        if count == 0 {
            notify(window, cx, "There are no bookmarks to clear.");
            return;
        }
        let answer = confirm(
            window,
            cx,
            Prompt::new(format!(
                "Clear {}?",
                if count == 1 {
                    "the bookmark".to_owned()
                } else {
                    format!("all {count} bookmarks")
                }
            ))
            .message("You can't undo this action.")
            .destructive()
            .primary("Clear"),
        );
        cx.spawn_in(window, async move |this, cx| {
            if answer.await.accepted() {
                let _ = this.update(cx, Self::clear_every_bookmark);
            }
        })
        .detach();
    }

    fn clear_every_bookmark(&mut self, cx: &mut Context<Self>) {
        let files: Vec<PathBuf> = self
            .bookmarks
            .marks
            .files()
            .map(Path::to_path_buf)
            .collect();
        self.bookmarks.marks.clear();
        for file in files {
            self.sync_bookmark_marks(&file, cx);
        }
        self.sync_bookmarks_panel(cx);
        self.persist_bookmarks(cx);
        cx.notify();
    }

    /// A quick pick of the bookmarks of the folders, which shows the line of the one highlighted
    /// when it is in the file in view, and goes where the choice leads.
    pub(super) fn go_to_bookmark(
        &mut self,
        _: &GoToBookmark,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let places: Vec<Place> = self
            .bookmarks
            .marks
            .all()
            .map(|(path, mark)| Place {
                path: path.to_path_buf(),
                line: mark.line,
            })
            .collect();
        if places.is_empty() {
            notify(window, cx, "There are no bookmarks yet.");
            return;
        }
        let roots: Vec<PathBuf> = self.projects.iter().map(|p| p.root.clone()).collect();
        let items: Vec<QuickItem> = self
            .bookmarks
            .marks
            .all()
            .map(|(path, mark)| bookmark_item(&roots, path, mark, cx))
            .collect();
        let active = self.bookmark_target(cx).map(|(_, path, _)| path);
        let nearest = self.bookmark_target(cx).and_then(|(_, path, line)| {
            places
                .iter()
                .position(|place| place.path == path && place.line >= line)
        });
        let options = QuickInputOptions {
            title: Some("Go to Bookmark".into()),
            placeholder: "Pick a bookmark by its name, its line or its file".into(),
            items,
            highlighted: nearest,
            empty_text: Some("No matching bookmarks".into()),
            ..QuickInputOptions::default()
        };
        let (shown, chosen) = (places.clone(), places);
        let hooks = QuickInputHooks {
            highlighted: Some(Box::new(move |this, index, _, cx| {
                let place = shown
                    .get(index)
                    .filter(|place| active.as_ref() == Some(&place.path))
                    .map(|place| Peek::Line(place.line));
                this.preview_place(place, cx);
            })),
            dismissed: Some(Box::new(|this, window, cx| {
                this.finish_preview(false, cx);
                this.focus_active(window, cx);
            })),
            ..QuickInputHooks::default()
        };
        self.show_quick_input_full(
            options,
            window,
            cx,
            move |this, _, item, _, window, cx| {
                this.finish_preview(true, cx);
                if let Some(place) = item.and_then(|item| chosen.get(item)) {
                    this.jump_to_bookmark(place, window, cx);
                }
            },
            hooks,
        );
    }

    // --- The list --------------------------------------------------------

    /// The bookmark on `line` of `editor` was clicked, which takes it away.
    pub(super) fn bookmark_requested(
        &mut self,
        editor: &Entity<EditorView>,
        line: usize,
        cx: &mut Context<Self>,
    ) {
        let Some(path) = editor.read(cx).path().map(Path::to_path_buf) else {
            return;
        };
        if self.bookmarks.marks.remove(&path, line) {
            self.bookmarks_changed(&path, cx);
        }
    }

    /// What the Bookmarks view asks.
    fn bookmarks_event(
        &mut self,
        event: &BookmarksEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            BookmarksEvent::Open { path, line } => {
                self.open_file_at(path, Some(to_one_based(*line)), None, window, cx);
            }
            BookmarksEvent::EditLabel { path, line } => {
                self.ask_bookmark_label(path.clone(), *line, window, cx);
            }
            BookmarksEvent::Remove { path, line } => {
                if self.bookmarks.marks.remove(path, *line) {
                    self.bookmarks_changed(path, cx);
                }
            }
            BookmarksEvent::ClearFile(path) => {
                self.clear_bookmarks_of(path, cx);
            }
            BookmarksEvent::ClearAll => self.clear_all_bookmarks(&ClearAllBookmarks, window, cx),
        }
    }

    /// The Bookmarks view comes on screen or goes off it, which is when it looks for the things
    /// to do. Asked as the window is drawn.
    pub(super) fn sync_bookmarks_visibility(&mut self, cx: &mut Context<Self>) {
        let shown = self.sidebar.visible && self.sidebar.view == SidebarView::Bookmarks;
        if shown != self.bookmarks.shown {
            self.bookmarks.shown = shown;
            self.bookmarks
                .panel
                .update(cx, |panel, cx| panel.set_shown(shown, cx));
        }
    }

    /// Hands the view the bookmarks as they are.
    pub(super) fn sync_bookmarks_panel(&self, cx: &mut Context<Self>) {
        let roots: Vec<PathBuf> = self
            .projects
            .iter()
            .map(|project| project.root.clone())
            .collect();
        let files: Vec<MarkedFile> = self
            .bookmarks
            .marks
            .files()
            .map(|path| {
                let (name, dir) = roots::describe_file(&roots, path);
                MarkedFile {
                    path: path.to_path_buf(),
                    name,
                    dir,
                    bookmarks: self.bookmarks.marks.of(path).to_vec(),
                }
            })
            .collect();
        self.bookmarks
            .panel
            .update(cx, |panel, cx| panel.set_bookmarks(files, cx));
    }

    /// Tells the view which folders to look through for the things to do and for what, as the
    /// folders and the settings are now.
    pub(super) fn sync_todo(&self, cx: &mut Context<Self>) {
        let editor = &self.window_settings.editor;
        let tags: Vec<ListedTag> = comment_tags::listed(&editor.comment_tags)
            .into_iter()
            .map(|(name, color)| ListedTag { name, color })
            .collect();
        let (roots, on) = (self.search_roots(), editor.todo_tree);
        self.bookmarks
            .panel
            .update(cx, |panel, cx| panel.set_todo(roots, tags, on, cx));
    }

    /// A file was saved: the things to do are looked for again soon, and what the bookmarks of
    /// the file stand on is read again.
    pub(super) fn bookmarks_saved(&mut self, editor: &Entity<EditorView>, cx: &mut Context<Self>) {
        self.bookmarks.panel.update(cx, BookmarksPanel::file_saved);
        let Some(path) = editor.read(cx).path().map(Path::to_path_buf) else {
            return;
        };
        let texts = bookmark_lines(editor, &path, &self.bookmarks.marks, cx);
        let changed = self.bookmarks.marks.retarget(&path, |mark| {
            texts
                .iter()
                .find(|(line, _)| *line == mark.line)
                .map(|(line, text)| mark.moved(*line, text))
        });
        if changed {
            self.bookmarks_changed(&path, cx);
        }
    }

    // --- Following the text ----------------------------------------------

    /// Shows the bookmarks of the file of `editor`, on the lines its text has now. A file that
    /// opens takes its bookmarks back to where their text is, which a change made while it was
    /// closed may have moved.
    pub(super) fn apply_bookmark_marks(
        &mut self,
        editor: &Entity<EditorView>,
        cx: &mut Context<Self>,
    ) {
        let Some(path) = editor.read(cx).path().map(Path::to_path_buf) else {
            return;
        };
        if self.bookmarks.marks.of(&path).is_empty() {
            return;
        }
        let view = editor.read(cx);
        let buffer = view.editor().buffer();
        let count = buffer.line_count();
        let changed = self.bookmarks.marks.retarget(&path, |mark| {
            let line = reanchor(mark, count, |line| buffer.line(line).to_string())?;
            Some(mark.moved(line, &mark.text))
        });
        drop(buffer);
        // An editor that is just opening is not among the window's yet.
        let marks = self.bookmark_marks_of(&path);
        editor.update(cx, |view, cx| view.set_bookmarks(marks, cx));
        if changed {
            self.bookmarks_changed(&path, cx);
        } else {
            self.sync_bookmark_marks(&path, cx);
        }
    }

    /// The text of `editor` changed: the breakpoints and the bookmarks go with their lines.
    pub(super) fn follow_marked_lines(
        &mut self,
        editor: &Entity<EditorView>,
        cx: &mut Context<Self>,
    ) {
        self.follow_breakpoints(editor, cx);
        self.follow_bookmarks(editor, cx);
    }

    /// The text of the file of `editor` changed: the bookmarks go with their lines, and a line an
    /// edit rewrote is looked for by its text nearby.
    pub(super) fn follow_bookmarks(&mut self, editor: &Entity<EditorView>, cx: &mut Context<Self>) {
        let view = editor.read(cx);
        if !view.has_bookmarks() {
            return;
        }
        let Some(path) = view.path().map(Path::to_path_buf) else {
            return;
        };
        let moves = view.bookmark_moves();
        let buffer = view.editor().buffer();
        let count = buffer.line_count();
        let changed = self.bookmarks.marks.retarget(&path, |mark| {
            let mapped = moves
                .iter()
                .find(|(was, _)| *was == mark.line)
                .and_then(|(_, now)| *now)
                .filter(|now| *now < count);
            let line = mapped.or_else(|| {
                find_anchor(&mark.text, mark.line, count, |line| {
                    buffer.line(line).to_string()
                })
            })?;
            Some(mark.moved(line, &mark.text))
        });
        drop(buffer);
        if changed {
            self.bookmarks_changed(&path, cx);
        } else {
            // The editor counts the edits from when it last was told.
            self.sync_bookmark_marks(&path, cx);
        }
    }

    /// The bookmarks of `path` as they were before its file was read from disk again, which the
    /// edits that replaced the text cannot follow: put back, then taken to the lines their text
    /// is on.
    pub(super) fn restore_bookmarks_after_reload(
        &mut self,
        editor: &Entity<EditorView>,
        before: Vec<Bookmark>,
        cx: &mut Context<Self>,
    ) {
        let Some(path) = editor.read(cx).path().map(Path::to_path_buf) else {
            return;
        };
        if before.is_empty() {
            return;
        }
        self.bookmarks.marks.replace_file(&path, before);
        self.apply_bookmark_marks(editor, cx);
        self.bookmarks_changed(&path, cx);
    }

    /// The bookmarks of the file of `editor`, kept to be put back after a reload.
    pub(super) fn bookmarks_of_file(
        &self,
        editor: &Entity<EditorView>,
        cx: &Context<Self>,
    ) -> Vec<Bookmark> {
        editor
            .read(cx)
            .path()
            .map_or_else(Vec::new, |path| self.bookmarks.marks.of(path).to_vec())
    }

    /// The bookmarks of `path` changed: the editors, the view and the saved state all learn it.
    fn bookmarks_changed(&mut self, path: &Path, cx: &mut Context<Self>) {
        self.sync_bookmark_marks(path, cx);
        self.sync_bookmarks_panel(cx);
        self.persist_bookmarks(cx);
        cx.notify();
    }

    /// The bookmarks of `path` as the editors draw them.
    fn bookmark_marks_of(&self, path: &Path) -> Vec<BookmarkMark> {
        self.bookmarks
            .marks
            .of(path)
            .iter()
            .map(|mark| BookmarkMark {
                line: mark.line,
                label: mark.label.clone(),
            })
            .collect()
    }

    /// Shows the bookmarks of `path` in every editor of the file.
    fn sync_bookmark_marks(&self, path: &Path, cx: &mut Context<Self>) {
        let marks = self.bookmark_marks_of(path);
        let editors: Vec<_> = self
            .hosts()
            .filter(|editor| editor.read(cx).path() == Some(path))
            .cloned()
            .collect();
        for editor in editors {
            editor.update(cx, |view, cx| view.set_bookmarks(marks.clone(), cx));
        }
    }

    /// Each folder keeps the bookmarks of its own files.
    fn persist_bookmarks(&mut self, cx: &mut Context<Self>) {
        let roots: Vec<PathBuf> = self
            .projects
            .iter()
            .map(|project| project.root.clone())
            .filter(|root| !vireo_remote::is_remote_path(root))
            .collect();
        for root in roots {
            let kept = self.bookmarks.marks.within(&root);
            self.remember_bookmarks(&root, &kept, cx);
        }
    }

    /// The folders were opened, closed or replaced: the bookmarks are those of the folders there
    /// are now, which bring theirs back from the saved state.
    pub(super) fn reset_bookmarks(&mut self, cx: &mut Context<Self>) {
        let roots: Vec<PathBuf> = self
            .projects
            .iter()
            .map(|project| project.root.clone())
            .filter(|root| !vireo_remote::is_remote_path(root))
            .collect();
        let before: Vec<PathBuf> = self
            .bookmarks
            .marks
            .files()
            .map(Path::to_path_buf)
            .collect();
        // A file open on its own keeps its bookmarks for as long as it is open.
        let open: Vec<PathBuf> = self
            .hosts()
            .filter_map(|editor| editor.read(cx).path().map(Path::to_path_buf))
            .collect();
        self.bookmarks.marks.retain_files(|file| {
            roots.iter().any(|root| file.starts_with(root)) || open.iter().any(|path| path == file)
        });
        for root in &roots {
            let known = self.bookmarks.marks.within(root);
            if known.is_empty() {
                let remembered = self.remembered_bookmarks(root);
                self.bookmarks.marks.absorb(remembered);
            }
        }
        let editors: Vec<_> = self.hosts().cloned().collect();
        for editor in &editors {
            self.apply_bookmark_marks(editor, cx);
        }
        // What went with a folder leaves the editors that showed it.
        for path in before {
            self.sync_bookmark_marks(&path, cx);
        }
        self.sync_bookmarks_panel(cx);
        self.sync_todo(cx);
    }
}

/// The text of `line` of the file of `editor`.
fn line_text(editor: &Entity<EditorView>, line: usize, cx: &Context<Workspace>) -> String {
    let view = editor.read(cx);
    let buffer = view.editor().buffer();
    if line < buffer.line_count() {
        buffer.line(line).to_string()
    } else {
        String::new()
    }
}

/// The lines the bookmarks of `path` are on, with the text they have in `editor`.
fn bookmark_lines(
    editor: &Entity<EditorView>,
    path: &Path,
    marks: &Bookmarks,
    cx: &Context<Workspace>,
) -> Vec<(usize, String)> {
    marks
        .of(path)
        .iter()
        .map(|mark| (mark.line, line_text(editor, mark.line, cx)))
        .collect()
}

/// A line counted from zero, as the one-based number a file is opened at.
fn to_one_based(line: usize) -> u32 {
    u32::try_from(line + 1).unwrap_or(u32::MAX)
}

/// A bookmark as a row of the quick pick: its name or its line, and where it is.
fn bookmark_item(
    roots: &[PathBuf],
    path: &Path,
    mark: &Bookmark,
    cx: &Context<Workspace>,
) -> QuickItem {
    let (name, dir) = roots::describe_file(roots, path);
    let label = match caption(mark, &mark.text) {
        "" => format!("Line {}", mark.line + 1),
        text => text.to_owned(),
    };
    let place = if dir.is_empty() {
        name.clone()
    } else {
        format!("{dir}{}{name}", std::path::MAIN_SEPARATOR)
    };
    QuickItem {
        file_icon: Some(file_icons::of_name(&name, IconName::File, cx)),
        label: SharedString::from(label),
        detail: format!("{place}:{}", mark.line + 1).into(),
        ..QuickItem::default()
    }
}
