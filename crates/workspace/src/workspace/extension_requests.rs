//! What extensions do in a window: their commands, the events they hear,
//! and the requests their scripts make.

use std::path::{Path, PathBuf};

use vireo_editor_view::EditorView;
use vireo_extensions::{CommandContext, Event, Level, MAX_TEXT_BYTES, Request, ViewUpdate};
use vireo_ui::gpui::component::WindowExt as _;
use vireo_ui::gpui::{AnyElement, AppContext as _, Context, Entity, IntoElement as _, Window, div};
use vireo_ui::toast::Toast;

use super::Workspace;
use super::sidebar::SidebarView;
use crate::actions::{OpenExtensionsFolder, ReloadExtensions};
use crate::extension_views::{ExtensionView, ViewId};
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
            // Updates of views reach every window, through `apply_view_update`.
            Request::ViewUpdate(_) => {}
            Request::ScriptError { extension, message } => {
                tracing::warn!(extension, "{message}");
                let name = extension_name(&extension, cx);
                window.push_notification(Toast::error(message).title(format!("{name} failed")), cx);
            }
        }
    }

    /// Makes the window's copy of the view `id`, which is drawn once the extension has drawn it.
    pub(super) fn ensure_extension_view(&mut self, id: ViewId, cx: &mut Context<Self>) {
        if self.sidebar.extension_views.contains_key(&id) || extensions::view_decl(id, cx).is_none()
        {
            return;
        }
        let view = cx.new(|cx| ExtensionView::new(id, cx));
        view.update(cx, ExtensionView::show);
        self.sidebar.extension_views.insert(id, view);
    }

    /// The view `id` as the sidebar shows it: nothing while no extension contributes it.
    pub(super) fn extension_view(&mut self, id: ViewId, cx: &mut Context<Self>) -> AnyElement {
        self.ensure_extension_view(id, cx);
        match self.sidebar.extension_views.get(&id) {
            Some(view) => view.clone().into_any_element(),
            None => div().into_any_element(),
        }
    }

    /// Takes in what an extension drew of a view.
    pub(crate) fn apply_view_update(&mut self, update: &ViewUpdate, cx: &mut Context<Self>) {
        if let Some(view) = self.sidebar.extension_views.get(&ViewId::new(&update.view)) {
            view.update(cx, |view, cx| view.apply(update, cx));
        }
    }

    /// The extensions were loaded again: the rail offers the views they contribute now, and what
    /// the old ones drew is forgotten. A view of the sidebar that is no longer there gives way
    /// to the explorer.
    pub(crate) fn extension_views_loaded(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        let offered = extensions::sidebar_views(cx);
        self.change_views(
            |prefs| {
                prefs.set_extension_views(offered);
                false
            },
            cx,
        );
        self.sidebar.extension_views.clear();
        if let SidebarView::Extension(id) = self.sidebar.view
            && extensions::view_decl(id, cx).is_none()
        {
            self.sidebar.view = SidebarView::Explorer;
        }
        cx.notify();
    }

    /// Runs an extension's command with the active file as its context.
    pub(super) fn run_extension_command(
        &mut self,
        id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // A view is listed with the commands, and is shown instead of run.
        if let Some(view) = extensions::sidebar_view_named(id, cx) {
            self.show_sidebar_view(SidebarView::Extension(view), window, cx);
            return;
        }
        let context = self
            .active_editor()
            .map_or_else(CommandContext::default, |editor| {
                command_context(editor, cx)
            });
        if let Err(message) = extensions::run_command(id, context, cx) {
            window.push_notification(Toast::error(message), cx);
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
