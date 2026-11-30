//! Settings applied to editors, auto save, and the saved session.

use std::path::{Path, PathBuf};
use std::time::Duration;

use vireo_editor_view::EditorView;
use vireo_ui::gpui::component::WindowExt as _;
use vireo_ui::gpui::{App, Context, Entity, Window};
use vireo_ui::toast::Toast;

use super::save_conflict::Saving;
use super::{TabKey, Workspace};
use crate::actions::{
    OpenKeybindingsFile, OpenSettingsJson, ToggleBreadcrumbs, ToggleInlayHints, ToggleWordWrap,
};
use crate::keybindings::{self, keybindings_path};
use crate::keymap;
use crate::session::{Page, Session, page_marker};
use crate::settings::comment_tags;
use crate::settings::layers::{self, Resolved};
use crate::settings::{
    AutoSave, InlayHints, Settings, WordWrap, detect_indentation, document, settings_path,
};
use crate::view_state::Layout;

/// Pause after typing before a file saves itself with `after_delay`.
const AUTO_SAVE_DELAY: Duration = Duration::from_secs(1);

/// Mistakes shown at most this many at a time.
const PROBLEMS_SHOWN: usize = 6;

/// An error naming the entries of the key bindings file that were left out.
pub(super) fn problems_notification(problems: &[String]) -> Toast {
    let mut lines: Vec<String> = problems.iter().take(PROBLEMS_SHOWN).cloned().collect();
    if problems.len() > PROBLEMS_SHOWN {
        lines.push(format!("…and {} more.", problems.len() - PROBLEMS_SHOWN));
    }
    lines.push("The other entries were applied.".to_owned());
    Toast::error(lines.join(
        "
",
    ))
    .title("The key bindings file has mistakes")
}

/// Gives `view` the indentation its settings ask for, or the one its text
/// already uses when nothing but the user's own settings says otherwise.
fn set_indentation(view: &mut EditorView, resolved: &Resolved, cx: &mut Context<EditorView>) {
    let config = &resolved.settings.editor;
    let detected = (config.detect_indentation && !resolved.indentation_set)
        .then(|| {
            let buffer = view.editor().buffer();
            // A prefix is plenty to judge indentation.
            let end = buffer.len().min(256 * 1024);
            let end = buffer.rope().byte_to_char(end);
            detect_indentation(&buffer.rope().slice(..end).to_string())
        })
        .flatten();
    let (spaces, width) = detected.unwrap_or((config.insert_spaces, config.tab_size));
    let settings = view.editor_mut(cx).settings_mut();
    settings.insert_spaces = spaces;
    settings.tab_width = width.clamp(1, 16);
}

/// Gives `view` the look and the typing aids its settings ask for.
fn set_look(
    view: &mut EditorView,
    settings: &Settings,
    window: &Window,
    cx: &mut Context<EditorView>,
) {
    let config = &settings.editor;
    let editing = view.editor_mut(cx).settings_mut();
    editing.auto_close = config.auto_close_brackets;
    editing.smart_paste = config.smart_paste;
    view.set_soft_wrap(config.word_wrap.is_on(), cx);
    view.set_appearance(config.appearance(), window, cx);
    view.set_comment_accents(
        &comment_tags::accents(&config.comment_tags, config.comment_accents),
        cx,
    );
    view.set_inline_blame(settings.git.inline_blame, cx);
    view.set_hides_values(settings.files.env_censor, cx);
}

impl Workspace {
    /// The settings of `editor`: those of its language, and the folder's and
    /// `.editorconfig`'s for its file, over the user's.
    pub(super) fn editor_settings(&self, editor: &Entity<EditorView>, cx: &App) -> Resolved {
        let view = editor.read(cx);
        layers::resolve(
            cx,
            self.settings_scope(),
            &self.window_settings,
            view.language().map(|language| language.name()),
            view.path(),
        )
    }

    /// Gives a newly opened editor the configured indentation, or the one
    /// its text already uses, and the configured look.
    pub(super) fn apply_editor_settings(
        &self,
        editor: &Entity<EditorView>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let resolved = self.editor_settings(editor, cx);
        editor.update(cx, |view, cx| {
            set_indentation(view, &resolved, cx);
            set_look(view, &resolved.settings, window, cx);
        });
    }

    /// Gives an editor the settings of its language again, once its
    /// language was chosen.
    pub(super) fn apply_language_settings(
        &self,
        editor: &Entity<EditorView>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let resolved = self.editor_settings(editor, cx);
        editor.update(cx, |view, cx| {
            set_look(view, &resolved.settings, window, cx);
        });
    }

    /// Gives every open editor the indentation its settings ask for, as
    /// after the files that say so changed.
    pub(super) fn apply_indentation_settings(&mut self, cx: &mut Context<Self>) {
        for editor in self.items.iter().map(|item| &item.editor) {
            let resolved = self.editor_settings(editor, cx);
            editor.update(cx, |view, cx| set_indentation(view, &resolved, cx));
        }
    }

    pub(super) fn toggle_word_wrap(
        &mut self,
        _: &ToggleWordWrap,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let wrap = &mut self.window_settings.editor.word_wrap;
        *wrap = if wrap.is_on() {
            WordWrap::Off
        } else {
            WordWrap::On
        };
        self.apply_view_settings(window, cx);
    }

    pub(super) fn toggle_breadcrumbs(
        &mut self,
        _: &ToggleBreadcrumbs,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let breadcrumbs = &mut self.window_settings.editor.breadcrumbs;
        *breadcrumbs = !*breadcrumbs;
        self.sync_outlines(window, cx);
        cx.notify();
    }

    /// Keeps the panel beside the completion list as the user left it: in
    /// every editor, and in the settings file.
    pub(super) fn completion_docs_toggled(
        &mut self,
        visible: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.window_settings.editor.completion_docs = visible;
        self.apply_view_settings(window, cx);
        Self::save_flag("editor.completion_docs", visible, window, cx);
    }

    /// Stops asking a question the user ticked "Don't ask again" on: `update` turns its setting
    /// off for the session, and the settings file keeps `key` off.
    pub(super) fn stop_asking(
        &mut self,
        key: &str,
        update: fn(&mut Settings),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        update(&mut self.window_settings);
        Self::save_flag(key, false, window, cx);
    }

    /// Writes the switch `key` into the settings file, so a choice made from
    /// a button outlives the session.
    pub(super) fn save_flag(key: &str, on: bool, window: &mut Window, cx: &mut Context<Self>) {
        Self::save_setting(key, &serde_json::Value::Bool(on), window, cx);
    }

    /// Writes `value` as the setting `key` into the settings file, and takes
    /// the file as it is then as applied, so that the next look at it does not
    /// announce Vireo's own change, nor the file it created, as a reload.
    pub(super) fn save_setting(
        key: &str,
        value: &serde_json::Value,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let saved = settings_path().ok_or_else(|| "there is no configuration folder".to_owned());
        let saved = saved.and_then(|path| {
            document::save_key(&path, key, value)?;
            let text = std::fs::read_to_string(&path).ok();
            layers::apply_user_file(text.as_deref(), cx).map(drop)
        });
        if let Err(err) = saved {
            window.push_notification(
                Toast::warning(err).title("The change lasts until Vireo closes"),
                cx,
            );
        }
    }

    /// Wraps every open editor and gives it the look the settings say.
    pub(super) fn apply_view_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // Every view, a host out of sight too: it decides what the others show.
        for editor in self.items.iter().map(|item| &item.editor) {
            let resolved = self.editor_settings(editor, cx);
            editor.update(cx, |view, cx| {
                set_look(view, &resolved.settings, window, cx);
            });
        }
        self.apply_folding(window, cx);
        self.sync_todo(cx);
    }

    pub(super) fn toggle_inlay_hints(
        &mut self,
        _: &ToggleInlayHints,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let hints = &mut self.window_settings.editor.inlay_hints;
        *hints = if hints.is_on() {
            InlayHints::Off
        } else {
            InlayHints::On
        };
        self.apply_inlay_hints(window, cx);
    }

    pub(super) fn open_settings_json(
        &mut self,
        _: &OpenSettingsJson,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(path) = settings_path() {
            self.open_config_file(path, &Settings::default_file(), window, cx);
        }
    }

    pub(super) fn open_keybindings_file(
        &mut self,
        _: &OpenKeybindingsFile,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(path) = keybindings_path() {
            self.open_config_file(path, keymap::TEMPLATE, window, cx);
        }
    }

    /// Opens a file of the configuration folder, creating it from
    /// `contents` first when it does not exist yet. False when it could
    /// not be created.
    pub(super) fn open_config_file(
        &mut self,
        path: PathBuf,
        contents: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !path.exists() {
            let write = || -> std::io::Result<()> {
                if let Some(dir) = path.parent() {
                    std::fs::create_dir_all(dir)?;
                }
                std::fs::write(&path, contents)
            };
            if let Err(err) = write() {
                window.push_notification(Toast::error(err.to_string()), cx);
                return false;
            }
        }
        self.open_path(path, window, cx);
        true
    }

    /// Applies the key bindings file again after it was saved in the editor.
    pub(super) fn keybindings_saved(
        &self,
        path: &Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !keybindings::is_keybindings_file(path) {
            return;
        }
        let Ok(text) = std::fs::read_to_string(path) else {
            return;
        };
        let problems = keybindings::reload(&text, cx);
        if problems.is_empty() {
            window.push_notification(Toast::success("Key bindings applied."), cx);
        } else {
            window.push_notification(problems_notification(&problems), cx);
        }
        self.refresh_shortcuts(cx);
    }

    /// Reports mistakes in the key bindings file found at startup.
    pub(super) fn report_key_problems(window: &mut Window, cx: &mut Context<Self>) {
        let problems = keybindings::take_startup_problems(cx);
        if !problems.is_empty() {
            // The window has no root to show notifications in yet.
            window.defer(cx, move |window, cx| {
                window.push_notification(problems_notification(&problems), cx);
            });
        }
    }

    /// Saves `editor` a moment after typing stops, when so configured.
    pub(super) fn schedule_auto_save(
        &mut self,
        editor: &Entity<EditorView>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Notes and ideas are kept saved whatever the setting says: they are not files the
        // user is careful with, but thoughts they would lose.
        let path = editor.read(cx).path();
        let scratch = path.is_some_and(Self::is_scratch_note);
        if (self.window_settings.files.auto_save != AutoSave::AfterDelay && !scratch)
            || path.is_none()
        {
            return;
        }
        let id = self.doc_id(editor);
        let target = editor.clone();
        let task = cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(AUTO_SAVE_DELAY).await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.auto_saves.remove(&id);
                if target.read(cx).editor().is_dirty() {
                    this.save_with(&target, Saving::Auto, window, cx, Box::new(|_, _, _| {}));
                }
            });
        });
        self.auto_saves.insert(id, task);
    }

    /// Saves every modified file that has a path, for `on_focus_change`.
    pub(super) fn save_all_on_blur(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.window_settings.files.auto_save != AutoSave::OnFocusChange {
            return;
        }
        let dirty: Vec<_> = self
            .hosts()
            .filter(|editor| {
                let view = editor.read(cx);
                view.path().is_some() && view.editor().is_dirty()
            })
            .cloned()
            .collect();
        for editor in dirty {
            self.save_with(&editor, Saving::Auto, window, cx, Box::new(|_, _, _| {}));
        }
    }

    /// Records the folder and files open now, for the next start, and
    /// lists them with the other windows' for choosing among windows.
    pub(super) fn save_session(&self, cx: &Context<Self>) {
        if self.restoring {
            return;
        }
        // The tabs that are not files, which the groups name by a marker.
        let mut pages = Vec::new();
        let groups = self.area.groups.shape().filter_map(&mut |key| {
            let page = match key {
                TabKey::Browser(_) => self
                    .browser_for(key)
                    .map(|view| view.read(cx).url().to_owned())
                    .filter(|url| !url.is_empty())
                    .map(|url| Page::Browser { url }),
                TabKey::Scratch(_) => self.scratch_item(key).cloned().map(Page::Scratch),
                TabKey::Request(_) => self
                    .request_snapshot(key, cx)
                    .map(|snapshot| Page::Request(Box::new(snapshot))),
                TabKey::Page(_) => self.surface_snapshot(key).map(Page::Surface),
                _ => None,
            };
            if let Some(page) = page {
                pages.push(page);
                return Some(page_marker(pages.len() - 1));
            }
            let path = self.editor_for(key)?.read(cx).path()?;
            Some(path.to_path_buf())
        });
        let mut roots = self.projects.iter().map(|project| project.root.clone());
        let session = Session::new(roots.next(), groups)
            .with_pages(pages)
            .with_more_folders(roots.collect())
            .with_workspace(self.saved_as.as_ref().map(|saved| saved.file.clone()))
            .with_layout(self.layout(cx));
        crate::windows::report(
            self.window,
            session,
            self.window_label(cx),
            self.is_blank(),
            cx,
        );
    }

    /// Reopens what a window had open, as `session` says, and lays the
    /// window out as it was. With none the window opens empty, laid out as
    /// the last one used was.
    pub(super) fn restore_session(
        &mut self,
        session: Option<&Session>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(session) = session {
            self.reopen_session(session, window, cx);
        }
        let layout = session
            .and_then(|session| session.layout.clone())
            .map(Layout::sanitized);
        self.restore_layout(layout, window, cx);
    }

    fn reopen_session(&mut self, session: &Session, window: &mut Window, cx: &mut Context<Self>) {
        self.restoring = true;
        let folders: Vec<PathBuf> = session
            .folder
            .iter()
            .chain(&session.more_folders)
            .cloned()
            .collect();
        self.reopen_folders(session.workspace.as_deref(), &folders, window, cx);
        self.reopen_groups(&session.shape(), &session.pages, window, cx);
        self.restoring = false;
        self.groups_changed(window, cx);
        self.reopen_preview(window, cx);
    }
}
