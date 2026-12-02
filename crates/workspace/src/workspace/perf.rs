//! The performance overlay's place in the window, and what a scripted run measures through it.

use std::path::{Path, PathBuf};

use vireo_search::IndexStatus;
use vireo_ui::gpui::{AppContext as _, Context, Window};

use super::Workspace;
use crate::actions::TogglePerformanceOverlay;
use crate::perf_overlay::{Capture, PerfOverlay, Services};

impl Workspace {
    /// Shows the overlay in a corner of the window, or hides it. Hidden, it
    /// does not exist: nothing is measured and nothing is kept.
    pub(super) fn toggle_performance_overlay(
        &mut self,
        _: &TogglePerformanceOverlay,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let on = self.perf_overlay.is_none();
        self.set_performance_overlay(on, cx);
    }

    /// Shows the overlay or hides it; a hidden one does not exist.
    pub(crate) fn set_performance_overlay(&mut self, on: bool, cx: &mut Context<Self>) {
        if on {
            if self.perf_overlay.is_none() {
                self.show_performance_overlay(cx);
            }
        } else {
            self.perf_overlay = None;
        }
        cx.notify();
    }

    /// Shows the overlay from the start in a window opened with `VIREO_PERF`
    /// set, so that a run can be measured without a hand on the window.
    pub(super) fn show_overlay_if_asked(&mut self, cx: &mut Context<Self>) {
        if std::env::var_os("VIREO_PERF").is_some() {
            self.show_performance_overlay(cx);
        }
    }

    fn show_performance_overlay(&mut self, cx: &mut Context<Self>) {
        let (workspace, services) = (cx.entity().downgrade(), self.perf_services());
        self.perf_overlay = Some(cx.new(|cx| PerfOverlay::new(workspace, services, cx)));
    }

    /// What the overlay shows of the search index and the language servers.
    pub(crate) fn perf_services(&self) -> Services {
        Services {
            index: self
                .projects
                .first()
                .map_or(IndexStatus::Off, |project| project.search_index.status()),
            servers: self
                .running_servers()
                .iter()
                .map(|server| server.name().to_owned())
                .collect(),
        }
    }
}

/// How a file stands in the window, for a scripted run.
pub(crate) struct FileState {
    /// A frame that drew an editor has been painted since the capture started.
    pub drawn: bool,
    /// The number of lines it holds so far.
    pub lines: usize,
    /// Only the start of it is there, and the rest is being read.
    pub loading: bool,
}

/// What a scripted run asks of the window; see `perf_run`.
impl Workspace {
    /// Opens `path` as a file picked in the explorer is opened.
    pub(crate) fn perf_open(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        self.open_path(path, window, cx);
    }

    /// Starts keeping every frame and key the overlay sees, which shows it first when it is off.
    pub(crate) fn perf_start_capture(&mut self, cx: &mut Context<Self>) {
        self.set_performance_overlay(true, cx);
        if let Some(overlay) = &self.perf_overlay {
            overlay.read(cx).start_capture();
        }
    }

    /// What the overlay saw since [`Workspace::perf_start_capture`].
    pub(crate) fn perf_finish_capture(&mut self, cx: &mut Context<Self>) -> Capture {
        self.perf_overlay
            .as_ref()
            .map(|overlay| overlay.read(cx).finish_capture())
            .unwrap_or_default()
    }

    /// How the file `path` stands in the window, when it is open.
    pub(crate) fn perf_file_state(&self, path: &Path, cx: &Context<Self>) -> Option<FileState> {
        let view = self.open_editor(path, cx)?.read(cx);
        Some(FileState {
            drawn: self
                .perf_overlay
                .as_ref()
                .is_some_and(|overlay| overlay.read(cx).captured_editor_frames() > 0),
            lines: view.editor().buffer().line_count(),
            loading: view.is_loading(),
        })
    }

    /// Scrolls the active editor so that `line` is at the top.
    pub(crate) fn perf_scroll_to(&mut self, line: f32, cx: &mut Context<Self>) {
        if let Some(editor) = self.active_editor().cloned() {
            editor.update(cx, |editor, cx| editor.scroll_to_line(line, cx));
        }
    }

    /// Puts the cursor of the active editor at the start of `line` and shows it.
    #[expect(
        clippy::cast_precision_loss,
        reason = "a line of a file a scripted run opens"
    )]
    pub(crate) fn perf_put_cursor_at(&mut self, line: usize, cx: &mut Context<Self>) {
        if let Some(editor) = self.active_editor().cloned() {
            editor.update(cx, |editor, cx| {
                let offset = editor.editor().buffer().rope().line_to_byte(line);
                editor.editor_mut(cx).set_cursor(offset, false);
                editor.scroll_to_line(line as f32, cx);
            });
        }
    }
}
