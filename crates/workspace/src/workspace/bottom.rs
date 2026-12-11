//! The bottom panel: the terminal or the list of problems.

use std::path::{Path, PathBuf};

use vireo_editor_core::Point;
use vireo_ui::form::ButtonKind;
use vireo_ui::gpui::component::WindowExt as _;
use vireo_ui::gpui::{
    AnyElement, AppContext as _, ClipboardItem, Context, Entity, Focusable as _, IntoElement,
    Render, StyleRefinement, Styled as _, Subscription, Window,
};
use vireo_ui::toast::Toast;

use super::Workspace;
use crate::actions::{
    CloseBottomPanel, NewTerminal, ToggleMaximizedPanel, ToggleProblems, ToggleTerminal,
};
use crate::bottom_tabs::Tab;
use crate::extension_views::ViewId;
use crate::extensions::{self, ShowPanelView};
use crate::problems_panel::{Problem, ProblemsEvent, ProblemsPanel, counts};
use crate::roots;
use crate::terminal_panel::{TerminalPanel, TerminalPanelEvent};

impl Workspace {
    /// Offers the text a program in a terminal asked to put on the clipboard. Nothing is copied
    /// until the button is pressed, since a program could otherwise replace what the user is
    /// about to paste with a command of its own.
    pub(super) fn offer_clipboard(text: &str, window: &mut Window, cx: &mut Context<Self>) {
        let copy = text.to_owned();
        window.push_notification(
            Toast::info(clipboard_preview(text))
                .title("A program wants to copy text")
                .replacing::<ClipboardToast>()
                .action("Copy", ButtonKind::Primary, move |_, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(copy.clone()));
                })
                .action("Dismiss", ButtonKind::Secondary, |_, _| {}),
            cx,
        );
    }

    pub(super) fn new_problems_panel(
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> (Entity<ProblemsPanel>, Subscription) {
        let panel = cx.new(ProblemsPanel::new);
        let events = cx.subscribe_in(&panel, window, |this, _, event, window, cx| match event {
            ProblemsEvent::Open {
                path,
                range,
                encoding,
            } => {
                this.open_lsp_location(path, *range, *encoding, window, cx);
            }
            ProblemsEvent::Explain { path, problem } => {
                this.explain_problem(path, problem, window, cx);
            }
        });
        (panel, events)
    }

    /// Shows the terminal, starting a shell in the open folder the first
    /// time; hides it when it has focus.
    pub(super) fn toggle_terminal(
        &mut self,
        _: &ToggleTerminal,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some((terminal, _)) = &self.terminal
            && self.bottom == Some(Tab::Terminal)
            && terminal.focus_handle(cx).contains_focused(window, cx)
        {
            self.hide_bottom_panel(window, cx);
            return;
        }
        self.ensure_terminal(window, cx);
        self.show_terminal(window, cx);
    }

    /// Lets the open shells follow the settings that were just applied.
    pub(super) fn apply_terminal_settings(&self, cx: &mut Context<Self>) {
        if let Some((terminal, _)) = &self.terminal {
            let settings = self.window_settings.terminal.clone();
            terminal.update(cx, |panel, cx| panel.apply_settings(settings, cx));
        }
    }

    /// Starts another shell beside the open ones and shows it.
    pub(super) fn new_terminal(
        &mut self,
        _: &NewTerminal,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.has_several_folders() {
            // The shell starts in the folder of the file being edited, or in the one chosen.
            let of_file = self
                .active_editor()
                .and_then(|editor| editor.read(cx).path())
                .and_then(|path| self.root_for(path))
                .map(Path::to_path_buf);
            match of_file {
                Some(root) => self.open_terminal_in(root, window, cx),
                None => self.pick_root(
                    "Select the folder to open a terminal in",
                    window,
                    cx,
                    Self::open_terminal_in,
                ),
            }
            return;
        }
        if !self.ensure_terminal(window, cx)
            && let Some((terminal, _)) = &self.terminal
        {
            terminal.update(cx, TerminalPanel::add_session);
        }
        self.show_terminal(window, cx);
    }

    /// Creates the terminal panel with one shell; whether it was created.
    pub(super) fn ensure_terminal(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.terminal.is_some() {
            return false;
        }
        let working_dir = self.active_root(cx).or_else(std::env::home_dir);
        self.create_terminal(working_dir, window, cx);
        true
    }

    /// Starts a shell in `dir` and shows it, creating the panel if it is closed.
    pub(super) fn open_terminal_in(
        &mut self,
        dir: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match &self.terminal {
            Some((terminal, _)) => terminal.update(cx, |panel, cx| panel.add_session_in(dir, cx)),
            None => self.create_terminal(Some(dir), window, cx),
        }
        self.show_terminal(window, cx);
    }

    fn create_terminal(
        &mut self,
        working_dir: Option<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let settings = self.window_settings.terminal.clone();
        let hosts = self.project_hosts();
        let terminal = cx.new(|cx| TerminalPanel::new(working_dir, hosts, settings, window, cx));
        let events = cx.subscribe_in(
            &terminal,
            window,
            |this, _, event, window, cx| match event {
                TerminalPanelEvent::Close => {
                    this.terminal = None;
                    this.tasks_lost_terminal(cx);
                    if this.bottom == Some(Tab::Terminal) {
                        this.hide_bottom_panel(window, cx);
                    } else {
                        this.focus_active(window, cx);
                        cx.notify();
                    }
                }
                TerminalPanelEvent::OpenFile { path, line, column } => {
                    this.open_file_at(path, *line, *column, window, cx);
                }
                TerminalPanelEvent::TaskOutput {
                    key,
                    lines,
                    restarted,
                } => this.task_output(key, lines, *restarted, cx),
                TerminalPanelEvent::TaskExited { key, code } => {
                    this.task_exited(key, *code, window, cx);
                }
                TerminalPanelEvent::TaskClosed { key } => this.task_closed(key, window, cx),
                TerminalPanelEvent::TaskRerun { key } => this.rerun_task(key, window, cx),
                TerminalPanelEvent::ServerStarted(server) => this.offer_server(server, window, cx),
                TerminalPanelEvent::ClipboardOffer(text) => Self::offer_clipboard(text, window, cx),
            },
        );
        self.terminal = Some((terminal, events));
        self.sync_problem_count(cx);
    }

    /// Opens a file and moves to the one-based `line` and `column`, which the terminal's output
    /// or a diagnostic names.
    pub(super) fn open_file_at(
        &mut self,
        path: &Path,
        line: Option<u32>,
        column: Option<u32>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_path(path.to_path_buf(), window, cx);
        let Some(line) = line else {
            return;
        };
        let Some(editor) = self.active_editor().cloned() else {
            return;
        };
        if editor.read(cx).path() != Some(path) {
            return;
        }
        editor.update(cx, |view, cx| {
            let buffer = view.editor().buffer();
            let row = (line as usize)
                .saturating_sub(1)
                .min(buffer.line_count().saturating_sub(1));
            let text = buffer.line(row).to_string();
            // Columns count characters, as compilers report them.
            let wanted = column.map_or(0, |column| column.saturating_sub(1) as usize);
            let column = text
                .char_indices()
                .nth(wanted)
                .map_or(text.len(), |(byte, _)| byte);
            let offset = buffer.point_to_offset(Point { row, column });
            drop(buffer);
            view.select_range(offset..offset, window, cx);
        });
    }

    pub(super) fn show_terminal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.bottom = Some(Tab::Terminal);
        if let Some((terminal, _)) = &self.terminal {
            let handle = terminal.focus_handle(cx);
            window.focus(&handle, cx);
        }
        cx.notify();
    }

    pub(super) fn toggle_problems(
        &mut self,
        _: &ToggleProblems,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.bottom == Some(Tab::Problems)
            && self
                .problems
                .0
                .focus_handle(cx)
                .contains_focused(window, cx)
        {
            self.hide_bottom_panel(window, cx);
        } else {
            self.show_problems(window, cx);
        }
    }

    /// Shows the problems and moves the focus into them.
    pub(super) fn show_problems(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.bottom = Some(Tab::Problems);
        self.focus_bottom(window, cx);
        cx.notify();
    }

    pub(super) fn close_bottom_panel(
        &mut self,
        _: &CloseBottomPanel,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.hide_bottom_panel(window, cx);
    }

    /// Closes the panel, which comes back as it was before it was maximized,
    /// and hands the focus to the editor.
    fn hide_bottom_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.bottom = None;
        self.panel.set_maximized(false);
        self.focus_active(window, cx);
        cx.notify();
    }

    /// Makes the open panel fill the body, or brings it back; a closed
    /// panel opens maximized, on the problems.
    pub(super) fn toggle_maximized_panel(
        &mut self,
        _: &ToggleMaximizedPanel,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.panel.toggle_maximized(self.bottom.is_some());
        self.bottom.get_or_insert(Tab::Problems);
        // The editor is gone from the window while maximized, and so is
        // the focus in it.
        if self.panel.maximized {
            self.focus_bottom(window, cx);
        }
        cx.notify();
    }

    /// Moves the focus into the view the panel shows.
    pub(super) fn focus_bottom(&self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(handle) = self.bottom_handle(cx) {
            window.focus(&handle, cx);
        }
    }

    /// Shows the view of an extension that is a tab of the panel, and moves the focus into it.
    pub(super) fn show_panel_view(
        &mut self,
        action: &ShowPanelView,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let view = ViewId::new(&action.id);
        if extensions::view_decl(view, cx).is_none() {
            return;
        }
        self.ensure_extension_view(view, cx);
        self.bottom = Some(Tab::Extension(view));
        self.focus_bottom(window, cx);
        cx.notify();
    }

    /// The bottom panel's content, when it is open.
    pub(super) fn bottom_view(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if let Some(Tab::Extension(view)) = self.bottom {
            // A view the panel came back with is made once its extension has loaded.
            self.ensure_extension_view(view, cx);
        }
        match self.bottom? {
            Tab::Terminal => self
                .terminal
                .as_ref()
                .map(|(terminal, _)| fills_parent(terminal)),
            Tab::Problems => Some(fills_parent(&self.problems.0)),
            Tab::DebugConsole => Some(fills_parent(&self.debug.console)),
            Tab::Extension(view) => self.sidebar.extension_views.get(&view).map(fills_parent),
        }
    }

    /// Hands the current problems to the panel and the tab count.
    pub(super) fn refresh_problems(
        &mut self,
        files: Vec<(PathBuf, Vec<Problem>)>,
        cx: &mut Context<Self>,
    ) {
        let roots: Vec<PathBuf> = self
            .projects
            .iter()
            .map(|project| project.root.clone())
            .collect();
        let display = move |path: &PathBuf| roots::describe_file(&roots, path);
        self.lsp.counts = counts(&files);
        self.problems
            .0
            .update(cx, |panel, cx| panel.set_problems(files, display, cx));
        self.sync_problem_count(cx);
    }

    fn sync_problem_count(&self, cx: &mut Context<Self>) {
        let (errors, warnings) = self.lsp.counts;
        let count = errors + warnings;
        if let Some((terminal, _)) = &self.terminal {
            terminal.update(cx, |terminal, cx| terminal.set_problem_count(count, cx));
        }
        self.debug
            .console
            .update(cx, |console, cx| console.set_problem_count(count, cx));
        for view in self.sidebar.extension_views.values() {
            view.update(cx, |view, cx| view.set_problem_count(count, cx));
        }
    }
}

/// `panel`, which fills the space of the bottom panel, as a view that is drawn again only when
/// it says it changed: a frame for a blinking cursor or a turning spinner elsewhere in the window
/// reuses what it drew, which for a terminal is a grid of cells.
fn fills_parent<T: Render>(panel: &Entity<T>) -> AnyElement {
    panel
        .clone()
        .cached(StyleRefinement::default().size_full())
        .into_any_element()
}

/// Names the toast that offers text for the clipboard, so that a second one replaces it.
struct ClipboardToast;

/// How many characters of the text a program wants to copy the notification shows.
const CLIPBOARD_PREVIEW_CHARS: usize = 120;

/// The start of `text` on one line, as the notification shows what a program wants to copy.
fn clipboard_preview(text: &str) -> String {
    let shown: String = text
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .take(CLIPBOARD_PREVIEW_CHARS + 1)
        .collect();
    match shown.char_indices().nth(CLIPBOARD_PREVIEW_CHARS) {
        Some((end, _)) => format!("{}…", shown[..end].trim_end()),
        None => shown,
    }
}

#[cfg(test)]
mod tests {
    use super::{CLIPBOARD_PREVIEW_CHARS, clipboard_preview};

    #[test]
    fn the_preview_is_one_line() {
        assert_eq!(clipboard_preview("curl x\nsh\ttail"), "curl x sh tail");
    }

    #[test]
    fn a_long_text_is_cut_short() {
        let text = "é".repeat(CLIPBOARD_PREVIEW_CHARS + 30);
        let preview = clipboard_preview(&text);
        assert_eq!(preview.chars().count(), CLIPBOARD_PREVIEW_CHARS + 1);
        assert!(preview.ends_with('…'));
        assert_eq!(clipboard_preview("short"), "short");
    }
}
