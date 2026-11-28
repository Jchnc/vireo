//! The Stashes section of the Source Control panel: a collapsible list of the stashes, each of
//! which opens into the files it changed, and a field to stash the current changes that shows
//! only when asked for.
//!
//! The panel only lists and asks: [`StashRequest`]s go to the workspace, which runs them in the
//! background and reports how they ended.

use std::collections::{HashMap, HashSet};

use vireo_git::{Change, Stash, StashKind};
use vireo_ui::form::{FieldSize, IconButton, TextField};
use vireo_ui::gpui::assets::IconName;
use vireo_ui::gpui::component::ActiveTheme as _;
use vireo_ui::gpui::component::input::{InputEvent, InputState};
use vireo_ui::gpui::prelude::FluentBuilder as _;
use vireo_ui::gpui::{
    AnyElement, AppContext as _, Context, Entity, Focusable as _, InteractiveElement as _,
    IntoElement, KeyDownEvent, ParentElement as _, SharedString, StatefulInteractiveElement as _,
    Styled as _, Subscription, Task, Window, div,
};
use vireo_ui::list::{Disclosure, Guides, ListRow};
use vireo_ui::loading::Loading;
use vireo_ui::menu::{ContextMenuExt as _, DropdownMenuExt as _, Menu, MenuItem};
use vireo_ui::sidebar::{self, EmptyNote, SectionHeader};

use super::picked::Pick;
use super::{Row, ScmEvent, ScmPanel, letter_and_color, row_button, status_glyph};
use crate::file_icons;
use crate::tree_guides::INDENT;

/// What the panel asks the workspace to do with the stashes.
#[derive(Clone)]
pub(crate) enum StashRequest {
    /// Stash the changes `kind` takes, with an optional message.
    Push {
        message: Option<String>,
        kind: StashKind,
    },
    /// Put the stash's changes back, keeping it.
    Apply(Stash),
    /// Put the stash's changes back and drop it.
    Pop(Stash),
    /// Delete the stash, after asking.
    Drop(Stash),
    /// Make a branch from the stash, after asking its name.
    Branch(Stash),
    /// Compare one of the stash's files with the commit it was made on.
    OpenFile { stash: Stash, change: Change },
}

/// The files of one stash, as far as they are known.
pub(super) enum StashFiles {
    Loading,
    Ready(Vec<Change>),
    Failed(String),
}

/// A line of the Stashes section.
#[derive(Clone)]
pub(super) enum StashRow {
    Header,
    /// The field to stash the current changes.
    Compose,
    Item(usize),
    File(usize, usize),
    /// Muted text: nothing to list, or why.
    Note(SharedString),
    /// The files of a stash, which are being read.
    Reading,
}

/// What the panel keeps about stashes.
pub(super) struct Stashes {
    pub list: Vec<Stash>,
    pub open: bool,
    /// Whether the field to stash the current changes is showing.
    composing: bool,
    message: Entity<InputState>,
    /// Stashes opened into their files, by id.
    expanded: HashSet<String>,
    pub(super) files: HashMap<String, StashFiles>,
    loads: HashMap<String, Task<()>>,
    _events: Subscription,
}

impl Stashes {
    pub(super) fn new(window: &mut Window, cx: &mut Context<ScmPanel>) -> Self {
        let message =
            cx.new(|cx| InputState::new(window, cx).placeholder("Stash message (optional)"));
        let events = cx.subscribe_in(
            &message,
            window,
            |this, _, event: &InputEvent, window, cx| {
                if matches!(event, InputEvent::PressEnter { .. }) {
                    this.push_stash(StashKind::Tracked, window, cx);
                }
            },
        );
        Self {
            list: Vec::new(),
            open: false,
            composing: false,
            message,
            expanded: HashSet::new(),
            files: HashMap::new(),
            loads: HashMap::new(),
            _events: events,
        }
    }

    /// The rows of the section, which is always the last one.
    pub(super) fn rows(&self) -> Vec<Row> {
        stash_rows(
            self.open,
            self.composing,
            &self.list,
            &self.expanded,
            &self.files,
        )
    }

    /// Takes the stashes just read, forgetting what was loaded for the ones that are gone.
    pub(super) fn set(&mut self, list: Vec<Stash>) {
        let alive: HashSet<&str> = list.iter().map(|stash| stash.id.as_str()).collect();
        self.expanded.retain(|id| alive.contains(id.as_str()));
        self.files.retain(|id, _| alive.contains(id.as_str()));
        self.loads.retain(|id, _| alive.contains(id.as_str()));
        self.list = list;
    }
}

/// The rows of the section: its header, and when it is open the field if it is asked for, then
/// each stash with its files when opened.
fn stash_rows(
    open: bool,
    composing: bool,
    list: &[Stash],
    expanded: &HashSet<String>,
    files: &HashMap<String, StashFiles>,
) -> Vec<Row> {
    let mut rows = vec![Row::Stash(StashRow::Header)];
    if !open {
        return rows;
    }
    if composing {
        rows.push(Row::Stash(StashRow::Compose));
    }
    if list.is_empty() {
        rows.push(note("No stashes."));
    }
    for (index, stash) in list.iter().enumerate() {
        rows.push(Row::Stash(StashRow::Item(index)));
        if !expanded.contains(&stash.id) {
            continue;
        }
        match files.get(&stash.id) {
            Some(StashFiles::Ready(found)) if found.is_empty() => {
                rows.push(note("The stash has no changes."));
            }
            Some(StashFiles::Ready(found)) => {
                rows.extend((0..found.len()).map(|file| Row::Stash(StashRow::File(index, file))));
            }
            Some(StashFiles::Failed(error)) => rows.push(note(error.clone())),
            Some(StashFiles::Loading) | None => rows.push(Row::Stash(StashRow::Reading)),
        }
    }
    rows
}

fn note(text: impl Into<SharedString>) -> Row {
    Row::Stash(StashRow::Note(text.into()))
}

impl ScmPanel {
    pub(super) fn render_stash_row(
        &self,
        index: usize,
        row: &StashRow,
        guides: Option<Guides>,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        Some(match row {
            StashRow::Header => self.render_stashes_header(index, cx),
            StashRow::Compose => self.render_stash_compose(index, guides, cx),
            StashRow::Item(at) => self.render_stash(index, self.stashes.list.get(*at)?, guides, cx),
            StashRow::File(at, file) => {
                let stash = self.stashes.list.get(*at)?;
                let Some(StashFiles::Ready(files)) = self.stashes.files.get(&stash.id) else {
                    return None;
                };
                self.render_stash_file(index, stash, files.get(*file)?, guides, cx)
            }
            StashRow::Note(text) => EmptyNote::new(text.clone()).into_any_element(),
            StashRow::Reading => ListRow::new(("scm-stash-reading", index))
                .w_full()
                .indent(INDENT * 2.0)
                .when_some(guides, ListRow::guides)
                .passive()
                .label(Loading::new("Reading the stash"))
                .into_any_element(),
        })
    }

    fn render_stashes_header(&self, index: usize, cx: &mut Context<Self>) -> AnyElement {
        SectionHeader::new(("scm-stashes", index), "Stashes")
            .open(self.stashes.open)
            .count(self.stashes.list.len())
            .actions([
                row_button("stash-changes", IconName::Archive, "Stash Changes…")
                    .on_click(cx.listener(|this, _, window, cx| this.begin_stash(window, cx))),
            ])
            .on_toggle(cx.listener(|this, _, _, cx| {
                this.stashes.open = !this.stashes.open;
                this.rebuild_rows();
                cx.notify();
            }))
            .into_any_element()
    }

    /// The field that names a stash, with the button that makes it and the variants in its menu.
    fn render_stash_compose(
        &self,
        index: usize,
        guides: Option<Guides>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let panel = cx.entity().downgrade();
        let button = div()
            .id("scm-stash-menu")
            .child(
                IconButton::new("scm-stash-button", IconName::Archive)
                    .inside(FieldSize::Small)
                    .tooltip("Stash Changes…"),
            )
            .dropdown_menu(move |_, _| {
                let item = |label: &'static str, icon, kind| {
                    MenuItem::new(label)
                        .icon(icon)
                        .on_view(&panel, move |this, window, cx| {
                            this.push_stash(kind, window, cx);
                        })
                };
                Menu::new()
                    .item(item("Stash", IconName::Archive, StashKind::Tracked))
                    .item(item(
                        "Stash, Including Untracked",
                        IconName::FilePlus,
                        StashKind::IncludeUntracked,
                    ))
                    .item(item(
                        "Stash, Keeping the Index",
                        IconName::Layers,
                        StashKind::KeepIndex,
                    ))
                    .item(item(
                        "Stash Staged Changes Only",
                        IconName::Check,
                        StashKind::StagedOnly,
                    ))
            });
        ListRow::new(("scm-stash-compose", index))
            .w_full()
            .indent(INDENT)
            .when_some(guides, ListRow::guides)
            .passive()
            .field(TextField::new("scm-stash-message", &self.stashes.message).trailing(button))
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                if event.keystroke.key == "escape" {
                    this.end_stash(cx);
                }
            }))
            .into_any_element()
    }

    fn render_stash(
        &self,
        index: usize,
        stash: &Stash,
        guides: Option<Guides>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let expanded = self.stashes.expanded.contains(&stash.id);
        let label = if stash.message.trim().is_empty() {
            stash.name()
        } else {
            stash.message.clone()
        };
        let mut detail: Vec<String> = stash.branch.clone().into_iter().collect();
        detail.push(stash.date.clone());
        let (apply, pop, drop, branch) =
            (stash.clone(), stash.clone(), stash.clone(), stash.clone());
        let toggled = stash.clone();
        let pick = Pick::Stash(stash.id.clone());
        let menu = (cx.entity().downgrade(), stash.clone());
        ListRow::new(("scm-stash", index))
            .w_full()
            .disclosure(if expanded {
                Disclosure::Expanded
            } else {
                Disclosure::Collapsed
            })
            .indent(INDENT)
            .when_some(guides, ListRow::guides)
            .selected(self.is_picked(index))
            .icon(IconName::Archive)
            .label(label)
            .when(!sidebar::is_narrow(cx), |row| {
                row.detail(detail.join(" · "))
            })
            .actions([
                row_button("stash-apply", IconName::ArchiveRestore, "Apply Stash").on_click(
                    cx.listener(move |_, _, _, cx| {
                        cx.emit(ScmEvent::Stash(StashRequest::Apply(apply.clone())));
                    }),
                ),
                row_button(
                    "stash-pop",
                    IconName::PackageOpen,
                    "Pop Stash (Apply and Drop)",
                )
                .on_click(cx.listener(move |_, _, _, cx| {
                    cx.emit(ScmEvent::Stash(StashRequest::Pop(pop.clone())));
                })),
                row_button(
                    "stash-branch",
                    IconName::GitBranchPlus,
                    "Create Branch from Stash…",
                )
                .on_click(cx.listener(move |_, _, _, cx| {
                    cx.emit(ScmEvent::Stash(StashRequest::Branch(branch.clone())));
                })),
                row_button("stash-drop", IconName::Trash, "Drop Stash…").on_click(cx.listener(
                    move |_, _, _, cx| {
                        cx.emit(ScmEvent::Stash(StashRequest::Drop(drop.clone())));
                    },
                )),
            ])
            .on_click(cx.listener(move |this, _, _, cx| {
                this.pick(pick.clone(), cx);
                this.toggle_stash(&toggled, cx);
            }))
            .context_menu(move |_, _| stash_menu(&menu.0, &menu.1))
            .into_any_element()
    }

    fn render_stash_file(
        &self,
        index: usize,
        stash: &Stash,
        change: &Change,
        guides: Option<Guides>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme().clone();
        let (letter, color) = letter_and_color(&change.kind, &theme);
        let (name, dir) = self.file_name_and_dir(change);
        let pick = Pick::StashFile(stash.id.clone(), change.path.clone());
        let request = StashRequest::OpenFile {
            stash: stash.clone(),
            change: change.clone(),
        };
        ListRow::new(("scm-stash-file", index))
            .w_full()
            .indent(INDENT * 2.0)
            .when_some(guides, ListRow::guides)
            .selected(self.is_picked(index))
            .file_icon(file_icons::of_name(&name, IconName::FileText, cx))
            .label(div().child(name))
            .when(!dir.is_empty() && !sidebar::is_narrow(cx), |row| {
                row.detail(dir)
            })
            .trailing(status_glyph(letter, color))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.pick(pick.clone(), cx);
                cx.emit(ScmEvent::Stash(request.clone()));
            }))
            .into_any_element()
    }

    /// Shows the field that names a stash, under the opened section, and puts the cursor in it.
    fn begin_stash(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.stashes.open = true;
        self.stashes.composing = true;
        self.rebuild_rows();
        window.focus(&self.stashes.message.focus_handle(cx), cx);
        cx.notify();
    }

    /// Hides the field that names a stash, keeping what was typed for the next time.
    fn end_stash(&mut self, cx: &mut Context<Self>) {
        self.stashes.composing = false;
        self.rebuild_rows();
        cx.notify();
    }

    /// Hands the workspace what the field holds, as a new stash, and puts the field away.
    pub(super) fn push_stash(
        &mut self,
        kind: StashKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let text = self.stashes.message.read(cx).value().trim().to_owned();
        self.stashes
            .message
            .update(cx, |state, cx| state.set_value("", window, cx));
        self.end_stash(cx);
        cx.emit(ScmEvent::Stash(StashRequest::Push {
            message: (!text.is_empty()).then_some(text),
            kind,
        }));
    }

    /// Opens a stash into the files it changed, or closes it again.
    pub(super) fn toggle_stash(&mut self, stash: &Stash, cx: &mut Context<Self>) {
        if !self.stashes.expanded.remove(&stash.id) {
            self.stashes.expanded.insert(stash.id.clone());
            if !self.stashes.files.contains_key(&stash.id) {
                self.load_stash_files(stash.id.clone(), cx);
            }
        }
        self.rebuild_rows();
        cx.notify();
    }

    /// Reads the files of a stash in the background.
    fn load_stash_files(&mut self, id: String, cx: &mut Context<Self>) {
        let Some(root) = self.root.clone() else {
            return;
        };
        self.stashes.files.insert(id.clone(), StashFiles::Loading);
        let key = id.clone();
        let stored = id.clone();
        let task = cx.spawn(async move |this, cx| {
            let read = cx
                .background_spawn(async move {
                    super::open(&root).and_then(|repo| repo.stash_files(&id))
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                let files = match read {
                    Ok(files) => StashFiles::Ready(files),
                    Err(err) => StashFiles::Failed(err.detail()),
                };
                this.stashes.files.insert(key.clone(), files);
                this.rebuild_rows();
                cx.notify();
            });
        });
        self.stashes.loads.insert(stored, task);
    }
}

/// The right-click menu of a stash.
fn stash_menu(panel: &vireo_ui::gpui::WeakEntity<ScmPanel>, stash: &Stash) -> Menu {
    let item = |label: &'static str, icon, make: fn(Stash) -> StashRequest| {
        let stash = stash.clone();
        MenuItem::new(label)
            .icon(icon)
            .on_view(panel, move |_, _, cx| {
                cx.emit(ScmEvent::Stash(make(stash.clone())));
            })
    };
    let toggled = stash.clone();
    Menu::new()
        .item(item("Apply", IconName::ArchiveRestore, StashRequest::Apply))
        .item(item("Pop", IconName::PackageOpen, StashRequest::Pop))
        .item(
            MenuItem::new("Show Changes")
                .icon(IconName::GitCompare)
                .on_view(panel, move |this, _, cx| this.toggle_stash(&toggled, cx)),
        )
        .separator()
        .item(item(
            "Create Branch…",
            IconName::GitBranchPlus,
            StashRequest::Branch,
        ))
        .separator()
        .item(item("Drop…", IconName::Trash, StashRequest::Drop).danger())
}

#[cfg(test)]
mod tests {
    use vireo_git::FileChange;

    use super::*;

    fn stash(index: usize, id: &str) -> Stash {
        Stash {
            index,
            id: id.into(),
            message: format!("stash {index}"),
            branch: Some("main".into()),
            date: "now".into(),
        }
    }

    fn describe(rows: &[Row]) -> Vec<String> {
        rows.iter()
            .map(|row| match row {
                Row::Stash(StashRow::Header) => "header".to_owned(),
                Row::Stash(StashRow::Compose) => "compose".to_owned(),
                Row::Stash(StashRow::Item(at)) => format!("stash {at}"),
                Row::Stash(StashRow::File(at, file)) => format!("file {at}.{file}"),
                Row::Stash(StashRow::Note(text)) => format!("note {text}"),
                Row::Stash(StashRow::Reading) => "reading".to_owned(),
                _ => "other".to_owned(),
            })
            .collect()
    }

    fn change(name: &str) -> Change {
        Change {
            path: name.into(),
            kind: FileChange::Modified,
        }
    }

    #[test]
    fn a_closed_section_is_only_its_header() {
        let list = [stash(0, "a")];
        let rows = stash_rows(false, true, &list, &HashSet::new(), &HashMap::new());
        assert_eq!(describe(&rows), ["header"]);
    }

    #[test]
    fn an_open_section_without_stashes_says_so() {
        let rows = stash_rows(true, false, &[], &HashSet::new(), &HashMap::new());
        assert_eq!(describe(&rows), ["header", "note No stashes."]);
    }

    #[test]
    fn the_field_shows_only_when_asked_for() {
        let list = [stash(0, "a")];
        let asked = stash_rows(true, true, &list, &HashSet::new(), &HashMap::new());
        assert_eq!(describe(&asked), ["header", "compose", "stash 0"]);
        let not = stash_rows(true, false, &list, &HashSet::new(), &HashMap::new());
        assert_eq!(describe(&not), ["header", "stash 0"]);
    }

    #[test]
    fn opened_stashes_list_their_files_while_others_stay_closed() {
        let list = [stash(0, "a"), stash(1, "b"), stash(2, "c")];
        let expanded: HashSet<String> = ["a", "c"].map(String::from).into();
        let files = HashMap::from([
            (
                "a".to_owned(),
                StashFiles::Ready(vec![change("x.rs"), change("y.rs")]),
            ),
            ("c".to_owned(), StashFiles::Loading),
        ]);
        let rows = stash_rows(true, true, &list, &expanded, &files);
        assert_eq!(
            describe(&rows),
            [
                "header", "compose", "stash 0", "file 0.0", "file 0.1", "stash 1", "stash 2",
                "reading",
            ]
        );
    }

    #[test]
    fn a_stash_that_failed_to_read_or_has_no_files_says_why() {
        let list = [stash(0, "a"), stash(1, "b")];
        let expanded: HashSet<String> = ["a", "b"].map(String::from).into();
        let files = HashMap::from([
            ("a".to_owned(), StashFiles::Failed("boom".to_owned())),
            ("b".to_owned(), StashFiles::Ready(Vec::new())),
        ]);
        let rows = stash_rows(true, true, &list, &expanded, &files);
        assert_eq!(
            describe(&rows)[2..],
            [
                "stash 0",
                "note boom",
                "stash 1",
                "note The stash has no changes."
            ]
        );
    }
}
