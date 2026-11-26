//! References to files, in the window: choosing the file for a todo, a note or an idea, opening
//! one where it points, the chips under a note, and keeping a todo or an idea about the line of
//! the cursor.
//!
//! How a reference finds its file again, and its line, is in `crate::scratchpad`; here is what
//! needs the window: the picker, the editors, the folders that are open.

use std::path::{Path, PathBuf};
use std::time::Duration;

use vireo_editor_core::Edit;
use vireo_editor_view::EditorView;
use vireo_scratchpad::{FileRef, Found, RenameLog, SCHEME, Scope, find_links};
use vireo_ui::form::ButtonKind;
use vireo_ui::gpui::assets::IconName;
use vireo_ui::gpui::component::{ActiveTheme as _, Icon, Sizable as _, WindowExt as _, h_flex};
use vireo_ui::gpui::{
    AnyElement, App, AppContext as _, ClipboardItem, Context, Entity, Focusable as _,
    IntoElement as _, ParentElement as _, Styled as _, WeakEntity, Window, div,
};
use vireo_ui::menu::{Menu, MenuItem};
use vireo_ui::toast::Toast;
use vireo_ui::zoom::zoomed;

use super::Workspace;
use crate::go_to::query::Jump;
use crate::quick_input::QuickInputOptions;
use crate::scratchpad::{
    CHIP_HEIGHT, Folders, OpenRoot, RefTarget, Resolved, asks_for_file, capture, chip, line_of,
    locate,
};

/// The most a note may hold for its references to be listed under it.
const MAX_SCAN: usize = 256 * 1024;
/// The most of a file that is read to find the text of a line.
const MAX_READ: u64 = 4 * 1024 * 1024;
/// How long a file that is being fetched is waited for, to go to its line, as it arrives.
const ARRIVAL: (u32, Duration) = (50, Duration::from_millis(100));

impl Workspace {
    /// The folders that are open, as references name them.
    pub(super) fn open_roots(&self) -> Vec<OpenRoot> {
        self.projects
            .iter()
            .map(|project| OpenRoot::new(project.root.clone()))
            .collect()
    }

    /// Tells the tracker which folders are open.
    pub(super) fn sync_ref_roots(&self, cx: &mut Context<Self>) {
        let roots = self.open_roots();
        self.scratch
            .tracker
            .update(cx, |tracker, cx| tracker.set_roots(roots, cx));
    }

    /// The folder of the project a note or idea at `path` belongs to: none for the user's own.
    fn note_home(&self, path: &Path, cx: &App) -> Option<PathBuf> {
        let library = self.scratch.library.read(cx);
        let store = library.store();
        let project = store.dir(Scope::Project)?;
        path.starts_with(project)
            .then(|| store.project_root().map(Path::to_path_buf))
            .flatten()
    }

    /// The folder the item that `target` is for keeps its references inside of.
    fn target_home(&self, target: &RefTarget, cx: &App) -> Option<PathBuf> {
        match target {
            RefTarget::Todo { view, .. } => view
                .upgrade()
                .and_then(|view| view.read(cx).home().map(Path::to_path_buf)),
            RefTarget::Note { editor, .. } => {
                let editor = editor.upgrade()?;
                let path = editor.read(cx).path()?.to_path_buf();
                self.note_home(&path, cx)
            }
        }
    }

    // --- Choosing a file ------------------------------------------------------

    /// Asks for the file to point at, from the files of the folders that are open, and gives
    /// the reference to `target`.
    pub(super) fn pick_reference(
        &mut self,
        target: RefTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.projects.is_empty() {
            window.push_notification(
                Toast::info(
                    "Open a folder first: a reference points at a file of a folder you work in.",
                )
                .title("There are no files to point at"),
                cx,
            );
            return;
        }
        self.sync_ref_roots(cx);
        self.pick_file_for(target, window, cx);
    }

    /// A file was chosen in the picker for `target`, at `jump` when the query said a line.
    pub(super) fn reference_chosen(
        &mut self,
        target: RefTarget,
        path: &Path,
        jump: Option<Jump>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let line = jump.and_then(|jump| u32::try_from(jump.line + 1).ok());
        let text = jump.and_then(|jump| self.line_of_file(path, jump.line, cx));
        let home = self.target_home(&target, cx);
        let (open, renames) = (self.open_roots(), RenameLog::default());
        let folders = Folders {
            open: &open,
            home: home.as_deref(),
            renames: &renames,
        };
        let reference = capture(path, line, text.as_deref(), &folders);
        Self::deliver_reference(target, reference, window, cx);
    }

    /// The text of the line `row` (from 0) of the file at `path`: from its editor when it is
    /// open, else from the disk when the file is a small one on this computer.
    fn line_of_file(&self, path: &Path, row: usize, cx: &Context<Self>) -> Option<String> {
        if let Some(editor) = self.open_editor(path, cx) {
            let view = editor.read(cx);
            let buffer = view.editor().buffer();
            return (row < buffer.line_count()).then(|| buffer.line(row).to_string());
        }
        if vireo_remote::is_remote_path(path) || std::fs::metadata(path).ok()?.len() > MAX_READ {
            return None;
        }
        line_of(&std::fs::read_to_string(path).ok()?, row)
    }

    /// Gives the reference chosen to the one it is for.
    fn deliver_reference(
        target: RefTarget,
        reference: FileRef,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match target {
            RefTarget::Todo { view, pick } => {
                if let Some(view) = view.upgrade() {
                    view.update(cx, |view, cx| {
                        view.set_reference(pick, reference, window, cx);
                    });
                }
            }
            RefTarget::Note {
                editor,
                replace,
                expect,
            } => {
                let Some(editor) = editor.upgrade() else {
                    return;
                };
                let text = reference.markdown();
                let done = editor.update(cx, |view, cx| {
                    // The note may have changed while the picker was open.
                    let unchanged = view
                        .editor()
                        .buffer()
                        .rope()
                        .get_byte_slice(replace.clone())
                        .is_some_and(|here| here == expect.as_str());
                    unchanged
                        && view.apply_edits(
                            vec![Edit {
                                range: replace,
                                text,
                            }],
                            window,
                            cx,
                        )
                });
                if !done {
                    window.push_notification(
                        Toast::warning("The note changed while the file was being chosen.")
                            .title("The reference was not added"),
                        cx,
                    );
                }
                let focus = editor.focus_handle(cx);
                window.focus(&focus, cx);
            }
        }
    }

    // --- Opening ----------------------------------------------------------------

    /// Goes where `reference` points, which an item of the project in `home` holds: the file at
    /// its line, found again by the text of the line when the lines moved. A file that is gone
    /// asks for another, which `relink` takes; a folder that is not open is opened.
    pub(super) fn open_file_ref(
        &mut self,
        reference: &FileRef,
        home: Option<&Path>,
        relink: RefTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.sync_ref_roots(cx);
        let resolved = self.scratch.tracker.read(cx).resolve(reference, home);
        match resolved {
            Resolved::Found { path, .. } => {
                self.open_path(path.clone(), window, cx);
                self.settle_on(path, reference.clone(), window, cx);
            }
            Resolved::Missing { .. } => {
                window.push_notification(
                    Toast::warning(reference.path.clone())
                        .title("That file is not there. Choose where it is."),
                    cx,
                );
                self.pick_reference(relink, window, cx);
            }
            Resolved::Closed { root } => self.open_root_of(&root, window, cx),
            Resolved::Invalid => window.push_notification(
                Toast::warning("The reference leads outside the folder it belongs to.")
                    .title("It was not opened"),
                cx,
            ),
        }
    }

    /// Opens the folder a reference names, which is not open in this window.
    fn open_root_of(&mut self, root: &str, window: &mut Window, cx: &mut Context<Self>) {
        let path = PathBuf::from(root);
        if vireo_remote::is_remote_path(&path) {
            window.push_notification(
                Toast::info("Connect to its host to use the reference.")
                    .title("That folder is on another computer"),
                cx,
            );
        } else if path.is_dir() {
            self.open_chosen_folder(&path, window, cx);
        } else {
            window.push_notification(
                Toast::warning(root.to_owned()).title("That folder is not on this computer"),
                cx,
            );
        }
    }

    /// Goes to the place of `reference` in the file at `path` once its editor is there, which
    /// is at once for a file on this computer and a moment later for one that is fetched.
    fn settle_on(
        &mut self,
        path: PathBuf,
        reference: FileRef,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.try_settle(&path, &reference, window, cx) {
            return;
        }
        cx.spawn_in(window, async move |this, cx| {
            for _ in 0..ARRIVAL.0 {
                cx.background_executor().timer(ARRIVAL.1).await;
                let arrived = this
                    .update_in(cx, |this, window, cx| {
                        this.try_settle(&path, &reference, window, cx)
                    })
                    .unwrap_or(true);
                if arrived {
                    return;
                }
            }
        })
        .detach();
    }

    /// Goes to the line of `reference` in the editor of `path`, when it is open, and says so
    /// when the line is not where the reference said.
    fn try_settle(
        &mut self,
        path: &Path,
        reference: &FileRef,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(editor) = self.open_editor(path, cx) else {
            return false;
        };
        let place = {
            let view = editor.read(cx);
            let buffer = view.editor().buffer();
            locate(reference, buffer.line_count(), |row| {
                buffer.line(row).to_string()
            })
        };
        Self::jump_in(
            &editor,
            Jump {
                line: place.line(),
                column: 0,
            },
            window,
            cx,
        );
        if let Some(note) = place.note(reference.line) {
            window.push_notification(Toast::info(note).fading(), cx);
        }
        true
    }

    // --- Notes and ideas --------------------------------------------------------

    /// Whether an `@` just typed in `editor` asks for a file, as it does in a note or an idea
    /// of the scratchpad after a space: the picker opens, and the `@` is the place the
    /// reference takes when it is chosen. `offset` is just after the `@`.
    pub(super) fn scratch_at_typed(
        &mut self,
        editor: &Entity<EditorView>,
        offset: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let view = editor.read(cx);
        if !view.path().is_some_and(Self::is_scratch_note) {
            return false;
        }
        let Some(at) = offset.checked_sub(1) else {
            return false;
        };
        let (is_at, before) = {
            let buffer = view.editor().buffer();
            let rope = buffer.rope();
            let is_at = rope
                .get_byte_slice(at..offset)
                .is_some_and(|text| text == "@");
            let before = rope
                .try_byte_to_char(at)
                .ok()
                .and_then(|char_at| char_at.checked_sub(1))
                .and_then(|previous| rope.get_char(previous));
            (is_at, before)
        };
        if !is_at || !asks_for_file(before) {
            return false;
        }
        let target = RefTarget::Note {
            editor: editor.downgrade(),
            replace: at..offset,
            expect: "@".to_owned(),
        };
        self.pick_reference(target, window, cx);
        true
    }

    /// Asks for a file and puts the reference after the cursor of `editor`.
    pub(super) fn reference_at_cursor(
        &mut self,
        editor: &Entity<EditorView>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let end = editor.read(cx).editor().selections().newest().range().end;
        let target = RefTarget::Note {
            editor: editor.downgrade(),
            replace: end..end,
            expect: String::new(),
        };
        self.pick_reference(target, window, cx);
    }

    /// The references a note holds, in the order they are written.
    fn note_references(editor: &Entity<EditorView>, cx: &App) -> Vec<Found> {
        let view = editor.read(cx);
        let buffer = view.editor().buffer();
        if buffer.len() > MAX_SCAN {
            return Vec::new();
        }
        find_links(&buffer.rope().to_string())
    }

    /// The button of the bar above a note or an idea that asks for a file to point at.
    pub(crate) fn reference_button(
        editor: &Entity<EditorView>,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let path = editor.read(cx).path()?;
        if !Self::is_scratch_note(path) {
            return None;
        }
        let editor = editor.downgrade();
        Some(
            crate::breadcrumbs::trailing_button(
                ("note-reference", editor.entity_id().as_u64()),
                "Reference",
                IconName::AtSign,
                None,
            )
            .on_click(cx.listener(move |this, _, window, cx| {
                if let Some(editor) = editor.upgrade() {
                    this.reference_at_cursor(&editor, window, cx);
                }
            }))
            .into_any_element(),
        )
    }

    /// The chips of the references a note or an idea holds, in a bar under its path.
    pub(crate) fn note_references_bar(
        &self,
        editor: &Entity<EditorView>,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let path = editor.read(cx).path()?.to_path_buf();
        if !Self::is_scratch_note(&path) {
            return None;
        }
        let found = Self::note_references(editor, cx);
        if found.is_empty() {
            return None;
        }
        let home = self.note_home(&path, cx);
        let theme = cx.theme().clone();
        let chips: Vec<AnyElement> = found
            .into_iter()
            .enumerate()
            .map(|(index, one)| {
                let state = self.scratch.tracker.update(cx, |tracker, cx| {
                    tracker.state(&one.reference, home.as_deref(), cx)
                });
                let (open, menu) = (one.clone(), one.clone());
                let (editor_open, editor_menu) = (editor.downgrade(), editor.downgrade());
                let (home_open, workspace) = (home.clone(), cx.entity().downgrade());
                chip(("note-ref", index), &one.reference, state)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.open_note_reference(
                            &editor_open,
                            &open,
                            home_open.as_deref(),
                            window,
                            cx,
                        );
                    }))
                    .menu(move |_, cx| {
                        workspace
                            .update(cx, |this, cx| {
                                this.note_reference_menu(&editor_menu, &menu, cx)
                            })
                            .unwrap_or_default()
                    })
                    .into_any_element()
            })
            .collect();
        Some(
            h_flex()
                .flex_none()
                .flex_wrap()
                .items_center()
                .gap_1()
                .px(zoomed(12.0))
                .py(zoomed(5.0))
                .min_h(zoomed(CHIP_HEIGHT + 10.0))
                .border_b_1()
                .border_color(theme.border)
                .child(
                    div()
                        .flex_none()
                        .mr_0p5()
                        .text_color(theme.muted_foreground)
                        .child(Icon::new(IconName::AtSign).small()),
                )
                .children(chips)
                .into_any_element(),
        )
    }

    /// Opens the reference `found` of a note, which asks for another file in its place when
    /// the one it names is gone.
    fn open_note_reference(
        &mut self,
        editor: &WeakEntity<EditorView>,
        found: &Found,
        home: Option<&Path>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let relink = Self::relink_of(editor, found, cx);
        self.open_file_ref(&found.reference, home, relink, window, cx);
    }

    /// What replaces the link `found` of a note when another file is chosen for it.
    fn relink_of(editor: &WeakEntity<EditorView>, found: &Found, cx: &App) -> RefTarget {
        let expect = editor
            .upgrade()
            .and_then(|editor| {
                editor
                    .read(cx)
                    .editor()
                    .buffer()
                    .rope()
                    .get_byte_slice(found.range.clone())
                    .map(|text| text.to_string())
            })
            .unwrap_or_default();
        RefTarget::Note {
            editor: editor.clone(),
            replace: found.range.clone(),
            expect,
        }
    }

    /// The menu of the chip of a reference of a note.
    fn note_reference_menu(
        &mut self,
        editor: &WeakEntity<EditorView>,
        found: &Found,
        cx: &mut Context<Self>,
    ) -> Menu {
        let this = cx.entity().downgrade();
        let (path, home) = (found.reference.path.clone(), self.note_home_of(editor, cx));
        let (open, relink, unlink) = (
            (editor.clone(), found.clone(), home),
            (editor.clone(), found.clone()),
            (editor.clone(), found.clone()),
        );
        Menu::new()
            .item(MenuItem::new("Open").icon(IconName::ExternalLink).on_view(
                &this,
                move |this, window, cx| {
                    this.open_note_reference(&open.0, &open.1, open.2.as_deref(), window, cx);
                },
            ))
            .item(
                MenuItem::new("Choose Another File\u{2026}")
                    .icon(IconName::Link)
                    .on_view(&this, move |this, window, cx| {
                        let target = Self::relink_of(&relink.0, &relink.1, cx);
                        this.pick_reference(target, window, cx);
                    }),
            )
            .item(
                MenuItem::new("Copy Path")
                    .icon(IconName::Copy)
                    .on_click(move |_, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(path.clone()));
                    }),
            )
            .separator()
            .item(
                MenuItem::new("Remove the Reference")
                    .icon(IconName::Unlink)
                    .danger()
                    .on_view(&this, move |_, window, cx| {
                        Self::unlink_in_note(&unlink.0, &unlink.1, window, cx);
                    }),
            )
    }

    fn note_home_of(&self, editor: &WeakEntity<EditorView>, cx: &App) -> Option<PathBuf> {
        let editor = editor.upgrade()?;
        let path = editor.read(cx).path()?.to_path_buf();
        self.note_home(&path, cx)
    }

    /// Takes the link out of the note and leaves the words of it, which still say where it
    /// pointed.
    fn unlink_in_note(
        editor: &WeakEntity<EditorView>,
        found: &Found,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(editor) = editor.upgrade() else {
            return;
        };
        let label = found.reference.label();
        let range = found.range.clone();
        editor.update(cx, |view, cx| {
            let unchanged = view
                .editor()
                .buffer()
                .rope()
                .get_byte_slice(range.clone())
                .is_some_and(|here| here.to_string().contains(SCHEME));
            if unchanged {
                view.apply_edits(vec![Edit { range, text: label }], window, cx);
            }
        });
    }

    // --- Keeping a todo or an idea about a line ---------------------------------

    /// Asks what to keep about the line of the cursor of `editor`, and keeps it in the
    /// scratchpad with a reference to the line: a todo in the list called Inbox, or an idea.
    pub(super) fn add_scratch_here(
        &mut self,
        editor: &Entity<EditorView>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(path) = editor.read(cx).path().map(Path::to_path_buf) else {
            window.push_notification(
                Toast::info("Save the file first, so that there is a file to point at.")
                    .title("This text is not in a file"),
                cx,
            );
            return;
        };
        let (line, text) = {
            let view = editor.read(cx);
            let head = view.editor().selections().newest().head;
            let buffer = view.editor().buffer();
            let row = buffer.offset_to_point(head).row;
            (
                u32::try_from(row + 1).unwrap_or(u32::MAX),
                buffer.line(row).to_string(),
            )
        };
        self.sync_scratch_project(cx);
        self.sync_ref_roots(cx);
        let project = self
            .scratch
            .library
            .read(cx)
            .store()
            .project_root()
            .map(Path::to_path_buf);
        let in_project = project
            .as_deref()
            .is_some_and(|root| path.starts_with(root));
        let scope = if in_project {
            Scope::Project
        } else {
            Scope::Global
        };
        let home = if in_project { project } else { None };
        let (open, renames) = (self.open_roots(), RenameLog::default());
        let folders = Folders {
            open: &open,
            home: home.as_deref(),
            renames: &renames,
        };
        let reference = capture(&path, Some(line), Some(&text), &folders);
        let options = QuickInputOptions {
            title: Some(format!("Keep something about {}", reference.label()).into()),
            plain: true,
            placeholder: "What should it say?".into(),
            free_text: Some("Add it as a Todo".into()),
            remember: Some(false),
            remember_label: Some("Save it as an idea instead".into()),
            ..QuickInputOptions::default()
        };
        self.show_quick_input(
            options,
            window,
            cx,
            move |this, text, _, as_idea, window, cx| {
                this.keep_about_place(scope, reference, &text, as_idea, window, cx);
            },
        );
    }

    /// Keeps `text` about the place `reference` names, as an idea or as a todo of the Inbox.
    fn keep_about_place(
        &mut self,
        scope: Scope,
        reference: FileRef,
        text: &str,
        as_idea: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let text = text.trim().to_owned();
        if text.is_empty() {
            return;
        }
        let store = self.scratch.library.read(cx).store().clone();
        cx.spawn_in(window, async move |this, cx| {
            let kept = cx
                .background_spawn(async move {
                    if as_idea {
                        let body = format!("{text}\n\n{}", reference.markdown());
                        return store.capture_idea(scope, &body).map(|item| (item, None));
                    }
                    let inbox = store.inbox(scope)?;
                    Ok((inbox, Some((text, reference, store))))
                })
                .await;
            let _ = this.update_in(cx, |this, window, cx| match kept {
                Ok((item, None)) => {
                    this.scratch
                        .library
                        .update(cx, crate::scratchpad::Library::refresh);
                    window.push_notification(Toast::success(scope.label()).title("Idea saved"), cx);
                    drop(item);
                }
                Ok((inbox, Some((text, reference, store)))) => {
                    this.add_to_inbox(inbox, text, reference, store, window, cx);
                }
                Err(err) => window
                    .push_notification(Toast::error(err.to_string()).title("It was not kept"), cx),
            });
        })
        .detach();
    }

    /// Adds the todo to the Inbox: through its tab when the list is open, so that the tab does
    /// not write the list again without it, else to its file.
    fn add_to_inbox(
        &mut self,
        inbox: vireo_scratchpad::ItemRef,
        text: String,
        reference: FileRef,
        store: vireo_scratchpad::Store,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let said = {
            let (workspace, list) = (cx.entity().downgrade(), inbox.clone());
            move || {
                Toast::success(vireo_scratchpad::INBOX)
                    .title("Todo added")
                    .fading()
                    .action("Open", ButtonKind::Secondary, {
                        let (workspace, list) = (workspace.clone(), list.clone());
                        move |window, cx| {
                            let _ = workspace.update(cx, |this, cx| {
                                this.open_scratch(list.clone(), false, window, cx);
                            });
                        }
                    })
            }
        };
        if let Some(view) = self.scratch_todo_view(&inbox) {
            view.update(cx, |view, cx| view.add_todo(&text, Some(reference), cx));
            window.push_notification(said(), cx);
            return;
        }
        cx.spawn_in(window, async move |this, cx| {
            let wrote = cx
                .background_spawn(async move { store.add_todo(&inbox, &text, Some(reference)) })
                .await;
            let _ = this.update_in(cx, |this, window, cx| match wrote {
                Ok(()) => {
                    this.scratch
                        .library
                        .update(cx, crate::scratchpad::Library::refresh);
                    window.push_notification(said(), cx);
                }
                Err(err) => window.push_notification(
                    Toast::error(err.to_string()).title("The todo was not added"),
                    cx,
                ),
            });
        })
        .detach();
    }

    /// Keeps a todo or an idea about the line of the cursor in the editor in front.
    pub(super) fn add_scratch_here_command(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.active_editor().cloned() {
            Some(editor) => self.add_scratch_here(&editor, window, cx),
            None => window.push_notification(
                Toast::info("Open a file and put the cursor on the line first."),
                cx,
            ),
        }
    }
}
