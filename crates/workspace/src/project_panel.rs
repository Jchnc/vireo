//! File tree of the open folder.
//!
//! Directories are listed lazily, one level at a time, when first expanded,
//! so opening a large folder costs no more than listing its top level.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use vireo_fs::Fs;
use vireo_project::{DirEntry, EntryKind, IgnoreCache, PathChange, list_dir, list_dir_with};
// The derive inside `actions!` expands to `gpui::...` paths.
use vireo_ui::gpui;
use vireo_ui::gpui::component::{ActiveTheme as _, Icon, IconName, Sizable as _, h_flex};
use vireo_ui::gpui::prelude::FluentBuilder as _;
use vireo_ui::gpui::{
    App, AppContext as _, ClickEvent, Context, EventEmitter, FocusHandle, Focusable,
    InteractiveElement as _, IntoElement, KeyBinding, ParentElement as _, Render, ScrollStrategy,
    SharedString, StatefulInteractiveElement as _, Styled as _, UniformListScrollHandle, Window,
    actions, div, px, uniform_list,
};

const KEY_CONTEXT: &str = "ProjectPanel";
const ROW_HEIGHT: f32 = 24.0;
const INDENT: f32 = 12.0;

actions!(
    project_panel,
    [SelectPrevious, SelectNext, Expand, Collapse, Confirm]
);

pub(crate) fn init(cx: &mut App) {
    let context = Some(KEY_CONTEXT);
    cx.bind_keys([
        KeyBinding::new("up", SelectPrevious, context),
        KeyBinding::new("down", SelectNext, context),
        KeyBinding::new("right", Expand, context),
        KeyBinding::new("left", Collapse, context),
        KeyBinding::new("enter", Confirm, context),
        KeyBinding::new("space", Confirm, context),
    ]);
}

/// What the tree asks of the workspace.
pub(crate) enum ProjectPanelEvent {
    /// Open a file in the editor. `focus` is false for a single click with
    /// the keyboard still in the tree.
    OpenFile { path: PathBuf, focus: bool },
}

#[derive(Debug, Clone, PartialEq)]
struct Row {
    path: PathBuf,
    name: SharedString,
    depth: usize,
    is_dir: bool,
    ignored: bool,
    expanded: bool,
}

/// The tree view over one folder.
pub(crate) struct ProjectPanel {
    root: PathBuf,
    /// Set for folders on another file system, listed through it; local
    /// folders use the faster direct listing.
    remote: Option<(Arc<dyn Fs>, IgnoreCache)>,
    // Children of every directory listed so far, including collapsed ones,
    // so that collapsing and expanding again is instant.
    children: HashMap<PathBuf, Arc<[DirEntry]>>,
    expanded: HashSet<PathBuf>,
    rows: Vec<Row>,
    selected: Option<PathBuf>,
    active_file: Option<PathBuf>,
    scroll: UniformListScrollHandle,
    focus_handle: FocusHandle,
}

impl EventEmitter<ProjectPanelEvent> for ProjectPanel {}

impl Focusable for ProjectPanel {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl ProjectPanel {
    pub(crate) fn new(
        root: PathBuf,
        remote: Option<(Arc<dyn Fs>, IgnoreCache)>,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut this = Self {
            expanded: HashSet::from([root.clone()]),
            root: root.clone(),
            remote,
            children: HashMap::new(),
            rows: Vec::new(),
            selected: None,
            active_file: None,
            scroll: UniformListScrollHandle::new(),
            focus_handle: cx.focus_handle(),
        };
        this.load(root, cx);
        this
    }

    /// Lists `dir` in the background and rebuilds the rows when done.
    fn load(&mut self, dir: PathBuf, cx: &mut Context<Self>) {
        let root = self.root.clone();
        let remote = self.remote.clone();
        let task = cx.background_spawn({
            let dir = dir.clone();
            async move {
                match remote {
                    Some((fs, cache)) => list_dir_with(fs.as_ref(), &cache, &root, &dir).await,
                    None => list_dir(&root, &dir),
                }
            }
        });
        cx.spawn(async move |this, cx| {
            let entries = match task.await {
                Ok(entries) => entries,
                Err(err) => {
                    tracing::debug!(dir = %dir.display(), "cannot list directory: {err}");
                    Vec::new()
                }
            };
            let _ = this.update(cx, |this, cx| {
                this.children.insert(dir, entries.into());
                this.rebuild_rows();
                cx.notify();
            });
        })
        .detach();
    }

    fn rebuild_rows(&mut self) {
        self.rows = build_rows(&self.root, &self.children, &self.expanded);
    }

    fn set_expanded(&mut self, dir: &Path, expanded: bool, cx: &mut Context<Self>) {
        if expanded {
            self.expanded.insert(dir.to_path_buf());
            if self.children.contains_key(dir) {
                self.rebuild_rows();
            } else {
                self.load(dir.to_path_buf(), cx);
            }
        } else {
            self.expanded.remove(dir);
            self.rebuild_rows();
        }
        cx.notify();
    }

    /// Highlights the file shown in the editor and expands its folders.
    pub(crate) fn set_active_file(&mut self, path: Option<&Path>, cx: &mut Context<Self>) {
        let path = path.filter(|path| path.starts_with(&self.root));
        if self.active_file.as_deref() == path {
            return;
        }
        self.active_file = path.map(Path::to_path_buf);
        if let Some(path) = path {
            for ancestor in path.ancestors().skip(1) {
                if ancestor == self.root || !ancestor.starts_with(&self.root) {
                    break;
                }
                if self.expanded.insert(ancestor.to_path_buf())
                    && !self.children.contains_key(ancestor)
                {
                    self.load(ancestor.to_path_buf(), cx);
                }
            }
            self.selected = Some(path.to_path_buf());
            self.rebuild_rows();
            if let Some(index) = self.rows.iter().position(|row| row.path == path) {
                self.scroll.scroll_to_item(index, ScrollStrategy::Nearest);
            }
        }
        cx.notify();
    }

    /// Re-lists the loaded directories that the changes touched.
    pub(crate) fn apply_changes(&mut self, changes: &[PathChange], cx: &mut Context<Self>) {
        let mut dirs = HashSet::new();
        for change in changes {
            if let Some(parent) = change.path.parent()
                && self.children.contains_key(parent)
            {
                dirs.insert(parent.to_path_buf());
            }
            // A directory that disappeared takes its cached listing with it.
            if !change.path.exists() {
                self.children
                    .retain(|dir, _| !dir.starts_with(&change.path));
                self.expanded.retain(|dir| !dir.starts_with(&change.path));
            }
        }
        for dir in dirs {
            self.load(dir, cx);
        }
    }

    fn selected_index(&self) -> Option<usize> {
        let selected = self.selected.as_ref()?;
        self.rows.iter().position(|row| &row.path == selected)
    }

    fn select_index(&mut self, index: usize, cx: &mut Context<Self>) {
        if let Some(row) = self.rows.get(index) {
            self.selected = Some(row.path.clone());
            self.scroll.scroll_to_item(index, ScrollStrategy::Nearest);
            cx.notify();
        }
    }

    fn select_previous(&mut self, _: &SelectPrevious, _: &mut Window, cx: &mut Context<Self>) {
        let index = self
            .selected_index()
            .map_or(0, |index| index.saturating_sub(1));
        self.select_index(index, cx);
    }

    fn select_next(&mut self, _: &SelectNext, _: &mut Window, cx: &mut Context<Self>) {
        let index = self.selected_index().map_or(0, |index| {
            (index + 1).min(self.rows.len().saturating_sub(1))
        });
        self.select_index(index, cx);
    }

    fn expand(&mut self, _: &Expand, _: &mut Window, cx: &mut Context<Self>) {
        let Some(index) = self.selected_index() else {
            return;
        };
        let row = self.rows[index].clone();
        if !row.is_dir {
            return;
        }
        if row.expanded {
            // Already open: step into the first child, as in other trees.
            if self
                .rows
                .get(index + 1)
                .is_some_and(|next| next.depth > row.depth)
            {
                self.select_index(index + 1, cx);
            }
        } else {
            self.set_expanded(&row.path, true, cx);
        }
    }

    fn collapse(&mut self, _: &Collapse, _: &mut Window, cx: &mut Context<Self>) {
        let Some(index) = self.selected_index() else {
            return;
        };
        let row = self.rows[index].clone();
        if row.is_dir && row.expanded {
            self.set_expanded(&row.path, false, cx);
        } else if let Some(parent) = row.path.parent()
            && parent != self.root
        {
            self.selected = Some(parent.to_path_buf());
            if let Some(index) = self.selected_index() {
                self.select_index(index, cx);
            }
        }
    }

    fn confirm(&mut self, _: &Confirm, _: &mut Window, cx: &mut Context<Self>) {
        let Some(index) = self.selected_index() else {
            return;
        };
        let row = self.rows[index].clone();
        if row.is_dir {
            self.set_expanded(&row.path, !row.expanded, cx);
        } else {
            cx.emit(ProjectPanelEvent::OpenFile {
                path: row.path,
                focus: true,
            });
        }
    }

    fn click_row(&mut self, index: usize, event: &ClickEvent, cx: &mut Context<Self>) {
        let Some(row) = self.rows.get(index).cloned() else {
            return;
        };
        self.selected = Some(row.path.clone());
        if row.is_dir {
            self.set_expanded(&row.path, !row.expanded, cx);
        } else {
            cx.emit(ProjectPanelEvent::OpenFile {
                path: row.path,
                focus: event.click_count() > 1,
            });
        }
        cx.notify();
    }

    fn render_rows(
        &mut self,
        range: std::ops::Range<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<impl IntoElement + use<>> {
        let theme = cx.theme().clone();
        let focused = self.focus_handle.is_focused(window);
        range
            .filter_map(|index| self.rows.get(index).cloned().map(|row| (index, row)))
            .map(|(index, row)| {
                let selected = self.selected.as_ref() == Some(&row.path);
                let active = self.active_file.as_ref() == Some(&row.path);
                let chevron = if row.expanded {
                    IconName::ChevronDown
                } else {
                    IconName::ChevronRight
                };
                let icon = match (row.is_dir, row.expanded) {
                    (true, true) => IconName::FolderOpen,
                    (true, false) => IconName::Folder,
                    (false, _) => IconName::File,
                };
                let text_color = if row.ignored {
                    theme.muted_foreground.opacity(0.7)
                } else if active || selected {
                    theme.foreground
                } else {
                    theme.sidebar_foreground.opacity(0.9)
                };
                let hover = theme.list_hover;
                #[expect(clippy::cast_precision_loss, reason = "tree depth is small")]
                let indent = 8.0 + row.depth as f32 * INDENT;

                h_flex()
                    .id(("row", index))
                    .h(px(ROW_HEIGHT))
                    .w_full()
                    .pl(px(indent))
                    .pr_2()
                    .gap_1()
                    .text_color(text_color)
                    .when(selected && focused, |el| {
                        el.bg(theme.list_active)
                            .border_1()
                            .border_color(theme.ring.opacity(0.6))
                    })
                    .when(selected && !focused, |el| el.bg(theme.list_active))
                    .when(!selected, |el| el.hover(move |style| style.bg(hover)))
                    .child(
                        div()
                            .flex_none()
                            .w(px(14.0))
                            .text_color(theme.muted_foreground)
                            .when(row.is_dir, |el| {
                                el.child(Icon::new(chevron).with_size(px(14.0)))
                            }),
                    )
                    .child(
                        Icon::new(icon)
                            .with_size(px(14.0))
                            .text_color(theme.muted_foreground),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .overflow_hidden()
                            .text_ellipsis()
                            .whitespace_nowrap()
                            .child(row.name),
                    )
                    .on_click(cx.listener(move |this, event, window, cx| {
                        window.focus(&this.focus_handle, cx);
                        this.click_row(index, event, cx);
                    }))
            })
            .collect()
    }
}

impl Render for ProjectPanel {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("project-panel")
            .key_context(KEY_CONTEXT)
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(Self::select_previous))
            .on_action(cx.listener(Self::select_next))
            .on_action(cx.listener(Self::expand))
            .on_action(cx.listener(Self::collapse))
            .on_action(cx.listener(Self::confirm))
            .size_full()
            .text_size(px(13.0))
            .child(
                uniform_list(
                    "project-rows",
                    self.rows.len(),
                    cx.processor(Self::render_rows),
                )
                .size_full()
                .py_1()
                .track_scroll(&self.scroll),
            )
    }
}

/// Flattens the listed directories into visible rows, depth first.
fn build_rows(
    root: &Path,
    children: &HashMap<PathBuf, Arc<[DirEntry]>>,
    expanded: &HashSet<PathBuf>,
) -> Vec<Row> {
    fn push(
        dir: &Path,
        depth: usize,
        children: &HashMap<PathBuf, Arc<[DirEntry]>>,
        expanded: &HashSet<PathBuf>,
        rows: &mut Vec<Row>,
    ) {
        let Some(entries) = children.get(dir) else {
            return;
        };
        for entry in entries.iter() {
            let is_dir = entry.kind == EntryKind::Dir;
            let is_expanded = is_dir && expanded.contains(&entry.path);
            rows.push(Row {
                path: entry.path.clone(),
                name: entry.name.clone().into(),
                depth,
                is_dir,
                ignored: entry.ignored,
                expanded: is_expanded,
            });
            if is_expanded {
                push(&entry.path, depth + 1, children, expanded, rows);
            }
        }
    }
    let mut rows = Vec::new();
    push(root, 0, children, expanded, &mut rows);
    rows
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;

    #[test]
    fn rows_follow_expansion() {
        let dir = tempfile::tempdir().expect("temp dir");
        let root = dir.path().to_path_buf();
        fs::create_dir(root.join("src")).expect("mkdir");
        fs::write(root.join("src/main.rs"), "").expect("write");
        fs::write(root.join("README.md"), "").expect("write");

        let list =
            |dir: &Path| -> Arc<[DirEntry]> { list_dir(&root, dir).expect("listable").into() };
        let names = |rows: &[Row]| {
            rows.iter()
                .map(|row| row.name.to_string())
                .collect::<Vec<_>>()
        };
        let mut children = HashMap::from([(root.clone(), list(&root))]);
        let mut expanded = HashSet::from([root.clone()]);

        let rows = build_rows(&root, &children, &expanded);
        assert_eq!(names(&rows), ["src", "README.md"]);
        assert!(rows[0].is_dir && !rows[0].expanded);

        // Expanded but not listed yet: nothing below it until the listing lands.
        expanded.insert(root.join("src"));
        assert_eq!(build_rows(&root, &children, &expanded).len(), 2);

        children.insert(root.join("src"), list(&root.join("src")));
        let rows = build_rows(&root, &children, &expanded);
        assert_eq!(names(&rows), ["src", "main.rs", "README.md"]);
        assert_eq!(rows[1].depth, 1);
        assert!(rows[0].expanded);
    }
}
