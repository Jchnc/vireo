//! What the window keeps for extensions: the state their scripts read
//! (the active editor, the open folders), the events that report changes to
//! it, and the marks and status items their scripts put on screen.
//!
//! Nothing here runs a script. The window hands the host a cheap snapshot of
//! the active editor (the text is a shared rope, not a copy) and tells it
//! what happened; frequent events wait for a pause or a beat first.

use std::collections::{BTreeMap, HashMap};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use vireo_editor_core::Edit;
use vireo_editor_view::{Adornment, AdornmentKind, AdornmentTone, EditorView};
use vireo_extensions::{
    Decoration, DecorationKind, EditorSnapshot, Event, Folder, Position, Selection, TextEdit, Tone,
};
use vireo_ui::gpui::{App, Context, Entity, SharedString, Task, Window};

use super::Workspace;
use super::ext_language::offset_at;
use super::project::ProjectSource;
use crate::extensions::{self, icon_path};
use crate::settings::extension as extension_settings;
use crate::status_bar::ExtraStatus;

/// How long typing must pause before extensions hear that the text changed.
const CHANGE_PAUSE: Duration = Duration::from_millis(300);

/// The shortest time between two reports of a moved selection.
const SELECTION_BEAT: Duration = Duration::from_millis(120);

/// What a script put in a status bar item.
struct StatusText {
    text: String,
    icon: Option<SharedString>,
    tooltip: Option<String>,
}

/// A notice of work that goes on, which a script keeps up to date.
pub(super) struct Progress {
    pub title: String,
    pub detail: Option<String>,
    pub percent: Option<u8>,
    pub cancellable: bool,
}

impl Progress {
    /// What the status bar says: the title, what it is on, and how far it is.
    fn text(&self) -> String {
        let mut text = self.title.clone();
        if let Some(detail) = &self.detail {
            text.push_str(" \u{b7} ");
            text.push_str(detail);
        }
        if let Some(percent) = self.percent {
            let _ = write!(text, " \u{b7} {percent}%");
        }
        text
    }
}

/// Window state for extensions.
#[derive(Default)]
pub(super) struct ExtensionState {
    /// Status items scripts set, by extension and key; `None` hides one.
    status: BTreeMap<(String, String), Option<StatusText>>,
    /// The notices of progress scripts show, by extension and number.
    progress: BTreeMap<(String, u64), Progress>,
    /// The marks each extension draws, by extension and file.
    pub(super) marks: HashMap<(String, PathBuf), Arc<[Decoration]>>,
    /// The task each terminal an extension started runs as, by extension and terminal.
    pub(in crate::workspace) terminals: HashMap<(String, u64), String>,
    change: Option<Task<()>>,
    selection: Option<Task<()>>,
    /// The editor extensions were last told is the active one.
    active: Option<vireo_ui::gpui::EntityId>,
}

impl ExtensionState {
    /// Forgets the status items and notices of progress the script of `extension` had set.
    pub(super) fn drop_status_of(&mut self, extension: &str) {
        self.status.retain(|(owner, _), _| owner != extension);
        self.progress.retain(|(owner, _), _| owner != extension);
    }

    /// Forgets what every script had set, for scripts that start over.
    pub(super) fn drop_all_status(&mut self) {
        self.status.clear();
        self.progress.clear();
    }

    /// Shows, updates or removes the notice of progress `id` of `extension`.
    pub(super) fn set_progress(&mut self, extension: String, id: u64, notice: Option<Progress>) {
        match notice {
            Some(notice) => self.progress.insert((extension, id), notice),
            None => self.progress.remove(&(extension, id)),
        };
    }
}

/// The quiet warning in the status bar about extensions that keep taking long, which opens the
/// monitor. Nothing while none was reported or since the monitor was opened.
pub(super) fn slow_item(cx: &App) -> Option<ExtraStatus> {
    let slow = extensions::slow_extensions(cx);
    let (name, calls) = slow.first()?;
    let (text, tooltip) = match slow.len() {
        1 => (
            format!("{name} is slow"),
            format!("{name} took long in {calls} calls in the last minute. Click to see what it does."),
        ),
        count => (
            format!("{count} extensions are slow"),
            "Some extensions took long in several calls in the last minute. Click to see what they do."
                .to_owned(),
        ),
    };
    Some(ExtraStatus {
        key: ("vireo".to_owned(), "slow-extension".to_owned()),
        text,
        icon: icon_path("triangle-alert"),
        tooltip: Some(tooltip),
        command: Some("vireo.extensions.show-running".to_owned()),
        busy: false,
        cancel: None,
    })
}

impl Workspace {
    /// The status items to draw: the declared ones, with what scripts set
    /// over them, then the scripts' own.
    pub(super) fn extension_status_items(
        &self,
        language: Option<&str>,
        cx: &Context<Self>,
    ) -> Vec<ExtraStatus> {
        let Some(registry) = cx.try_global::<extensions::Extensions>() else {
            return Vec::new();
        };
        let state = &self.extensions;
        let mut items = Vec::new();
        for spec in &registry.status_items {
            if spec
                .when
                .as_ref()
                .is_some_and(|when| !when.holds(true, language))
            {
                continue;
            }
            let set = state.status.get(&(spec.extension.clone(), spec.id.clone()));
            let (text, icon, tooltip) = match set {
                Some(None) => continue,
                Some(Some(set)) => (
                    set.text.clone(),
                    set.icon.clone().or_else(|| spec.icon.clone()),
                    set.tooltip.clone().or_else(|| spec.tooltip.clone()),
                ),
                None => (spec.text.clone(), spec.icon.clone(), spec.tooltip.clone()),
            };
            items.push(ExtraStatus {
                key: (spec.extension.clone(), spec.id.clone()),
                text,
                icon,
                tooltip,
                command: spec.command.clone(),
                busy: false,
                cancel: None,
            });
        }
        let declared = |key: &(String, String)| {
            registry
                .status_items
                .iter()
                .any(|spec| (&spec.extension, &spec.id) == (&key.0, &key.1))
        };
        for (key, set) in &state.status {
            if let Some(set) = set.as_ref().filter(|_| !declared(key)) {
                items.push(ExtraStatus {
                    key: key.clone(),
                    text: set.text.clone(),
                    icon: set.icon.clone(),
                    tooltip: set.tooltip.clone(),
                    command: None,
                    busy: false,
                    cancel: None,
                });
            }
        }
        items.extend(slow_item(cx));
        items.extend(
            state
                .progress
                .iter()
                .map(|((extension, id), notice)| ExtraStatus {
                    key: (extension.clone(), format!("progress:{id}")),
                    text: notice.text(),
                    icon: None,
                    tooltip: notice.cancellable.then(|| "Click to cancel".to_owned()),
                    command: None,
                    busy: true,
                    cancel: notice.cancellable.then_some(*id),
                }),
        );
        items
    }

    pub(super) fn set_extension_status(
        &mut self,
        extension: String,
        key: String,
        item: Option<(String, Option<&str>, Option<String>)>,
    ) {
        let value = item.map(|(text, icon, tooltip)| StatusText {
            text,
            icon: icon.and_then(icon_path),
            tooltip,
        });
        self.extensions.status.insert((extension, key), value);
    }

    /// The snapshot of what `editor` holds, for scripts to read.
    fn snapshot_of(editor: &EditorView) -> EditorSnapshot {
        let buffer = editor.editor().buffer();
        let rope = buffer.rope();
        let position = |offset: usize| {
            let line = rope.byte_to_line(offset);
            let column = rope.byte_to_char(offset) - rope.line_to_char(line);
            Position::new(
                u32::try_from(line).unwrap_or(u32::MAX),
                u32::try_from(column).unwrap_or(u32::MAX),
            )
        };
        let selections = editor.editor().selections();
        let newest = selections.newest_index();
        let mut ordered: Vec<Selection> = selections
            .iter()
            .map(|selection| Selection {
                anchor: position(selection.anchor),
                head: position(selection.head),
            })
            .collect();
        // The primary selection comes first.
        ordered.swap(0, newest);
        EditorSnapshot {
            file: editor.path().map(|path| path.display().to_string()),
            language: editor.language().map(|language| language.name().to_owned()),
            text: rope.clone(),
            selections: ordered,
            version: buffer.version(),
        }
    }

    /// Gives extensions the active editor, the open folders, each with the file system its files
    /// are on, and the file the workspace is saved in.
    pub(super) fn publish_to_extensions(&self, cx: &Context<Self>) {
        let editor = self
            .active_editor()
            .filter(|_| !self.is_visiting_welcome())
            .map(|editor| Self::snapshot_of(editor.read(cx)));
        let folders = self
            .projects
            .iter()
            .map(|project| Folder {
                root: project.root.clone(),
                fs: match &project.source {
                    ProjectSource::Local => vireo_fs::local(),
                    ProjectSource::Remote { fs, .. } => Arc::clone(fs),
                },
            })
            .collect();
        let file = self.saved_as.as_ref().map(|saved| saved.file.clone());
        extensions::publish(editor, folders, file, cx);
    }

    /// Forgets what extensions that no longer run had put on screen: the status items their
    /// scripts set and the marks they drew.
    pub(crate) fn drop_stale_extension_state(&mut self, cx: &mut Context<Self>) {
        let alive: Vec<String> = cx
            .try_global::<extensions::Extensions>()
            .map(|registry| {
                registry
                    .list
                    .iter()
                    .map(|extension| extension.manifest.id.clone())
                    .collect()
            })
            .unwrap_or_default();
        self.extensions
            .status
            .retain(|(owner, _), _| alive.contains(owner));
        let mut gone: Vec<String> = self
            .extensions
            .marks
            .keys()
            .map(|(owner, _)| owner.clone())
            .filter(|owner| !alive.contains(owner))
            .collect();
        gone.dedup();
        for owner in gone {
            self.clear_extension_marks(&owner, cx);
        }
        let reporting: Vec<String> = self
            .extension_diagnostics_owners()
            .into_iter()
            .filter(|owner| !alive.contains(owner))
            .collect();
        for owner in reporting {
            self.clear_extension_diagnostics(&owner, cx);
        }
        cx.notify();
    }

    /// Gives each extension the values the settings hold for it.
    pub(crate) fn push_extension_settings(&self, cx: &App) {
        let Some(registry) = cx.try_global::<extensions::Extensions>() else {
            return;
        };
        for extension in registry
            .list
            .iter()
            .filter(|extension| !extension.manifest.settings.is_empty())
        {
            let id = &extension.manifest.id;
            let values = extension_settings::values_of(&self.window_settings.extensions, id);
            extensions::set_settings(id, values, cx);
        }
    }

    /// Tells extensions another editor is the active one, when it is.
    pub(super) fn extension_active_changed(&mut self, cx: &mut Context<Self>) {
        let active = self.active_editor().map(Entity::entity_id);
        if self.extensions.active == active || !extensions::any_loaded(cx) {
            return;
        }
        self.extensions.active = active;
        self.publish_to_extensions(cx);
        let (file, language) = self.active_file_and_language(cx);
        extensions::emit(Event::ActiveEditorChanged { file, language }, cx);
    }

    fn active_file_and_language(&self, cx: &Context<Self>) -> (Option<String>, Option<String>) {
        self.active_editor().map_or((None, None), |editor| {
            let view = editor.read(cx);
            (
                view.path().map(|path| path.display().to_string()),
                view.language().map(|language| language.name().to_owned()),
            )
        })
    }

    /// Tells extensions the text changed, once typing pauses.
    pub(super) fn extension_text_changed(
        &mut self,
        editor: &Entity<EditorView>,
        cx: &mut Context<Self>,
    ) {
        if self.active_editor() != Some(editor) || !extensions::any_loaded(cx) {
            return;
        }
        self.extensions.change = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(CHANGE_PAUSE).await;
            this.update(cx, |this, cx| {
                this.publish_to_extensions(cx);
                let (file, language) = this.active_file_and_language(cx);
                extensions::emit(Event::Changed { file, language }, cx);
            })
            .ok();
        }));
    }

    /// What follows the cursor of `editor` moving.
    pub(super) fn cursor_moved(&mut self, editor: &Entity<EditorView>, cx: &mut Context<Self>) {
        self.note_cursor_moved(editor, cx);
        self.extension_selection_moved(editor, cx);
    }

    /// Tells extensions the selection moved, at most once per beat.
    pub(super) fn extension_selection_moved(
        &mut self,
        editor: &Entity<EditorView>,
        cx: &mut Context<Self>,
    ) {
        if self.active_editor() != Some(editor)
            || !extensions::any_loaded(cx)
            || self.extensions.selection.is_some()
        {
            return;
        }
        self.extensions.selection = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SELECTION_BEAT).await;
            this.update(cx, |this, cx| {
                this.publish_to_extensions(cx);
                let (file, language) = this.active_file_and_language(cx);
                extensions::emit(Event::SelectionChanged { file, language }, cx);
                this.extensions.selection = None;
            })
            .ok();
        }));
    }

    /// Replaces the marks of `extension` in `file` and draws them in the
    /// editors that show it.
    pub(super) fn set_extension_marks(
        &mut self,
        extension: &str,
        file: &str,
        marks: Arc<[Decoration]>,
        cx: &mut Context<Self>,
    ) {
        let key = (extension.to_owned(), PathBuf::from(file));
        if marks.is_empty() {
            self.extensions.marks.remove(&key);
        } else {
            self.extensions.marks.insert(key, marks);
        }
        let editors: Vec<_> = self.items.iter().map(|item| item.editor.clone()).collect();
        for editor in editors {
            if editor.read(cx).path() == Some(Path::new(file)) {
                self.draw_extension_marks(&editor, Some(extension), cx);
            }
        }
        self.prune_widget_updates(extension);
    }

    /// Takes away the marks of every extension.
    pub(super) fn clear_all_extension_marks(&mut self, cx: &mut Context<Self>) {
        let owners: std::collections::BTreeSet<String> = self
            .extensions
            .marks
            .keys()
            .map(|(owner, _)| owner.clone())
            .collect();
        for owner in owners {
            self.clear_extension_marks(&owner, cx);
        }
    }

    /// Takes away every mark `extension` draws.
    pub(super) fn clear_extension_marks(&mut self, extension: &str, cx: &mut Context<Self>) {
        self.extensions
            .marks
            .retain(|(owner, _), _| owner != extension);
        for editor in self.items.iter().map(|item| item.editor.clone()) {
            editor.update(cx, |view, cx| {
                view.clear_adornments(&SharedString::from(extension.to_owned()), cx);
            });
        }
        self.clear_extension_rows(extension, cx);
    }

    /// Draws the marks extensions set for the file of `editor`: those of
    /// `only`, or of every extension.
    pub(super) fn draw_extension_marks(
        &mut self,
        editor: &Entity<EditorView>,
        only: Option<&str>,
        cx: &mut Context<Self>,
    ) {
        let Some(path) = editor.read(cx).path().map(Path::to_path_buf) else {
            return;
        };
        let owners: Vec<String> = match only {
            Some(owner) => vec![owner.to_owned()],
            None => self
                .extensions
                .marks
                .keys()
                .filter(|(_, file)| *file == path)
                .map(|(owner, _)| owner.clone())
                .collect(),
        };
        for owner in owners {
            let set = self
                .extensions
                .marks
                .get(&(owner.clone(), path.clone()))
                .cloned()
                .unwrap_or_else(|| Arc::from([]));
            let marks = adornments_of(&set);
            editor.update(cx, |view, cx| {
                view.set_adornments(SharedString::from(owner.clone()), marks, cx);
            });
            self.draw_extension_rows(editor, &owner, &set, cx);
        }
    }

    /// Selects the text a script named in the document of `file`, and shows it.
    pub(super) fn select_for_extension(
        &mut self,
        file: Option<&str>,
        (start, end): (Position, Position),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(editor) = self
            .items
            .iter()
            .map(|item| item.editor.clone())
            .find(|editor| {
                editor
                    .read(cx)
                    .path()
                    .map(|path| path.display().to_string())
                    .as_deref()
                    == file
            })
        else {
            return;
        };
        self.activate_editor(&editor, window, cx);
        let range = {
            let view = editor.read(cx);
            let buffer = view.editor().buffer();
            offset_at(buffer.rope(), start)..offset_at(buffer.rope(), end)
        };
        editor.update(cx, |view, cx| view.select_range(range, window, cx));
    }

    /// Applies edits a script asked for as one undo step, and answers it.
    pub(super) fn apply_extension_edit(
        &mut self,
        file: Option<&str>,
        version: u64,
        edits: &[TextEdit],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let editor = self
            .items
            .iter()
            .map(|item| item.editor.clone())
            .find(|editor| {
                editor
                    .read(cx)
                    .path()
                    .map(|path| path.display().to_string())
                    .as_deref()
                    == file
            })
            .ok_or("the document is no longer open")?;
        let edits = {
            let view = editor.read(cx);
            let buffer = view.editor().buffer();
            if buffer.version() != version {
                return Err("the document changed since it was read".to_owned());
            }
            let rope = buffer.rope();
            edits
                .iter()
                .map(|edit| Edit {
                    range: offset_at(rope, edit.start)..offset_at(rope, edit.end),
                    text: edit.text.clone(),
                })
                .collect::<Vec<_>>()
        };
        let applied = editor.update(cx, |view, cx| view.apply_edits(edits, window, cx));
        applied
            .then_some(())
            .ok_or_else(|| "the edits do not fit the document".to_owned())
    }
}

/// The marks of the editor as the view draws them. Icons Vireo does not
/// have are left out.
fn adornments_of(marks: &[Decoration]) -> Arc<[Adornment]> {
    marks
        .iter()
        .filter_map(|mark| {
            let kind = match &mark.kind {
                DecorationKind::Highlight => AdornmentKind::Band,
                DecorationKind::After(text) => AdornmentKind::After(text.clone().into()),
                DecorationKind::Icon(name) => AdornmentKind::Icon(icon_path(name)?),
                DecorationKind::Rows { .. } | DecorationKind::Widget { .. } => return None,
                DecorationKind::Underline => AdornmentKind::Underline {
                    end_column: if mark.end.line == mark.start.line {
                        mark.end.column as usize
                    } else {
                        usize::MAX
                    },
                },
            };
            Some(Adornment {
                line: mark.start.line as usize,
                column: mark.start.column as usize,
                kind,
                tone: match mark.tone {
                    Tone::Accent => AdornmentTone::Accent,
                    Tone::Info => AdornmentTone::Info,
                    Tone::Success => AdornmentTone::Success,
                    Tone::Warning => AdornmentTone::Warning,
                    Tone::Error => AdornmentTone::Error,
                    Tone::Muted => AdornmentTone::Muted,
                },
            })
        })
        .collect()
}
