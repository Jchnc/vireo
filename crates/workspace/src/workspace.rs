use std::path::{Path, PathBuf};

use vireo_editor_core::{Buffer, Editor};
use vireo_editor_view::{EditorEvent, EditorView};
use vireo_ui::gpui::component::{ActiveTheme as _, TitleBar, h_flex, v_flex};
use vireo_ui::gpui::{
    AppContext as _, Context, Entity, FocusHandle, Focusable as _, InteractiveElement as _,
    IntoElement, ParentElement as _, PathPromptOptions, PromptLevel, Render, SharedString,
    Styled as _, Subscription, Window, div, px,
};

use vireo_ui::ActiveVireoTheme as _;

use crate::actions::{
    CloseTab, KEY_CONTEXT, NewFile, NextTab, Open, PreviousTab, Save, SaveAs, shortcut_label,
};
use crate::{status_bar, tab_bar};

const UNTITLED: &str = "Untitled";

// Continuation run once a save or a confirmation completes. Boxed so that
// chained confirmations (saving several files in turn) have a nameable type.
type Then = Box<dyn FnOnce(&mut Workspace, &mut Window, &mut Context<Workspace>)>;

struct Item {
    editor: Entity<EditorView>,
    _events: Subscription,
}

/// Root view of a Vireo window: open files as tabs between the title and
/// status bars.
pub struct Workspace {
    items: Vec<Item>,
    active: usize,
    focus_handle: FocusHandle,
    close_confirmed: bool,
}

impl Workspace {
    /// Creates the workspace, editing `path` when given.
    ///
    /// A path that does not exist yet opens as an empty file saved there.
    pub fn new(path: Option<PathBuf>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let workspace = cx.entity().downgrade();
        window.on_window_should_close(cx, move |window, cx| {
            workspace
                .update(cx, |this, cx| this.should_close(window, cx))
                .unwrap_or(true)
        });

        let mut this = Self {
            items: Vec::new(),
            active: 0,
            focus_handle: cx.focus_handle(),
            close_confirmed: false,
        };
        match path {
            Some(path) => this.open_path(path, window, cx),
            None => this.focus_active(window, cx),
        }
        this.sync_window_title(window, cx);
        this
    }

    // --- Items -----------------------------------------------------------

    fn active_editor(&self) -> Option<&Entity<EditorView>> {
        self.items.get(self.active).map(|item| &item.editor)
    }

    fn index_of(&self, editor: &Entity<EditorView>) -> Option<usize> {
        self.items.iter().position(|item| &item.editor == editor)
    }

    fn add_item(
        &mut self,
        editor: Editor,
        path: Option<PathBuf>,
        replace_pristine: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let view = cx.new(|cx| {
            let mut view = EditorView::new(editor, window, cx);
            view.set_path(path);
            view
        });
        let events = cx.subscribe_in(&view, window, |this, _, event, window, cx| match event {
            EditorEvent::Changed | EditorEvent::Saved => {
                this.sync_window_title(window, cx);
                cx.notify();
            }
            EditorEvent::SelectionsChanged => cx.notify(),
        });
        let item = Item {
            editor: view,
            _events: events,
        };

        // A fresh untitled tab nobody typed in is replaced rather than kept.
        if replace_pristine
            && self
                .active_editor()
                .is_some_and(|editor| is_pristine(editor, cx))
        {
            self.items[self.active] = item;
        } else {
            let index = if self.items.is_empty() {
                0
            } else {
                self.active + 1
            };
            self.items.insert(index, item);
            self.active = index;
        }
        self.focus_active(window, cx);
        self.sync_window_title(window, cx);
        cx.notify();
    }

    fn open_path(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(index) = self
            .items
            .iter()
            .position(|item| item.editor.read(cx).path() == Some(path.as_path()))
        {
            self.activate(index, window, cx);
            return;
        }
        match load(&path) {
            Ok(editor) => self.add_item(editor, Some(path), true, window, cx),
            Err(message) => report(window, cx, "The file could not be opened.", &message),
        }
    }

    pub(crate) fn activate(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        if index >= self.items.len() {
            return;
        }
        self.active = index;
        self.focus_active(window, cx);
        self.sync_window_title(window, cx);
        cx.notify();
    }

    fn remove_item(
        &mut self,
        editor: &Entity<EditorView>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(index) = self.index_of(editor) else {
            return;
        };
        self.items.remove(index);
        if index < self.active || self.active >= self.items.len() {
            self.active = self.active.saturating_sub(1);
        }
        self.focus_active(window, cx);
        self.sync_window_title(window, cx);
        cx.notify();
    }

    pub(crate) fn close_item(
        &mut self,
        editor: &Entity<EditorView>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let target = editor.clone();
        self.confirm_discard(
            editor,
            window,
            cx,
            Box::new(move |this, window, cx| this.remove_item(&target, window, cx)),
        );
    }

    fn focus_active(&self, window: &mut Window, cx: &mut Context<Self>) {
        match self.active_editor() {
            Some(editor) => {
                let handle = editor.focus_handle(cx);
                window.focus(&handle, cx);
            }
            None => window.focus(&self.focus_handle, cx),
        }
    }

    pub(crate) fn tabs(&self) -> impl Iterator<Item = &Entity<EditorView>> {
        self.items.iter().map(|item| &item.editor)
    }

    pub(crate) fn active_index(&self) -> usize {
        self.active
    }

    fn sync_window_title(&self, window: &mut Window, cx: &mut Context<Self>) {
        let title = match self.active_editor() {
            Some(editor) => format!("{} - Vireo", file_name(editor.read(cx).path())),
            None => "Vireo".to_owned(),
        };
        window.set_window_title(&title);
        window.set_window_edited(self.items.iter().any(|item| is_dirty(&item.editor, cx)));
    }

    // --- Actions ---------------------------------------------------------

    fn new_file(&mut self, _: &NewFile, window: &mut Window, cx: &mut Context<Self>) {
        // A new file is always a new tab, even next to an empty one.
        self.add_item(Editor::new(Buffer::default()), None, false, window, cx);
    }

    #[expect(clippy::unused_self, reason = "action handlers take the view")]
    fn open(&mut self, _: &Open, window: &mut Window, cx: &mut Context<Self>) {
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: None,
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = paths.await else {
                return;
            };
            let _ = this.update_in(cx, |this, window, cx| {
                for path in paths {
                    this.open_path(path, window, cx);
                }
            });
        })
        .detach();
    }

    fn save(&mut self, _: &Save, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(editor) = self.active_editor().cloned() {
            self.save_then(&editor, window, cx, Box::new(|_, _, _| {}));
        }
    }

    fn save_as(&mut self, _: &SaveAs, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(editor) = self.active_editor().cloned() {
            Self::save_as_then(&editor, window, cx, Box::new(|_, _, _| {}));
        }
    }

    fn close_tab(&mut self, _: &CloseTab, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(editor) = self.active_editor().cloned() {
            self.close_item(&editor, window, cx);
        }
    }

    fn next_tab(&mut self, _: &NextTab, window: &mut Window, cx: &mut Context<Self>) {
        if !self.items.is_empty() {
            self.activate((self.active + 1) % self.items.len(), window, cx);
        }
    }

    fn previous_tab(&mut self, _: &PreviousTab, window: &mut Window, cx: &mut Context<Self>) {
        if !self.items.is_empty() {
            let len = self.items.len();
            self.activate((self.active + len - 1) % len, window, cx);
        }
    }

    // --- Saving and confirmation -----------------------------------------

    // Runs `then` once the file is safely on disk; it is dropped if the user
    // cancels the save dialog or the write fails.
    fn save_then(
        &mut self,
        editor: &Entity<EditorView>,
        window: &mut Window,
        cx: &mut Context<Self>,
        then: Then,
    ) {
        match editor.update(cx, EditorView::save) {
            None => Self::save_as_then(editor, window, cx, then),
            Some(Ok(())) => then(self, window, cx),
            Some(Err(err)) => report(window, cx, "The file could not be saved.", &err.to_string()),
        }
    }

    fn save_as_then(
        editor: &Entity<EditorView>,
        window: &mut Window,
        cx: &mut Context<Self>,
        then: Then,
    ) {
        let current = editor.read(cx).path().map(Path::to_path_buf);
        let directory = current
            .as_deref()
            .and_then(Path::parent)
            .map(Path::to_path_buf)
            .or_else(std::env::home_dir)
            .unwrap_or_default();
        let name = file_name(current.as_deref());
        let chosen = cx.prompt_for_new_path(&directory, Some(&name));
        let editor = editor.clone();
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(path))) = chosen.await else {
                return;
            };
            let _ = this.update_in(cx, |this, window, cx| {
                editor.update(cx, |view, _| view.set_path(Some(path)));
                this.save_then(&editor, window, cx, then);
                this.sync_window_title(window, cx);
                cx.notify();
            });
        })
        .detach();
    }

    // Asks to save unsaved changes in `editor` before `then` discards it.
    fn confirm_discard(
        &mut self,
        editor: &Entity<EditorView>,
        window: &mut Window,
        cx: &mut Context<Self>,
        then: Then,
    ) {
        if !is_dirty(editor, cx) {
            then(self, window, cx);
            return;
        }
        if let Some(index) = self.index_of(editor) {
            self.activate(index, window, cx);
        }
        let message = format!(
            "Do you want to save the changes you made to {}?",
            file_name(editor.read(cx).path())
        );
        let answer = window.prompt(
            PromptLevel::Warning,
            &message,
            Some("Your changes will be lost if you don't save them."),
            &["Save", "Don't Save", "Cancel"],
            cx,
        );
        let editor = editor.clone();
        cx.spawn_in(window, async move |this, cx| {
            let Ok(answer) = answer.await else {
                return;
            };
            let _ = this.update_in(cx, |this, window, cx| match answer {
                0 => this.save_then(&editor, window, cx, then),
                1 => then(this, window, cx),
                _ => {}
            });
        })
        .detach();
    }

    // Saves each editor in turn, then runs `then`; stops if any save is
    // cancelled or fails.
    fn save_all_then(
        &mut self,
        mut editors: Vec<Entity<EditorView>>,
        window: &mut Window,
        cx: &mut Context<Self>,
        then: Then,
    ) {
        if editors.is_empty() {
            then(self, window, cx);
            return;
        }
        let editor = editors.remove(0);
        if let Some(index) = self.index_of(&editor) {
            self.activate(index, window, cx);
        }
        self.save_then(
            &editor,
            window,
            cx,
            Box::new(move |this, window, cx| this.save_all_then(editors, window, cx, then)),
        );
    }

    fn should_close(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.close_confirmed {
            return true;
        }
        let dirty: Vec<_> = self
            .items
            .iter()
            .map(|item| item.editor.clone())
            .filter(|editor| is_dirty(editor, cx))
            .collect();
        let close: Then = Box::new(|this, window, _| {
            this.close_confirmed = true;
            window.remove_window();
        });
        match dirty.as_slice() {
            [] => return true,
            [editor] => {
                let editor = editor.clone();
                self.confirm_discard(&editor, window, cx, close);
            }
            _ => {
                let names = dirty
                    .iter()
                    .map(|editor| file_name(editor.read(cx).path()).to_string())
                    .collect::<Vec<_>>()
                    .join("\n");
                let answer = window.prompt(
                    PromptLevel::Warning,
                    &format!(
                        "Do you want to save the changes to the following {} files?",
                        dirty.len()
                    ),
                    Some(&format!(
                        "{names}\n\nYour changes will be lost if you don't save them."
                    )),
                    &["Save All", "Don't Save", "Cancel"],
                    cx,
                );
                cx.spawn_in(window, async move |this, cx| {
                    let Ok(answer) = answer.await else {
                        return;
                    };
                    let _ = this.update_in(cx, |this, window, cx| match answer {
                        0 => this.save_all_then(dirty, window, cx, close),
                        1 => close(this, window, cx),
                        _ => {}
                    });
                })
                .detach();
            }
        }
        false
    }

    // --- Rendering -------------------------------------------------------

    fn render_title(&self, cx: &Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let title: SharedString = match self.active_editor() {
            Some(editor) => file_name(editor.read(cx).path()),
            None => "Vireo".into(),
        };
        TitleBar::new().child(
            h_flex()
                .text_size(px(12.0))
                .text_color(theme.muted_foreground)
                .child(title),
        )
    }

    fn render_empty(cx: &Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let rows = [("New File", "N"), ("Open File", "O")];
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .items_center()
            .justify_center()
            .bg(vireo_ui::color(cx.vireo_theme().colors.editor_background))
            .child(
                v_flex()
                    .gap_2()
                    .text_size(px(13.0))
                    .children(rows.into_iter().map(|(label, key)| {
                        h_flex()
                            .w(px(220.0))
                            .justify_between()
                            .child(div().text_color(theme.muted_foreground).child(label))
                            .child(
                                div()
                                    .text_color(theme.muted_foreground)
                                    .opacity(0.7)
                                    .child(shortcut_label(key)),
                            )
                    })),
            )
    }
}

impl Render for Workspace {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let title = self.render_title(cx);

        let body = match self.active_editor().cloned() {
            Some(editor) => {
                let tabs = tab_bar::render(self, cx);
                let status = status_bar::render(editor.read(cx).editor(), cx);
                v_flex()
                    .flex_1()
                    .min_h_0()
                    .child(tabs)
                    .child(div().flex_1().min_h_0().child(editor))
                    .child(status)
                    .into_any_element()
            }
            None => v_flex()
                .flex_1()
                .min_h_0()
                .child(Self::render_empty(cx))
                .child(status_bar::render_empty(cx))
                .into_any_element(),
        };

        let theme = cx.theme();
        v_flex()
            .key_context(KEY_CONTEXT)
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(Self::new_file))
            .on_action(cx.listener(Self::open))
            .on_action(cx.listener(Self::save))
            .on_action(cx.listener(Self::save_as))
            .on_action(cx.listener(Self::close_tab))
            .on_action(cx.listener(Self::next_tab))
            .on_action(cx.listener(Self::previous_tab))
            .size_full()
            .bg(theme.background)
            .text_color(theme.foreground)
            .child(title)
            .child(body)
    }
}

pub(crate) fn file_name(path: Option<&Path>) -> SharedString {
    path.and_then(Path::file_name).map_or_else(
        || UNTITLED.into(),
        |name| name.to_string_lossy().into_owned().into(),
    )
}

pub(crate) fn is_dirty(editor: &Entity<EditorView>, cx: &vireo_ui::gpui::App) -> bool {
    editor.read(cx).editor().is_dirty()
}

fn is_pristine(editor: &Entity<EditorView>, cx: &vireo_ui::gpui::App) -> bool {
    let view = editor.read(cx);
    view.path().is_none() && view.editor().buffer().is_empty() && !view.editor().is_dirty()
}

fn load(path: &Path) -> Result<Editor, String> {
    if !path.exists() {
        return Ok(Editor::new(Buffer::default()));
    }
    Editor::open(path).map_err(|err| err.to_string())
}

fn report(window: &mut Window, cx: &mut Context<Workspace>, message: &str, detail: &str) {
    let answer = window.prompt(PromptLevel::Critical, message, Some(detail), &["OK"], cx);
    cx.background_executor()
        .spawn(async move {
            let _ = answer.await;
        })
        .detach();
}
