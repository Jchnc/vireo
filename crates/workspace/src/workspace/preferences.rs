//! Settings applied to editors, auto save, and the saved session.

use std::path::Path;
use std::time::Duration;

use vireo_editor_view::EditorView;
use vireo_ui::gpui::component::WindowExt as _;
use vireo_ui::gpui::component::notification::Notification;
use vireo_ui::gpui::{Context, Entity, Window};

use super::Workspace;
use crate::actions::{OpenSettings, ToggleInlayHints, ToggleWordWrap};
use crate::session::Session;
use crate::settings::{
    self, AutoSave, InlayHints, Settings, WordWrap, detect_indentation, settings_path,
};

/// Pause after typing before a file saves itself with `after_delay`.
const AUTO_SAVE_DELAY: Duration = Duration::from_secs(1);

impl Workspace {
    /// Gives a newly opened editor the configured indentation, or the one
    /// its text already uses.
    pub(super) fn apply_editor_settings(editor: &Entity<EditorView>, cx: &mut Context<Self>) {
        let config = settings::settings(cx).editor;
        editor.update(cx, |view, cx| {
            let detected = config
                .detect_indentation
                .then(|| {
                    let buffer = view.editor().buffer();
                    // A prefix is plenty to judge indentation.
                    let end = buffer.len().min(256 * 1024);
                    let end = buffer.rope().byte_to_char(end);
                    detect_indentation(&buffer.rope().slice(..end).to_string())
                })
                .flatten();
            let settings = view.editor_mut(cx).settings_mut();
            let (spaces, width) = detected.unwrap_or((config.insert_spaces, config.tab_size));
            settings.insert_spaces = spaces;
            settings.tab_width = width.clamp(1, 16);
            settings.auto_close = config.auto_close_brackets;
            view.set_soft_wrap(config.word_wrap.is_on(), cx);
        });
    }

    pub(super) fn toggle_word_wrap(
        &mut self,
        _: &ToggleWordWrap,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut settings = settings::settings(cx);
        settings.editor.word_wrap = if settings.editor.word_wrap.is_on() {
            WordWrap::Off
        } else {
            WordWrap::On
        };
        cx.set_global(settings);
        self.apply_word_wrap(cx);
    }

    /// Wraps every open editor as the settings say.
    pub(super) fn apply_word_wrap(&self, cx: &mut Context<Self>) {
        let wrap = settings::settings(cx).editor.word_wrap.is_on();
        for editor in self.tabs() {
            editor.update(cx, |view, cx| view.set_soft_wrap(wrap, cx));
        }
    }

    pub(super) fn toggle_inlay_hints(
        &mut self,
        _: &ToggleInlayHints,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut settings = settings::settings(cx);
        settings.editor.inlay_hints = if settings.editor.inlay_hints.is_on() {
            InlayHints::Off
        } else {
            InlayHints::On
        };
        cx.set_global(settings);
        self.apply_inlay_hints(window, cx);
    }

    /// Applies the inlay hint setting once the settings file was saved.
    pub(super) fn apply_saved_inlay_setting(
        &mut self,
        path: &Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if settings_path().as_deref() == Some(path) {
            self.apply_inlay_hints(window, cx);
        }
    }

    pub(super) fn open_settings(
        &mut self,
        _: &OpenSettings,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(path) = settings_path() else {
            return;
        };
        if !path.exists() {
            let write = || -> std::io::Result<()> {
                if let Some(dir) = path.parent() {
                    std::fs::create_dir_all(dir)?;
                }
                std::fs::write(&path, Settings::default_file())
            };
            if let Err(err) = write() {
                window.push_notification(Notification::error(err.to_string()), cx);
                return;
            }
        }
        self.open_path(path, window, cx);
    }

    /// Applies the settings file again after it was saved in the editor.
    pub(super) fn settings_saved(path: &Path, window: &mut Window, cx: &mut Context<Self>) {
        if settings_path().as_deref() != Some(path) {
            return;
        }
        let Ok(text) = std::fs::read_to_string(path) else {
            return;
        };
        match Settings::parse(&text) {
            Ok(settings) => {
                settings.apply(cx);
                window.push_notification(Notification::success("Settings applied."), cx);
            }
            Err(err) => {
                window.push_notification(
                    Notification::error(err).title("The settings file has a mistake"),
                    cx,
                );
            }
        }
    }

    /// Saves `editor` a moment after typing stops, when so configured.
    pub(super) fn schedule_auto_save(
        &mut self,
        editor: &Entity<EditorView>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if settings::settings(cx).files.auto_save != AutoSave::AfterDelay
            || editor.read(cx).path().is_none()
        {
            return;
        }
        let id = editor.entity_id();
        let target = editor.clone();
        let task = cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(AUTO_SAVE_DELAY).await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.auto_saves.remove(&id);
                if target.read(cx).editor().is_dirty() {
                    this.save_then(&target, window, cx, Box::new(|_, _, _| {}));
                }
            });
        });
        self.auto_saves.insert(id, task);
    }

    /// Saves every modified file that has a path, for `on_focus_change`.
    pub(super) fn save_all_on_blur(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if settings::settings(cx).files.auto_save != AutoSave::OnFocusChange {
            return;
        }
        let dirty: Vec<_> = self
            .tabs()
            .filter(|editor| {
                let view = editor.read(cx);
                view.path().is_some() && view.editor().is_dirty()
            })
            .cloned()
            .collect();
        for editor in dirty {
            self.save_then(&editor, window, cx, Box::new(|_, _, _| {}));
        }
    }

    /// Records the folder and files open now, for the next start.
    pub(super) fn save_session(&self, cx: &Context<Self>) {
        if self.restoring {
            return;
        }
        Session {
            folder: self.project.as_ref().map(|project| project.root.clone()),
            files: self
                .tabs()
                .filter_map(|editor| editor.read(cx).path().map(Path::to_path_buf))
                .collect(),
            active: self.active_index(),
        }
        .save();
    }

    /// Reopens the last session's folder and files.
    pub(super) fn restore_session(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !settings::settings(cx).window.restore_session {
            return;
        }
        let Some(session) = Session::load() else {
            return;
        };
        self.restoring = true;
        if let Some(folder) = session.folder {
            self.set_project(folder, window, cx);
        }
        for file in &session.files {
            self.open_path(file.clone(), window, cx);
        }
        self.restoring = false;
        if !session.files.is_empty() {
            self.activate(session.active.min(session.files.len() - 1), window, cx);
        }
    }
}
