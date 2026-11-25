//! Settings that come with a folder: `.vireo/settings.json` and
//! `.editorconfig`, and keeping the window in step with them and with the
//! user's `settings.json` as they change.

use std::path::{Path, PathBuf};
use std::time::Duration;

use vireo_editor_view::{Diagnostic, DiagnosticDetails, EditorView, Severity};
use vireo_project::PathChange;
use vireo_ui::gpui::component::WindowExt as _;
use vireo_ui::gpui::{App, Context, Entity, Window};
use vireo_ui::toast::Toast;

use super::Workspace;
use super::project::ProjectSource;
use crate::actions::OpenFolderSettingsJson;
use crate::local_history;
use crate::settings::layers::{self, Analysis, Origin};
use crate::settings::{Settings, settings_path};
use crate::settings_view::Target;

/// How often the user's settings file is looked at for changes made by
/// other programs.
const POLL_INTERVAL: Duration = Duration::from_secs(1);

/// The name `.editorconfig` files have.
const EDITORCONFIG: &str = ".editorconfig";

/// The origin of the diagnostics the settings files get, apart from those of
/// a language server.
const DIAGNOSTICS_ORIGIN: &str = "settings";

/// How many ignored settings a notification names.
const IGNORED_SHOWN: usize = 3;

/// What a notification calls the file it is about.
#[derive(Clone, Copy, PartialEq, Eq)]
enum File {
    User,
    Folder,
    Workspace,
}

impl File {
    fn mistake(self) -> &'static str {
        match self {
            Self::User => "The settings file has a mistake",
            Self::Folder => "The folder's settings file has a mistake",
            Self::Workspace => "The workspace's settings have a mistake",
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::User => "settings.json",
            Self::Folder => ".vireo/settings.json",
            Self::Workspace => "The workspace file",
        }
    }
}

/// What a settings file that was read is told of.
#[derive(Debug, PartialEq, Eq)]
enum Notice {
    /// The mistake that keeps the file from being used.
    Mistake {
        title: &'static str,
        message: String,
    },
    /// The keys that are left out, one line each.
    Ignored { title: String, lines: Vec<String> },
    /// What took effect.
    Applied(String),
}

impl Notice {
    /// What there is to tell of `result`: the mistake that keeps the file from being used, the
    /// keys that are left out, or with `applied` what took effect. A file this window wrote
    /// itself is `own_change`: the keys it leaves out were told when the file was read, and
    /// telling them again at every change, of the zoom for one, would pile the notices up.
    fn of(
        file: File,
        result: Result<Analysis, String>,
        applied: Option<&str>,
        own_change: bool,
    ) -> Option<Self> {
        match result {
            Err(error) => Some(Self::Mistake {
                title: file.mistake(),
                message: format!("{error}. The settings in effect before stay in effect."),
            }),
            Ok(analysis) if analysis.ignored() > 0 => (!own_change).then(|| Self::Ignored {
                title: format!("{} has settings that are ignored", file.name()),
                lines: ignored_lines(&analysis, file == File::Workspace),
            }),
            Ok(_) => applied.map(|applied| Self::Applied(applied.to_owned())),
        }
    }

    fn toast(self) -> Toast {
        match self {
            Self::Mistake { title, message } => Toast::error(message).title(title),
            Self::Ignored { title, lines } => Toast::warning(lines.join("\n")).title(title),
            Self::Applied(applied) => Toast::success(applied),
        }
    }
}

/// Tells what became of a settings file that was read; see [`Notice::of`].
fn report(
    file: File,
    result: Result<Analysis, String>,
    applied: Option<&str>,
    own_change: bool,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    if let Some(notice) = Notice::of(file, result, applied, own_change) {
        notify(notice.toast(), window, cx);
    }
}

/// What a notification says of the keys of a file that are left out: the first
/// few, each with its place in the file unless `placeless`, and how many more.
fn ignored_lines(analysis: &Analysis, placeless: bool) -> Vec<String> {
    let ignored = analysis.ignored();
    let mut lines: Vec<String> = analysis
        .problems
        .iter()
        .take(IGNORED_SHOWN)
        .map(|problem| {
            let message = capitalized(&problem.message);
            let stop = if message.ends_with(['.', '?', ')']) {
                ""
            } else {
                "."
            };
            if placeless {
                format!("{message}{stop}")
            } else {
                format!("Line {}: {message}{stop}", problem.line)
            }
        })
        .collect();
    if ignored > IGNORED_SHOWN {
        lines.push(format!("…and {} more.", ignored - IGNORED_SHOWN));
    }
    lines
}

/// Shows `toast` once the window can, as a window that is just opening has
/// no root to show it in yet.
fn notify(toast: Toast, window: &mut Window, cx: &mut Context<Workspace>) {
    window.defer(cx, move |window, cx| window.push_notification(toast, cx));
}

/// `text` with its first letter capitalized.
fn capitalized(text: &str) -> String {
    let mut chars = text.chars();
    chars.next().map_or_else(String::new, |first| {
        first.to_uppercase().chain(chars).collect()
    })
}

impl Workspace {
    /// The first folder, when it is on this machine: only those can have
    /// settings files of their own. The settings of the window are the user's
    /// with this folder's over them.
    pub(super) fn local_folder(&self) -> Option<&Path> {
        let project = self.projects.first()?;
        matches!(project.source, ProjectSource::Local).then_some(project.root.as_path())
    }

    /// The settings file of the window's folder, which the settings tab edits,
    /// whether it exists or not.
    pub(super) fn folder_settings_file(&self) -> Option<PathBuf> {
        self.local_folder().map(layers::folder_settings_path)
    }

    /// What the window's settings are read for: its first folder and its workspace file.
    pub(super) fn settings_scope(&self) -> layers::Whose<'_> {
        layers::Whose {
            root: self.local_folder(),
            workspace: self.saved_as.as_ref().map(|saved| saved.file.as_path()),
        }
    }

    /// The folders on this machine, each of which may have settings files.
    fn local_folders(&self) -> Vec<PathBuf> {
        self.projects
            .iter()
            .filter(|project| matches!(project.source, ProjectSource::Local))
            .map(|project| project.root.clone())
            .collect()
    }

    /// The folder whose settings file is `path`, when the window has it.
    fn folder_with_settings_file(&self, path: &Path) -> Option<&Path> {
        self.settings_folders
            .iter()
            .map(PathBuf::as_path)
            .find(|root| layers::folder_settings_path(root) == path)
    }

    /// The settings of this window: the user's with the open folder's over
    /// them, and what a menu or a button changed since. Another window's
    /// folder has no say in them.
    pub(crate) fn window_settings(&self) -> &Settings {
        &self.window_settings
    }

    /// Tells what was wrong with the user's settings file when Vireo started:
    /// the first window to open says so, once.
    pub(super) fn report_startup_settings(window: &mut Window, cx: &mut Context<Self>) {
        if let Some(result) = layers::take_startup_report(cx) {
            report(File::User, result, None, false, window, cx);
        }
    }

    /// Takes in what the settings files make of this window's settings, and
    /// tells whether that is not what they made before. `reset` has what a
    /// menu or a button changed since given up even when the files say the
    /// same.
    fn take_in_settings_files(&mut self, reset: bool, cx: &App) -> bool {
        let files = layers::window_settings(cx, self.settings_scope());
        let changed = files != self.files_settings;
        if changed || reset {
            self.window_settings = files.clone();
            self.files_settings = files;
        }
        changed
    }

    /// Has this window hold a layer for the settings of each of its folders:
    /// the layers of folders that left are let go of, those of new ones held.
    fn follow_settings_folders(&mut self, cx: &mut App) {
        let wanted = self.local_folders();
        let kept: Vec<PathBuf> = self
            .settings_folders
            .iter()
            .filter(|root| wanted.contains(root))
            .cloned()
            .collect();
        for root in &self.settings_folders {
            if !wanted.contains(root) {
                layers::release_folder(root, cx);
            }
        }
        for root in &wanted {
            if !kept.contains(root) {
                layers::hold_folder(root, cx);
            }
        }
        self.settings_folders = wanted;
    }

    /// Has this window hold the layer of the settings its workspace file holds, and apply them.
    fn follow_settings_workspace(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let wanted = self.saved_as.as_ref().map(|saved| saved.file.clone());
        if wanted != self.held_workspace_file {
            if let Some(file) = self.held_workspace_file.take() {
                layers::release_workspace(&file, cx);
            }
            if let Some(file) = &wanted {
                layers::hold_workspace(file, cx);
            }
            self.held_workspace_file.clone_from(&wanted);
        }
        let (Some(file), Some(saved)) = (wanted, self.saved_as.as_ref()) else {
            return;
        };
        let settings = saved.settings.clone();
        let result = layers::apply_workspace_settings(&file, &settings, cx);
        if !settings.is_empty() {
            report(File::Workspace, result, None, false, window, cx);
        }
    }

    /// Lets go of the folders' layers this window holds, as when the folders
    /// are closed or the window is. The layers stay for the windows that have
    /// the same folders open.
    pub(super) fn release_settings_folder(&mut self, cx: &mut App) {
        for root in self.settings_folders.drain(..) {
            layers::release_folder(&root, cx);
        }
        if let Some(file) = self.held_workspace_file.take() {
            layers::release_workspace(&file, cx);
        }
    }

    /// Has the editors of this window draw their text in the fonts of its settings, which a
    /// folder may have changed. Other windows keep the fonts of theirs.
    pub(super) fn apply_window_fonts(&self, window: &mut Window, cx: &mut App) {
        self.window_settings.apply_fonts(window, cx);
    }

    /// Applies what changed in the settings files, which every window
    /// shares, when it is something this window sees: the window that
    /// changed them has applied them already.
    pub(super) fn layers_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.take_in_settings_files(false, cx) {
            self.settings_files_applied(window, cx);
            window.refresh();
        }
    }

    /// Looks at the user's settings file now and then, so that changes made
    /// by other programs apply.
    pub(super) fn watch_user_settings(window: &mut Window, cx: &mut Context<Self>) {
        cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor().timer(POLL_INTERVAL).await;
                if this.update_in(cx, Self::poll_user_settings).is_err() {
                    break;
                }
            }
        })
        .detach();
    }

    fn poll_user_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = settings_path().and_then(|path| std::fs::read_to_string(path).ok());
        if layers::user_file_changed(text.as_deref(), cx) {
            self.apply_user_settings(text.as_deref(), "Settings reloaded.", window, cx);
        }
    }

    /// Applies the text of the user's settings file and brings the window up
    /// to date with it.
    pub(super) fn apply_user_settings(
        &mut self,
        text: Option<&str>,
        applied: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let result = layers::apply_user_file(text, cx);
        report(File::User, result, Some(applied), false, window, cx);
        self.take_in_settings_files(true, cx);
        self.settings_files_applied(window, cx);
    }

    /// Applies the user's settings file as it is on disk now, without
    /// announcing it: for a change this window made itself.
    pub(super) fn apply_user_settings_quietly(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let text = settings_path().and_then(|path| std::fs::read_to_string(path).ok());
        let result = layers::apply_user_file(text.as_deref(), cx);
        report(File::User, result, None, true, window, cx);
        self.take_in_settings_files(true, cx);
        self.settings_files_applied(window, cx);
    }

    /// Applies what the settings tab wrote to the file `target`.
    pub(super) fn apply_written_settings(
        &mut self,
        target: Target,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (file, result) = match (target, self.local_folder().map(Path::to_path_buf)) {
            (Target::User, _) => (File::User, layers::apply_user_file(Some(text), cx)),
            (Target::Folder, Some(root)) => (
                File::Folder,
                layers::apply_folder_file(&root, Some(text), cx),
            ),
            (Target::Folder, None) => return,
        };
        report(file, result, None, true, window, cx);
        self.take_in_settings_files(true, cx);
        self.apply_settings_everywhere(window, cx);
    }

    /// Reads the settings files of the folders, and brings the window up to
    /// date with them. `announce` tells whether a file that was applied is
    /// said so.
    pub(super) fn reload_folder_settings(
        &mut self,
        announce: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.follow_settings_folders(cx);
        for root in self.settings_folders.clone() {
            Self::read_folder_settings(&root, announce, window, cx);
        }
        self.follow_settings_workspace(window, cx);
        layers::reload_editorconfig(cx);
        self.take_in_settings_files(true, cx);
        self.settings_files_applied(window, cx);
    }

    /// Reads the settings file of the folder `root` into its layer.
    fn read_folder_settings(
        root: &Path,
        announce: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let text = std::fs::read_to_string(layers::folder_settings_path(root)).ok();
        let result = layers::apply_folder_file(root, text.as_deref(), cx);
        // A folder without a file has nothing to report.
        if text.is_some() {
            let applied = announce.then_some("Folder settings applied.");
            report(File::Folder, result, applied, false, window, cx);
        }
    }

    /// Brings the window in line with settings that changed: what the
    /// editors look like, the language servers' hints, the terminal, and the
    /// settings tab.
    fn settings_files_applied(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.apply_settings_everywhere(window, cx);
        // The tab learns which folder is open and reads the files again.
        let folder = self.local_folder().map(Path::to_path_buf);
        if let Some(view) = self.settings_view() {
            view.update(cx, |view, cx| view.set_folder(folder, window, cx));
        }
        self.settings_file_saved(window, cx);
    }

    /// Brings every editor and the rest of the window in line with the
    /// settings now in effect, but not the settings tab.
    fn apply_settings_everywhere(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.apply_window_fonts(window, cx);
        self.sync_outlines(window, cx);
        self.apply_view_settings(window, cx);
        self.apply_indentation_settings(cx);
        self.apply_inlay_hints(window, cx);
        self.apply_terminal_settings(cx);
        self.sync_search_index(cx);
        let history = local_history::limits(&self.window_settings.local_history);
        for project in &self.projects {
            project
                .scm
                .panel
                .update(cx, |panel, _| panel.set_history(history));
        }
        let editors: Vec<_> = self.items.iter().map(|item| item.editor.clone()).collect();
        for editor in &editors {
            self.sync_settings_diagnostics(editor, cx);
        }
        cx.notify();
    }

    /// Applies a settings file of the user's or the folder's that was saved
    /// from an editor. Whether `path` is one of them.
    pub(super) fn settings_saved(
        &mut self,
        path: &Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if settings_path().as_deref() == Some(path) {
            let text = std::fs::read_to_string(path).ok();
            self.apply_user_settings(text.as_deref(), "Settings applied.", window, cx);
            return true;
        }
        if self
            .saved_as
            .as_ref()
            .is_some_and(|saved| saved.file == path)
        {
            self.workspace_file_saved(path, window, cx);
            return true;
        }
        if let Some(root) = self.folder_with_settings_file(path).map(Path::to_path_buf) {
            Self::read_folder_settings(&root, true, window, cx);
            self.take_in_settings_files(true, cx);
            self.settings_files_applied(window, cx);
            return true;
        }
        false
    }

    /// Takes in what changed in the folders: their settings files and their
    /// `.editorconfig` files.
    pub(super) fn project_files_changed(
        &mut self,
        changes: &[PathChange],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let editorconfig_changed = changes.iter().any(|change| {
            change
                .path
                .file_name()
                .is_some_and(|name| name == EDITORCONFIG)
        });
        for root in self.settings_folders.clone() {
            let file = layers::folder_settings_path(&root);
            if !changes.iter().any(|change| change.path == file) {
                continue;
            }
            let text = std::fs::read_to_string(&file).ok();
            // What was just saved from an editor was applied already.
            if layers::folder_file_changed(&root, text.as_deref(), cx) {
                self.reload_folder_settings(true, window, cx);
                return;
            }
        }
        if editorconfig_changed {
            layers::reload_editorconfig(cx);
            self.settings_files_applied(window, cx);
        }
    }

    /// Opens the settings file of a folder, starting it when there is none
    /// yet: the one of the only folder, or of the one chosen from several.
    pub(super) fn open_folder_settings_json(
        &mut self,
        _: &OpenFolderSettingsJson,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.local_folders().is_empty() {
            let message = "Open a folder on this computer to give it settings of its own.";
            window.push_notification(Toast::info(message), cx);
            return;
        }
        self.pick_root(
            "Select the folder whose settings to open",
            window,
            cx,
            |this, root, window, cx| {
                if matches!(
                    this.project_at(&root).map(|p| &p.source),
                    Some(ProjectSource::Local)
                ) {
                    this.open_config_file(layers::folder_settings_path(&root), "{}\n", window, cx);
                } else {
                    let message = "Only folders on this computer can have settings of their own.";
                    window.push_notification(Toast::info(message), cx);
                }
            },
        );
    }

    /// Marks the mistakes of an open settings file in its text: unknown keys,
    /// values of the wrong kind and keys that are ignored.
    pub(super) fn sync_settings_diagnostics(
        &self,
        editor: &Entity<EditorView>,
        cx: &mut Context<Self>,
    ) {
        let origin = match editor.read(cx).path() {
            Some(path) if settings_path().as_deref() == Some(path) => Origin::User,
            Some(path) if self.folder_with_settings_file(path).is_some() => Origin::Folder,
            _ => return,
        };
        editor.update(cx, |view, cx| {
            let (version, text) = {
                let buffer = view.editor().buffer();
                (buffer.version(), buffer.rope().to_string())
            };
            let analysis = layers::analyze(&text, origin);
            let diagnostics = analysis
                .problems
                .into_iter()
                .map(|problem| Diagnostic {
                    range: problem.range,
                    severity: match problem.severity {
                        layers::Severity::Error => Severity::Error,
                        layers::Severity::Warning => Severity::Warning,
                    },
                    message: problem.message,
                    source: Some("vireo".to_owned()),
                    code: None,
                    code_url: None,
                    details: DiagnosticDetails::default(),
                })
                .collect();
            view.set_diagnostics_from(DIAGNOSTICS_ORIGIN, version, diagnostics, cx);
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_notice_names_the_first_keys_left_out_with_their_lines() {
        let text = "{\n  \"editor.tab_sise\": 2,\n  \"window.zoom\": 9,\n  \"git.x\": 1,\n  \"git.y\": 1\n}";
        let analysis = layers::analyze(text, Origin::User);
        assert_eq!(
            ignored_lines(&analysis, false),
            [
                "Line 2: Unknown setting `editor.tab_sise` (did you mean `editor.tab_size`?)",
                "Line 3: `window.zoom` must be between 0.5 and 2, not 9.",
                "Line 4: Unknown setting `git.x`.",
                "…and 1 more.",
            ]
        );
        // The settings of a workspace file have no lines of their own.
        assert_eq!(
            ignored_lines(&analysis, true)[1],
            "`window.zoom` must be between 0.5 and 2, not 9."
        );
    }

    #[test]
    fn keys_left_out_are_not_told_again_when_this_window_changed_the_file() {
        let analysis = || layers::analyze("{ \"editor.tab_sise\": 2 }", Origin::User);
        // Read from disk, the file is told of.
        let told = Notice::of(File::User, Ok(analysis()), None, false);
        assert!(matches!(
            told,
            Some(Notice::Ignored { ref title, ref lines })
                if title == "settings.json has settings that are ignored" && lines.len() == 1
        ));
        // Written by this window, as the zoom is, it is not: the notices would pile up.
        assert_eq!(Notice::of(File::User, Ok(analysis()), None, true), None);
        // What took effect and what went wrong are told either way.
        let clean = || layers::analyze("{}", Origin::User);
        assert_eq!(
            Notice::of(File::User, Ok(clean()), Some("Settings applied."), true),
            Some(Notice::Applied("Settings applied.".to_owned()))
        );
        assert_eq!(Notice::of(File::User, Ok(clean()), None, true), None);
        let broken = Notice::of(File::User, Err("not JSON".to_owned()), None, true);
        assert!(matches!(
            broken,
            Some(Notice::Mistake { message, .. }) if message.starts_with("not JSON.")
        ));
    }
}
