use std::path::{Path, PathBuf};

use vireo_editor_core::{Buffer, Editor};
use vireo_editor_view::{EditorEvent, EditorView};
use vireo_ui::gpui::component::{ActiveTheme as _, TitleBar, h_flex, v_flex};
use vireo_ui::gpui::{
    AppContext as _, Context, Entity, Focusable as _, InteractiveElement as _, IntoElement,
    ParentElement as _, PathPromptOptions, PromptLevel, Render, SharedString, Styled as _,
    Subscription, Window, div, px,
};

use vireo_ui::gpui::prelude::FluentBuilder as _;

use crate::actions::{KEY_CONTEXT, NewFile, Open, Save, SaveAs};
use crate::status_bar;

const UNTITLED: &str = "Untitled";

/// Root view of a Vireo window: one editor between the title and status bars.
pub struct Workspace {
    editor: Entity<EditorView>,
    editor_events: Subscription,
    close_confirmed: bool,
}

impl Workspace {
    /// Creates the workspace editing `path`, or a new untitled file.
    ///
    /// A path that does not exist yet opens as an empty file saved there.
    pub fn new(path: Option<PathBuf>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let editor = match path {
            Some(path) => match load(&path) {
                Ok(editor) => Self::editor_view(editor, Some(path), window, cx),
                Err(message) => {
                    report(window, cx, "The file could not be opened.", &message);
                    Self::editor_view(Editor::new(Buffer::default()), None, window, cx)
                }
            },
            None => Self::editor_view(Editor::new(Buffer::default()), None, window, cx),
        };
        let subscription = Self::subscribe(&editor, window, cx);

        let workspace = cx.entity().downgrade();
        window.on_window_should_close(cx, move |window, cx| {
            workspace
                .update(cx, |this, cx| this.should_close(window, cx))
                .unwrap_or(true)
        });

        let this = Self {
            editor,
            editor_events: subscription,
            close_confirmed: false,
        };
        this.focus_editor(window, cx);
        this.sync_window_title(window, cx);
        this
    }

    fn editor_view(
        editor: Editor,
        path: Option<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<EditorView> {
        cx.new(|cx| {
            let mut view = EditorView::new(editor, window, cx);
            view.set_path(path);
            view
        })
    }

    fn subscribe(
        editor: &Entity<EditorView>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Subscription {
        cx.subscribe_in(editor, window, |this, _, event, window, cx| match event {
            EditorEvent::Changed | EditorEvent::Saved => {
                this.sync_window_title(window, cx);
                cx.notify();
            }
            EditorEvent::SelectionsChanged => cx.notify(),
        })
    }

    fn replace_editor(
        &mut self,
        editor: Editor,
        path: Option<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.editor = Self::editor_view(editor, path, window, cx);
        self.editor_events = Self::subscribe(&self.editor, window, cx);
        self.focus_editor(window, cx);
        self.sync_window_title(window, cx);
        cx.notify();
    }

    fn focus_editor(&self, window: &mut Window, cx: &mut Context<Self>) {
        let handle = self.editor.focus_handle(cx);
        window.focus(&handle, cx);
    }

    fn file_name(&self, cx: &Context<Self>) -> SharedString {
        self.editor
            .read(cx)
            .path()
            .and_then(Path::file_name)
            .map_or_else(
                || UNTITLED.into(),
                |name| name.to_string_lossy().into_owned().into(),
            )
    }

    fn is_dirty(&self, cx: &Context<Self>) -> bool {
        self.editor.read(cx).editor().is_dirty()
    }

    fn sync_window_title(&self, window: &mut Window, cx: &mut Context<Self>) {
        window.set_window_title(&format!("{} - Vireo", self.file_name(cx)));
        window.set_window_edited(self.is_dirty(cx));
    }

    fn new_file(&mut self, _: &NewFile, window: &mut Window, cx: &mut Context<Self>) {
        self.confirm_discard(window, cx, |this, window, cx| {
            this.replace_editor(Editor::new(Buffer::default()), None, window, cx);
        });
    }

    fn open(&mut self, _: &Open, window: &mut Window, cx: &mut Context<Self>) {
        self.confirm_discard(window, cx, |_, window, cx| {
            let paths = cx.prompt_for_paths(PathPromptOptions {
                files: true,
                directories: false,
                multiple: false,
                prompt: None,
            });
            cx.spawn_in(window, async move |this, cx| {
                let Ok(Ok(Some(paths))) = paths.await else {
                    return;
                };
                let Some(path) = paths.into_iter().next() else {
                    return;
                };
                let _ = this.update_in(cx, |this, window, cx| match load(&path) {
                    Ok(editor) => this.replace_editor(editor, Some(path), window, cx),
                    Err(message) => report(window, cx, "The file could not be opened.", &message),
                });
            })
            .detach();
        });
    }

    fn save(&mut self, _: &Save, window: &mut Window, cx: &mut Context<Self>) {
        self.save_then(window, cx, |_, _, _| {});
    }

    fn save_as(&mut self, _: &SaveAs, window: &mut Window, cx: &mut Context<Self>) {
        self.save_as_then(window, cx, |_, _, _| {});
    }

    // Runs `then` once the file is safely on disk; it is dropped if the user
    // cancels the save dialog or the write fails.
    fn save_then(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) {
        match self.editor.update(cx, EditorView::save) {
            None => self.save_as_then(window, cx, then),
            Some(Ok(())) => then(self, window, cx),
            Some(Err(err)) => report(window, cx, "The file could not be saved.", &err.to_string()),
        }
    }

    fn save_as_then(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) {
        let current = self.editor.read(cx).path().map(Path::to_path_buf);
        let directory = current
            .as_deref()
            .and_then(Path::parent)
            .map(Path::to_path_buf)
            .or_else(std::env::home_dir)
            .unwrap_or_default();
        let name = self.file_name(cx);
        let chosen = cx.prompt_for_new_path(&directory, Some(&name));
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(path))) = chosen.await else {
                return;
            };
            let _ = this.update_in(cx, |this, window, cx| {
                this.editor.update(cx, |view, _| view.set_path(Some(path)));
                this.save_then(window, cx, then);
                this.sync_window_title(window, cx);
            });
        })
        .detach();
    }

    // Asks to save unsaved changes before `then` replaces or closes the file.
    fn confirm_discard(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) {
        if !self.is_dirty(cx) {
            then(self, window, cx);
            return;
        }
        let message = format!(
            "Do you want to save the changes you made to {}?",
            self.file_name(cx)
        );
        let answer = window.prompt(
            PromptLevel::Warning,
            &message,
            Some("Your changes will be lost if you don't save them."),
            &["Save", "Don't Save", "Cancel"],
            cx,
        );
        cx.spawn_in(window, async move |this, cx| {
            let Ok(answer) = answer.await else {
                return;
            };
            let _ = this.update_in(cx, |this, window, cx| match answer {
                0 => this.save_then(window, cx, then),
                1 => then(this, window, cx),
                _ => {}
            });
        })
        .detach();
    }

    fn should_close(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.close_confirmed || !self.is_dirty(cx) {
            return true;
        }
        self.confirm_discard(window, cx, |this, window, _| {
            this.close_confirmed = true;
            window.remove_window();
        });
        false
    }
}

impl Render for Workspace {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let dirty = self.is_dirty(cx);
        let status_bar = status_bar::render(self.editor.read(cx).editor(), cx);

        v_flex()
            .key_context(KEY_CONTEXT)
            .on_action(cx.listener(Self::new_file))
            .on_action(cx.listener(Self::open))
            .on_action(cx.listener(Self::save))
            .on_action(cx.listener(Self::save_as))
            .size_full()
            .bg(theme.background)
            .text_color(theme.foreground)
            .child(
                TitleBar::new().child(
                    h_flex()
                        .gap_2()
                        .text_size(px(12.0))
                        .child(self.file_name(cx))
                        .when(dirty, |title| {
                            title.child(
                                div()
                                    .size(px(7.0))
                                    .rounded_full()
                                    .bg(theme.muted_foreground),
                            )
                        }),
                ),
            )
            .child(div().flex_1().min_h_0().child(self.editor.clone()))
            .child(status_bar)
    }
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
