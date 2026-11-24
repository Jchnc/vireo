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
#[derive(Clone, Copy)]
enum File {
    User,
    Folder,
}

impl File {
    fn mistake(self) -> &'static str {
        match self {
            Self::User => "The settings file has a mistake",
            Self::Folder => "The folder's settings file has a mistake",
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::User => "settings.json",
            Self::Folder => ".vireo/settings.json",
        }
    }
}

/// Tells what became of a settings file that was read: the mistake that
/// keeps it from being used, the keys that are left out, or with
/// `applied` what took effect.
fn report(
    file: File,
    result: Result<Analysis, String>,
    applied: Option<&str>,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    match result {
        Err(error) => {
            let message = format!("{error}. The settings in effect before stay in effect.");
            notify(Toast::error(message).title(file.mistake()), window, cx);
        }
        Ok(analysis) if analysis.ignored() > 0 => {
            let ignored = analysis.ignored();
            let mut lines: Vec<String> = analysis
                .problems
                .iter()
                .take(IGNORED_SHOWN)
                .map(|problem| format!("{}.", capitalized(&problem.message)))
                .collect();
            if ignored > IGNORED_SHOWN {
                lines.push(format!("…and {} more.", ignored - IGNORED_SHOWN));
            }
            let title = format!("{} has settings that are ignored", file.name());
            notify(Toast::warning(lines.join("\n")).title(title), window, cx);
        }
        Ok(_) => {
            if let Some(applied) = applied {
                notify(Toast::success(applied.to_owned()), window, cx);
            }
        }
    }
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
    /// The open folder, when it is on this machine: only those can have
    /// settings files of their own.
    pub(super) fn local_folder(&self) -> Option<&Path> {
        let project = self.project.as_ref()?;
        matches!(project.source, ProjectSource::Local).then_some(project.root.as_path())
    }

    /// The settings file of the open folder, whether it exists or not.
    pub(super) fn folder_settings_file(&self) -> Option<PathBuf> {
        self.local_folder().map(layers::folder_settings_path)
    }

    /// The settings of this window: the user's with the open folder's over
    /// them, and what a menu or a button changed since. Another window's
    /// folder has no say in them.
    pub(crate) fn window_settings(&self) -> &Settings {
        &self.window_settings
    }

    /// Takes in what the settings files make of this window's settings, and
    /// tells whether that is not what they made before. `reset` has what a
    /// menu or a button changed since given up even when the files say the
    /// same.
    fn take_in_settings_files(&mut self, reset: bool, cx: &App) -> bool {
        let files = layers::window_settings(cx, self.local_folder());
        let changed = files != self.files_settings;
        if changed || reset {
            self.window_settings = files.clone();
            self.files_settings = files;
        }
        changed
    }

    /// Has this window's layer for its folder's settings follow the open
    /// folder: the last folder's is let go of, the new one's is held.
    fn follow_settings_folder(&mut self, cx: &mut App) {
        let folder = self.local_folder().map(Path::to_path_buf);
        if folder == self.settings_folder {
            return;
        }
        self.release_settings_folder(cx);
        if let Some(root) = &folder {
            layers::hold_folder(root, cx);
        }
        self.settings_folder = folder;
    }

    /// Lets go of the folder's layer this window holds, as when the folder
    /// is closed or the window is. The layer stays for the windows that have
    /// the same folder open.
    pub(super) fn release_settings_folder(&mut self, cx: &mut App) {
        if let Some(root) = self.settings_folder.take() {
            layers::release_folder(&root, cx);
        }
    }

    /// Has the theme use this window's editor fonts when it is the window in
    /// use, as the theme is shared by all.
    pub(super) fn apply_window_fonts(&self, window: &Window, cx: &mut App) {
        if window.is_window_active() {
            self.window_settings.apply_fonts(cx);
        }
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
        report(File::User, result, Some(applied), window, cx);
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
        report(File::User, result, None, window, cx);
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
        let (file, result) = match (target, self.settings_folder.clone()) {
            (Target::User, _) => (File::User, layers::apply_user_file(Some(text), cx)),
            (Target::Folder, Some(root)) => (
                File::Folder,
                layers::apply_folder_file(&root, Some(text), cx),
            ),
            (Target::Folder, None) => return,
        };
        report(file, result, None, window, cx);
        self.take_in_settings_files(true, cx);
        self.apply_settings_everywhere(window, cx);
    }

    /// Reads the settings file of the open folder, and brings the window up
    /// to date with it. `announce` tells whether a file that was applied is
    /// said so.
    pub(super) fn reload_folder_settings(
        &mut self,
        announce: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.follow_settings_folder(cx);
        if let Some(root) = self.settings_folder.clone() {
            let text = std::fs::read_to_string(layers::folder_settings_path(&root)).ok();
            let result = layers::apply_folder_file(&root, text.as_deref(), cx);
            // A folder without a file has nothing to report.
            if text.is_some() {
                let applied = announce.then_some("Folder settings applied.");
                report(File::Folder, result, applied, window, cx);
            }
        }
        layers::reload_editorconfig(cx);
        self.take_in_settings_files(true, cx);
        self.settings_files_applied(window, cx);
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
        self.scm.0.update(cx, |panel, _| panel.set_history(history));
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
        if self.folder_settings_file().as_deref() == Some(path) {
            self.reload_folder_settings(true, window, cx);
            return true;
        }
        false
    }

    /// Takes in what changed in the open folder: its settings file and its
    /// `.editorconfig` files.
    pub(super) fn project_files_changed(
        &mut self,
        changes: &[PathChange],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let settings_file = self.folder_settings_file();
        let settings_changed = settings_file
            .as_ref()
            .is_some_and(|file| changes.iter().any(|change| &change.path == file));
        let editorconfig_changed = changes.iter().any(|change| {
            change
                .path
                .file_name()
                .is_some_and(|name| name == EDITORCONFIG)
        });
        if settings_changed && let Some(root) = self.settings_folder.clone() {
            let text = settings_file.and_then(|path| std::fs::read_to_string(path).ok());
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

    /// Lets go of the settings of the folder that was open.
    pub(super) fn drop_folder_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.follow_settings_folder(cx);
        layers::reload_editorconfig(cx);
        self.take_in_settings_files(true, cx);
        self.settings_files_applied(window, cx);
    }

    /// Opens the settings file of the open folder, starting it when there is
    /// none yet.
    pub(super) fn open_folder_settings_json(
        &mut self,
        _: &OpenFolderSettingsJson,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(path) = self.folder_settings_file() else {
            let message = "Open a folder on this computer to give it settings of its own.";
            window.push_notification(Toast::info(message), cx);
            return;
        };
        self.open_config_file(path, "{}\n", window, cx);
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
            Some(path) if self.folder_settings_file().as_deref() == Some(path) => Origin::Folder,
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
