//! What extensions do in a window: their commands, the events they hear,
//! and the requests their scripts make.

use std::path::{Path, PathBuf};

use serde_json::{Value, json};
use vireo_editor_view::EditorView;
use vireo_extensions::{
    CommandContext, Event, Level, MAX_TEXT_BYTES, PickItem, Request, Token, ViewLocation,
    ViewUpdate,
};
use vireo_ui::form::ButtonKind;
use vireo_ui::gpui::component::WindowExt as _;
use vireo_ui::gpui::{
    AnyElement, AppContext as _, ClipboardItem, Context, Entity, EntityId, IntoElement as _,
    Window, div,
};
use vireo_ui::toast::Toast;

use super::Workspace;
use super::sidebar::SidebarView;
use crate::actions::{OpenExtensionsFolder, ReloadExtensions};
use crate::bottom_tabs::Tab;
use crate::extension_views::{ExtensionView, ViewId};
use crate::extensions::{self, OpenExtensionFile, RunExtensionCommand, ShowPanelView};
use crate::go_to::CommandId;
use crate::quick_input::{QuickInputOptions, QuickItem};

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
                actions,
                token,
            } => Self::show_extension_message(&extension, level, text, &actions, token, window, cx),
            Request::SetStatus {
                extension,
                key,
                text,
                icon,
                tooltip,
            } => {
                self.set_extension_status(
                    extension,
                    key,
                    text.map(|text| (text, icon.as_deref(), tooltip)),
                );
                cx.notify();
            }
            Request::InsertText(text) | Request::ReplaceSelection(text) => {
                if let Some(editor) = self.active_editor().cloned() {
                    editor.update(cx, |view, cx| view.insert_text(&text, window, cx));
                }
            }
            Request::Edit {
                file,
                version,
                edits,
                token,
                ..
            } => {
                let result =
                    self.apply_extension_edit(file.as_deref(), version, &edits, window, cx);
                if let Some(token) = token {
                    extensions::answer(&token, result.map(|()| json!(true)), cx);
                }
            }
            Request::Select {
                file, start, end, ..
            } => self.select_for_extension(file.as_deref(), (start, end), window, cx),
            Request::OpenFile(path) => {
                let path = PathBuf::from(path);
                let path = match self.active_project(cx) {
                    Some(project) if path.is_relative() => project.root.join(path),
                    _ => path,
                };
                self.open_path(path, window, cx);
            }
            // Reach every window, through `apply_view_update` and `carry_out`.
            Request::ViewUpdate(_)
            | Request::ViewBadge { .. }
            | Request::ViewTools { .. }
            | Request::DecorateFiles { .. } => {}
            request @ (Request::ProvidersChanged { .. }
            | Request::Diagnostics { .. }
            | Request::ClearDiagnostics { .. }) => self.language_request(request, window, cx),
            Request::Decorate {
                extension,
                file,
                items,
            } => self.set_extension_marks(&extension, &file, items, cx),
            Request::ClearDecorations { extension } => self.clear_extension_marks(&extension, cx),
            Request::Pick {
                items,
                placeholder,
                token,
                ..
            } => self.ask_extension_pick(items, placeholder, token, window, cx),
            Request::Input {
                prompt,
                placeholder,
                value,
                token,
                ..
            } => self.ask_extension_input(prompt, placeholder, value, token, window, cx),
            Request::ReadClipboard { token } => {
                let text = cx.read_from_clipboard().and_then(|item| item.text());
                extensions::answer(&token, Ok(text.map_or(Value::Null, Value::String)), cx);
            }
            Request::WriteClipboard(text) => {
                cx.write_to_clipboard(ClipboardItem::new_string(text));
            }
            Request::RunCommand { extension, id } => {
                if let Err(message) = self.run_requested_command(&extension, &id, window, cx) {
                    let name = extension_name(&extension, cx);
                    window.push_notification(Toast::error(message).title(name), cx);
                }
            }
            Request::ScriptError { extension, message } => {
                tracing::warn!(extension, "{message}");
                let name = extension_name(&extension, cx);
                extensions::record_failure(&extension, &message, cx);
                Self::script_failed(&extension, &name, &message, window, cx);
            }
            request => self.system_request(request, window, cx),
        }
    }

    /// What scripts ask of the workspace beyond the editor: edits across files, terminals, tasks,
    /// progress, tests and pages.
    fn system_request(&mut self, request: Request, window: &mut Window, cx: &mut Context<Self>) {
        match request {
            Request::ApplyEdits {
                extension,
                title,
                preview,
                files,
                token,
            } => self.apply_extension_edits(
                super::extension_edits::EditRequest {
                    title,
                    preview,
                    files,
                    extension: Some(extension),
                    skipped: Vec::new(),
                    token: Some(token),
                },
                window,
                cx,
            ),
            Request::OpenTerminal {
                extension,
                id,
                spec,
            } => self.open_extension_terminal(&extension, id, spec, window, cx),
            Request::TerminalInput {
                extension,
                id,
                text,
            } => self.type_in_extension_terminal(&extension, id, &text, cx),
            Request::CloseTerminal { extension, id } => {
                self.close_extension_terminal(&extension, id, cx);
            }
            Request::RunTask {
                extension,
                name,
                token,
            } => self.run_extension_task(&extension, name, token, window, cx),
            Request::Progress {
                extension,
                id,
                title,
                detail,
                percent,
                cancellable,
                done,
            } => {
                let notice = (!done).then_some(super::extension_sync::Progress {
                    title,
                    detail,
                    percent,
                    cancellable,
                });
                self.extensions.set_progress(extension, id, notice);
                cx.notify();
            }
            Request::DebugRequest {
                extension,
                command,
                arguments,
                token,
            } => self.extension_debug_request(&extension, command, arguments, token, window, cx),
            Request::DebugStack { extension, token } => {
                self.extension_debug_stack(&extension, &token, cx);
            }
            Request::DebugVariables { extension, token } => {
                self.extension_debug_variables(&extension, token, window, cx);
            }
            Request::StartDebugging {
                extension,
                config,
                token,
            } => self.extension_start_debugging(&extension, config, token, window, cx),
            Request::TestsListed {
                provider, tests, ..
            } => self.provider_listed(&provider, &tests, cx),
            Request::TestResults {
                provider,
                run,
                results,
                ..
            } => self.provider_results(&provider, run, &results, cx),
            Request::TestOutput {
                provider,
                run,
                text,
                ..
            } => self.provider_output(&provider, run, &text),
            Request::TestJobEnded {
                provider,
                job,
                error,
                ..
            } => self.provider_job_ended(&provider, job, error, window, cx),
            Request::OpenPage { .. }
            | Request::PageMeta { .. }
            | Request::ClosePage { .. }
            | Request::WebviewPost { .. }
            | Request::Document { .. } => self.page_request(request, window, cx),
            _ => {}
        }
    }

    /// Marks extensions put on files changed: the explorers draw their rows again.
    pub(crate) fn explorer_marks_changed(&mut self, cx: &mut Context<Self>) {
        for project in &self.projects {
            project.panel.update(cx, |_, cx| cx.notify());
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
        self.apply_surface_update(update, cx);
        self.apply_widget_update(update, cx);
    }

    /// Opens the file `action` names in a tab.
    pub(super) fn open_extension_file(
        &mut self,
        action: &OpenExtensionFile,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_path(PathBuf::from(&action.path), window, cx);
    }

    /// The extensions changed: the rail offers the views they contribute now. What a view drew
    /// is forgotten when its script started over, and a view that is no longer there is
    /// dropped; one of the sidebar that is gone gives way to the explorer.
    pub(crate) fn extension_views_changed(
        &mut self,
        changes: &extensions::Changes,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let offered = extensions::sidebar_views(cx);
        self.change_views(
            |prefs| {
                prefs.set_extension_views(offered);
                false
            },
            cx,
        );
        let stale: Vec<ViewId> = self
            .sidebar
            .extension_views
            .keys()
            .copied()
            .filter(|id| {
                changes.fresh
                    || extensions::view_decl(*id, cx)
                        .is_none_or(|view| changes.restarted.contains(&view.extension))
            })
            .collect();
        for id in stale {
            self.sidebar.extension_views.remove(&id);
        }
        if let SidebarView::ExtensionView(id) = self.sidebar.view
            && extensions::view_decl(id, cx).is_none()
            && !changes.fresh
        {
            self.sidebar.view = SidebarView::Explorer;
        }
        // A page of an extension that is gone, or whose web page has the network it was
        // refused since, does not stay: it would go on running with what was taken away.
        let closing: Vec<EntityId> = self
            .extensions_ui
            .surfaces
            .iter()
            .filter(|tab| {
                let web = match &tab.body {
                    super::pages::Body::Web(panel) => Some(panel.read(cx).network()),
                    super::pages::Body::Tree(_) => None,
                };
                !changes.fresh
                    && page_must_close(
                        extensions::extension_dir(&tab.extension, cx).is_some(),
                        web,
                        extensions::permits(
                            &tab.extension,
                            vireo_extensions::Permission::Network,
                            cx,
                        ),
                    )
            })
            .map(|tab| tab.body.entity_id())
            .collect();
        for id in closing {
            self.close_surface(id, window, cx);
        }
        // The pages of extensions that started over are drawn by their new scripts.
        for tab in &self.extensions_ui.surfaces {
            if !(changes.fresh || changes.restarted.contains(&tab.extension)) {
                continue;
            }
            // The extensions load after the windows open, so the document of a tab restored at
            // the start was not given to them yet.
            if let Some(document) = &tab.document {
                extensions::set_document(&tab.key, Some(document.snapshot()), cx);
            }
            match &tab.body {
                // A page that reads its file starts when the file is read; one a script wrote
                // starts when the script writes it again.
                _ if tab.waiting.is_some() => {}
                super::pages::Body::Tree(view) => view.update(cx, ExtensionView::show),
                // The new script hears that its web page is there, to answer it.
                super::pages::Body::Web(_) => {
                    let key = ViewId::new(&tab.key);
                    extensions::send_view_event(
                        key,
                        Some(tab.extension.clone()),
                        vireo_extensions::ViewEvent::Show,
                        cx,
                    );
                }
            }
        }
        // A tab of the panel that is gone gives way too; the panel closes.
        if let Some(Tab::Extension(id)) = self.bottom
            && extensions::view_decl(id, cx).is_none()
            && !changes.fresh
        {
            self.bottom = None;
            self.panel.set_maximized(false);
        }
        cx.notify();
    }

    /// A notification of an extension, with a button for each action it offers.
    fn show_extension_message(
        extension: &str,
        level: Level,
        text: String,
        actions: &[String],
        token: Option<Token>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut note = match level {
            Level::Info => Toast::info(text),
            Level::Warning => Toast::warning(text),
            Level::Error => Toast::error(text),
        }
        .title(extension_name(extension, cx));
        // Without a callback to hear the choice a button would do nothing.
        if let Some(token) = token {
            // A notification that goes without a button pressed answers with nothing. The
            // script has heard a button already when this is a late second answer, and the
            // host drops it.
            let dismissed = token.clone();
            note = note.on_close(move |_, cx| extensions::answer(&dismissed, Ok(Value::Null), cx));
            for (index, label) in actions.iter().enumerate() {
                let token = token.clone();
                let kind = if index == 0 {
                    ButtonKind::Primary
                } else {
                    ButtonKind::Secondary
                };
                note = note.action(label.clone(), kind, move |_, cx| {
                    extensions::answer(&token, Ok(json!(index)), cx);
                });
            }
        }
        window.push_notification(note, cx);
    }

    /// Lists `items` in the quick input and answers with the one chosen.
    fn ask_extension_pick(
        &mut self,
        items: Vec<PickItem>,
        placeholder: Option<String>,
        token: Token,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let options = QuickInputOptions {
            placeholder: placeholder.unwrap_or_default().into(),
            items: items
                .into_iter()
                .map(|item| QuickItem {
                    label: item.label.into(),
                    detail: item.detail.unwrap_or_default().into(),
                    ..QuickItem::default()
                })
                .collect(),
            ..QuickInputOptions::default()
        };
        let dismissed = token.clone();
        self.show_quick_input_or(
            options,
            window,
            cx,
            move |_, _, chosen, _, _, cx| {
                let answer = chosen.map_or(Value::Null, |index| json!(index));
                extensions::answer(&token, Ok(answer), cx);
            },
            move |_, _, cx| extensions::answer(&dismissed, Ok(Value::Null), cx),
        );
    }

    /// Asks for a line of text in the quick input and answers with it.
    fn ask_extension_input(
        &mut self,
        prompt: Option<String>,
        placeholder: Option<String>,
        value: String,
        token: Token,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let options = QuickInputOptions {
            title: prompt.map(Into::into),
            placeholder: placeholder.unwrap_or_default().into(),
            initial: value,
            plain: true,
            free_text: Some("OK".into()),
            ..QuickInputOptions::default()
        };
        let dismissed = token.clone();
        self.show_quick_input_or(
            options,
            window,
            cx,
            move |_, text, _, _, _, cx| extensions::answer(&token, Ok(json!(text)), cx),
            move |_, _, cx| extensions::answer(&dismissed, Ok(Value::Null), cx),
        );
    }

    /// Runs the command a key binding, menu item or status item of an extension carries.
    pub(super) fn run_extension_action(
        &mut self,
        action: &RunExtensionCommand,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match &action.path {
            // A command of Vireo's runs on the editor in front, whatever the menu is about.
            Some(path) if vireo_extensions::builtin_command(&action.id).is_none() => {
                Self::run_extension_command_on(&action.id, path, window, cx);
            }
            _ => self.run_extension_command(&action.id, window, cx),
        }
    }

    /// Runs an extension's command about a file or folder, which is its context
    /// in place of the active editor.
    fn run_extension_command_on(id: &str, path: &str, window: &mut Window, cx: &mut Context<Self>) {
        let language = vireo_editor_view::languages(cx)
            .for_path(Path::new(path), None)
            .map(|language| language.name().to_owned());
        let context = CommandContext {
            file: Some(path.to_owned()),
            language,
            ..CommandContext::default()
        };
        if let Err(message) = extensions::run_command(id, context, cx) {
            window.push_notification(Toast::error(message), cx);
        }
    }

    /// Runs an extension's command with the active file as its context.
    pub(crate) fn run_extension_command(
        &mut self,
        id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // A command of Vireo's, which a status item or a view tool of an extension can name.
        if let Some(builtin) = vireo_extensions::builtin_command(id) {
            self.run_command(&CommandId::Builtin(builtin.title), window, cx);
            return;
        }
        // A page is listed with the commands, and is opened instead of run.
        if let Some(page) = extensions::page_decl(id, cx).cloned() {
            self.open_surface(
                &page.extension,
                &page.id,
                None,
                None,
                None,
                super::pages::Contents::default(),
                window,
                cx,
            );
            return;
        }
        // A view is listed with the commands, and is shown instead of run.
        match extensions::view_named(id, cx) {
            Some((view, ViewLocation::Sidebar)) => {
                self.show_sidebar_view(SidebarView::ExtensionView(view), window, cx);
                return;
            }
            Some((view, ViewLocation::Panel)) => {
                let shown = ShowPanelView {
                    id: view.as_str().to_owned(),
                };
                self.show_panel_view(&shown, window, cx);
                return;
            }
            None => {}
        }
        let context = self
            .active_editor()
            .map_or_else(CommandContext::default, |editor| {
                command_context(editor, cx)
            });
        match extensions::run_command(id, context, cx) {
            Ok(()) => self.extensions_changed(&extensions::Changes::default(), window, cx),
            Err(message) => window.push_notification(Toast::error(message), cx),
        }
    }

    /// Tells extensions a file was opened or saved.
    pub(super) fn emit_extension_event(
        &self,
        editor: &Entity<EditorView>,
        saved: bool,
        cx: &Context<Self>,
    ) {
        if !extensions::any_loaded(cx) {
            return;
        }
        let view = editor.read(cx);
        let Some(file) = view.path().map(display_path) else {
            return;
        };
        let language = view.language().map(|language| language.name().to_owned());
        if self.active_editor() == Some(editor) {
            self.publish_to_extensions(cx);
        }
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

pub(super) fn extension_name(id: &str, cx: &Context<Workspace>) -> String {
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

/// Whether the tab of a page is closed after the extensions changed: its extension is gone, or
/// its web page started with the network (`web` says so) and the extension may not use it now.
fn page_must_close(present: bool, web: Option<bool>, network_now: bool) -> bool {
    !present || web.is_some_and(|had_network| had_network && !network_now)
}

fn display_path(path: &Path) -> String {
    path.display().to_string()
}

pub(super) fn command_context(
    editor: &Entity<EditorView>,
    cx: &Context<Workspace>,
) -> CommandContext {
    let view = editor.read(cx);
    let buffer = view.editor().buffer();
    let selection = view.editor().selections().newest().range();
    CommandContext {
        file: view.path().map(display_path),
        language: view.language().map(|language| language.name().to_owned()),
        selection: buffer.slice(selection).to_string(),
        text: (buffer.len() <= MAX_TEXT_BYTES).then(|| buffer.rope().to_string()),
        args: None,
    }
}

#[cfg(test)]
mod tests {
    use super::page_must_close;

    #[test]
    fn a_page_of_an_extension_that_is_gone_closes() {
        assert!(page_must_close(false, None, false));
        assert!(page_must_close(false, Some(true), true));
    }

    #[test]
    fn a_web_page_keeps_the_network_only_while_the_extension_may() {
        assert!(page_must_close(true, Some(true), false));
        assert!(!page_must_close(true, Some(true), true));
        assert!(!page_must_close(true, Some(false), false));
        assert!(!page_must_close(true, None, false));
    }
}
