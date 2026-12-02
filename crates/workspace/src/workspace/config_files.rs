//! The mistakes of the files that configure Vireo, marked in the editor that
//! has one open: the settings, the key bindings, the tasks, the launch
//! configurations and the snippets.

use std::path::Path;

use vireo_editor_view::{Diagnostic, DiagnosticDetails, EditorView, Severity};
use vireo_ui::gpui::{Context, Entity};

use super::Workspace;
use super::project::ProjectSource;
use crate::config_problems::{self, Problem};
use crate::debug::config as launch_file;
use crate::keybindings;
use crate::keymap;
use crate::settings::layers::{self, Origin};
use crate::settings::settings_path;
use crate::snippets;
use crate::tasks::config as tasks_file;

/// The origin of the diagnostics the configuration files get, apart from those
/// of a language server and of tasks.
const DIAGNOSTICS_ORIGIN: &str = "config";

/// What a mistake of a configuration file is as an editor shows it.
fn diagnostic(problem: Problem) -> Diagnostic {
    Diagnostic {
        range: problem.range,
        severity: match problem.severity {
            config_problems::Severity::Error => Severity::Error,
            config_problems::Severity::Warning => Severity::Warning,
        },
        message: problem.message,
        source: Some("vireo".to_owned()),
        code: None,
        code_url: None,
        details: DiagnosticDetails::default(),
    }
}

impl Workspace {
    /// The folder of a project on this machine that has `file` in its folder
    /// of Vireo's own files, when `path` is that file.
    fn folder_with_project_file(&self, path: &Path, file: &str) -> Option<&Path> {
        self.projects
            .iter()
            .filter(|project| matches!(project.source, ProjectSource::Local))
            .map(|project| project.root.as_path())
            .find(|root| root.join(tasks_file::DIR).join(file) == path)
    }

    /// Reads the text of the configuration file at `path` for mistakes, when
    /// it is one: `None` for any other file. `text` hands over the text, and is
    /// called only for a configuration file, since copying the text of a large
    /// file on each key would take most of a second.
    fn config_problems(
        &self,
        path: &Path,
        text: impl FnOnce() -> String,
        cx: &Context<Self>,
    ) -> Option<Vec<Problem>> {
        if settings_path().as_deref() == Some(path) {
            return Some(layers::analyze(&text(), Origin::User).problems);
        }
        if let Some(root) = self.folder_with_settings_file(path) {
            let trusted = crate::trust::standing(cx, root).is_trusted();
            return Some(layers::analyze(&text(), Origin::of_folder(trusted)).problems);
        }
        if keybindings::is_keybindings_file(path) {
            let names = keymap::Names(cx.all_action_names().iter().copied().collect());
            return Some(keymap::parse(&text(), &names).problems);
        }
        if let Some(root) = self.folder_with_project_file(path, tasks_file::FILE) {
            return Some(tasks_file::parse(&text(), root).problems);
        }
        if self
            .folder_with_project_file(path, launch_file::FILE)
            .is_some()
        {
            let adapters: Vec<String> = crate::extensions::debuggers(cx)
                .into_iter()
                .map(|spec| spec.debugger.kind)
                .collect();
            return Some(launch_file::parse_with(&text(), &adapters).problems);
        }
        let folder = snippets::snippets_dir()?;
        snippets::is_snippet_file(path, &folder).then(|| snippets::problems_in(&text()))
    }

    /// Marks the mistakes of a configuration file open in `editor` in its
    /// text, where the file is read for them: unknown keys, commands and
    /// fields, values of the wrong kind, and entries that are left out.
    pub(super) fn sync_config_diagnostics(
        &self,
        editor: &Entity<EditorView>,
        cx: &mut Context<Self>,
    ) {
        let Some(path) = editor.read(cx).path().map(Path::to_path_buf) else {
            return;
        };
        let rope = editor.read(cx).editor().buffer().rope().clone();
        let Some(problems) = self.config_problems(&path, || rope.to_string(), cx) else {
            return;
        };
        editor.update(cx, |view, cx| {
            let version = view.editor().buffer().version();
            let diagnostics = problems.into_iter().map(diagnostic).collect();
            view.set_diagnostics_from(DIAGNOSTICS_ORIGIN, version, diagnostics, cx);
        });
    }
}
