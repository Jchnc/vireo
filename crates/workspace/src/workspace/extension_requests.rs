//! What extensions do in a window: their commands, the events they hear,
//! and the requests their scripts make.

use std::path::{Path, PathBuf};

use vireo_editor_view::EditorView;
use vireo_extensions::{CommandContext, Event, Level, MAX_TEXT_BYTES, Request};
use vireo_ui::gpui::component::WindowExt as _;
use vireo_ui::gpui::{Context, Entity, Window};
use vireo_ui::toast::Toast;

use super::Workspace;
use crate::actions::{OpenExtensionsFolder, ReloadExtensions};
use crate::extensions;

impl Workspace {
    pub(crate) fn extension_request(
        &mut self,
        request: Request,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match request {
            Request::ShowMessage {
                extension,
                level,
                text,
            } => {
                let note = match level {
                    Level::Info => Toast::info(text),
                    Level::Warning => Toast::warning(text),
                    Level::Error => Toast::error(text),
                };
                window.push_notification(note.title(extension_name(&extension, cx)), cx);
            }
            Request::SetStatus {
                extension,
                key,
                text,
            } => {
                match text {
                    Some(text) => {
                        self.extension_status.insert((extension, key), text);
                    }
                    None => {
                        self.extension_status.remove(&(extension, key));
                    }
                }
                cx.notify();
            }
            Request::InsertText(text) | Request::ReplaceSelection(text) => {
                if let Some(editor) = self.active_editor().cloned() {
                    editor.update(cx, |view, cx| view.insert_text(&text, window, cx));
                }
            }
            Request::OpenFile(path) => {
                let path = PathBuf::from(path);
                let path = match self.active_project(cx) {
                    Some(project) if path.is_relative() => project.root.join(path),
                    _ => path,
                };
                self.open_path(path, window, cx);
            }
            Request::ScriptError { extension, message } => {
                tracing::warn!(extension, "{message}");
                let name = extension_name(&extension, cx);
                extensions::record_failure(&extension, &message, cx);
                Self::script_failed(&extension, &name, &message, window, cx);
            }
        }
    }

    /// Runs an extension's command with the active file as its context.
    pub(super) fn run_extension_command(
        &mut self,
        id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let context = self
            .active_editor()
            .map_or_else(CommandContext::default, |editor| {
                command_context(editor, cx)
            });
        match extensions::run_command(id, context, cx) {
            Ok(()) => self.extensions_changed(false, window, cx),
            Err(message) => window.push_notification(Toast::error(message), cx),
        }
    }

    /// Tells extensions a file was opened or saved.
    pub(super) fn emit_extension_event(
        editor: &Entity<EditorView>,
        saved: bool,
        cx: &Context<Self>,
    ) {
        let view = editor.read(cx);
        let Some(file) = view.path().map(display_path) else {
            return;
        };
        let language = view.language().map(|language| language.name().to_owned());
        let event = if saved {
            Event::Saved { file, language }
        } else {
            Event::Opened { file, language }
        };
        extensions::emit(event, cx);
    }

    #[expect(clippy::unused_self, reason = "action handlers take the view")]
    pub(super) fn open_extensions_folder(
        &mut self,
        _: &OpenExtensionsFolder,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(dir) = extensions::extensions_dir() else {
            return;
        };
        if let Err(err) = std::fs::create_dir_all(&dir) {
            window.push_notification(Toast::error(err.to_string()), cx);
            return;
        }
        cx.open_with_system(&dir);
    }

    #[expect(clippy::unused_self, reason = "action handlers take the view")]
    pub(super) fn reload_extensions(
        &mut self,
        _: &ReloadExtensions,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // The servers follow once loaded, in every window.
        extensions::load_extensions(cx);
        let count = cx
            .try_global::<extensions::Extensions>()
            .map_or(0, |extensions| extensions.list.len());
        window.push_notification(
            Toast::info(match count {
                1 => "1 extension loaded.".to_owned(),
                count => format!("{count} extensions loaded."),
            }),
            cx,
        );
    }
}

fn extension_name(id: &str, cx: &Context<Workspace>) -> String {
    cx.try_global::<extensions::Extensions>()
        .and_then(|extensions| {
            extensions
                .list
                .iter()
                .find(|extension| extension.manifest.id == id)
                .map(|extension| extension.manifest.name.clone())
        })
        .unwrap_or_else(|| id.to_owned())
}

fn display_path(path: &Path) -> String {
    path.display().to_string()
}

fn command_context(editor: &Entity<EditorView>, cx: &Context<Workspace>) -> CommandContext {
    let view = editor.read(cx);
    let buffer = view.editor().buffer();
    let selection = view.editor().selections().newest().range();
    CommandContext {
        file: view.path().map(display_path),
        language: view.language().map(|language| language.name().to_owned()),
        selection: buffer.slice(selection).to_string(),
        text: (buffer.len() <= MAX_TEXT_BYTES).then(|| buffer.rope().to_string()),
    }
}
