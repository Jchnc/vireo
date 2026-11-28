//! The scratchpad in the sidebar: what there is, found and filtered, and the ways to make more.

use std::collections::HashSet;
use std::ops::Range;

use vireo_scratchpad::{Entry, ItemRef, Kind, Scope, search};
// The derive inside `actions!` expands to `gpui::...` paths.
use vireo_ui::form::{FieldSize, IconButton, SearchField, Segment};
use vireo_ui::gpui;
use vireo_ui::gpui::assets::IconName;
use vireo_ui::gpui::component::input::{InputEvent, InputState};
use vireo_ui::gpui::component::{ActiveTheme as _, v_flex};
use vireo_ui::gpui::prelude::FluentBuilder as _;
use vireo_ui::gpui::{
    AnyElement, App, AppContext as _, Context, Entity, EventEmitter, FocusHandle, Focusable,
    InteractiveElement as _, IntoElement, KeyBinding, ParentElement as _, Render, ScrollStrategy,
    SharedString, StatefulInteractiveElement as _, Styled as _, Subscription,
    UniformListScrollHandle, WeakEntity, Window, actions, div, uniform_list,
};
use vireo_ui::list::ListRow;
use vireo_ui::loading::SkeletonRows;
use vireo_ui::menu::{ContextMenuExt as _, DropdownMenuExt as _, Menu, MenuItem};
use vireo_ui::scrolled;
use vireo_ui::sidebar::{EmptyState, FilterBar, LinkButton, SectionHeader, controls, toolbar};
use vireo_ui::tool_strip::Tool;
use vireo_ui::zoom::zoomed;

use super::library::{Library, LibraryEvent};
use crate::local_history::{ago, now_seconds};

const KEY_CONTEXT: &str = "ScratchpadPanel";

actions!(
    scratchpad_panel,
    [SelectNext, SelectPrevious, OpenSelected, ClearSearch]
);

/// Registers the panel's key bindings. Call once at startup.
pub(crate) fn init(cx: &mut App) {
    let context = Some(KEY_CONTEXT);
    cx.bind_keys([
        KeyBinding::new("down", SelectNext, context),
        KeyBinding::new("up", SelectPrevious, context),
        KeyBinding::new("enter", OpenSelected, context),
        KeyBinding::new("escape", ClearSearch, context),
    ]);
}

/// What the panel asks of the window.
pub(crate) enum ScratchEvent {
    /// Show an item: a note in an editor, the others in a tab of their own.
    Open(ItemRef),
    /// Make an item and show it.
    New { scope: Scope, kind: Kind },
    /// Jot down an idea.
    Capture,
    /// Ask for the tags of an item.
    EditTags(ItemRef),
    /// An item was moved to the trash.
    Deleted(ItemRef),
    /// An item moved to another scope.
    Moved { from: ItemRef, to: ItemRef },
    /// Something went wrong with the files.
    Failed(String),
}

impl EventEmitter<ScratchEvent> for ScratchpadPanel {}

/// What a row of the list is.
enum Row {
    /// The name of a group of items, how many it holds, and whether they are listed.
    Header {
        title: &'static str,
        count: usize,
        open: bool,
    },
    Item(Box<Found>),
}

struct Found {
    entry: Entry,
    /// The line of its text that matched the search.
    snippet: Option<String>,
}

/// The titles of the groups the list is made of.
const PINNED: &str = "Pinned";
const THIS_PROJECT: &str = "This project";
const EVERYWHERE: &str = "Everywhere";
const RECENT: &str = "Recent";
const ALL: &str = "All";
const GROUPS: [&str; 5] = [PINNED, THIS_PROJECT, EVERYWHERE, RECENT, ALL];

pub(crate) struct ScratchpadPanel {
    library: Entity<Library>,
    search: Entity<InputState>,
    /// Shows only this kind of item.
    kind: Option<Kind>,
    rows: Vec<Row>,
    /// The groups folded away, which list only their header.
    folded: HashSet<&'static str>,
    /// What the rows were worked out for, since clearing the field does not say so.
    searched: String,
    scroll: UniformListScrollHandle,
    focus: FocusHandle,
    /// The row the keys are on.
    selected: Option<ItemRef>,
    /// The item the active tab shows.
    shown: Option<ItemRef>,
    _subscriptions: [Subscription; 2],
}

impl Focusable for ScratchpadPanel {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

/// The icon of a kind of item.
pub(crate) fn kind_icon(kind: Kind) -> IconName {
    match kind {
        Kind::Note => IconName::FileText,
        Kind::Todo => IconName::ListTodo,
        Kind::Drawing => IconName::Shapes,
        Kind::Idea => IconName::Lightbulb,
    }
}

/// What a kind is called in the plural, for the filter.
fn plural(kind: Kind) -> &'static str {
    match kind {
        Kind::Note => "Notes",
        Kind::Todo => "Todos",
        Kind::Drawing => "Drawings",
        Kind::Idea => "Ideas",
    }
}

/// The tools of the sidebar's header.
pub(crate) fn tools(panel: &Entity<ScratchpadPanel>) -> Vec<Tool> {
    vec![
        Tool::new("scratch-capture", IconName::Lightbulb, "Capture an Idea")
            .on_view(panel, |_, _, cx| cx.emit(ScratchEvent::Capture)),
    ]
}

/// The menu that makes an item: each kind under the scope it is made in.
fn new_menu(panel: &WeakEntity<ScratchpadPanel>, has_project: bool) -> Menu {
    let mut menu = Menu::new();
    let scopes: &[Scope] = if has_project {
        &[Scope::Global, Scope::Project]
    } else {
        &[Scope::Global]
    };
    for (at, &scope) in scopes.iter().enumerate() {
        if at > 0 {
            menu = menu.separator();
        }
        if has_project {
            menu = menu.header(scope.label());
        }
        for kind in [Kind::Note, Kind::Todo, Kind::Drawing] {
            menu = menu.item(MenuItem::new(kind.label()).icon(kind_icon(kind)).on_view(
                panel,
                move |this, _, cx| {
                    cx.emit(ScratchEvent::New { scope, kind });
                    this.focus_after_create(cx);
                },
            ));
        }
    }
    menu
}

/// Where the filter for `kind` stands in the bar: everything first, then each kind in turn.
fn filter_index(kind: Option<Kind>) -> usize {
    kind.and_then(|chosen| Kind::ALL.iter().position(|kind| *kind == chosen))
        .map_or(0, |at| at + 1)
}

/// The kind the filter at `index` of the bar keeps, none for the one that keeps everything.
fn filter_kind(index: usize) -> Option<Kind> {
    index
        .checked_sub(1)
        .and_then(|at| Kind::ALL.get(at))
        .copied()
}

impl ScratchpadPanel {
    pub(crate) fn new(
        library: Entity<Library>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Search the scratchpad"));
        let typed = cx.subscribe(&search, |this, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                this.rebuild(cx);
            }
        });
        let changed = cx.subscribe(&library, |this, _, _: &LibraryEvent, cx| this.rebuild(cx));
        Self {
            library,
            search,
            kind: None,
            rows: Vec::new(),
            folded: HashSet::new(),
            searched: String::new(),
            scroll: UniformListScrollHandle::new(),
            focus: cx.focus_handle(),
            selected: None,
            shown: None,
            _subscriptions: [typed, changed],
        }
    }

    /// Tells which item the active tab shows, so that its row is marked.
    pub(crate) fn set_shown(&mut self, item: Option<ItemRef>, cx: &mut Context<Self>) {
        if self.shown != item {
            self.shown = item;
            cx.notify();
        }
    }

    /// Puts the cursor in the search field.
    pub(crate) fn focus_search(&self, window: &mut Window, cx: &mut Context<Self>) {
        let handle = self.search.focus_handle(cx);
        window.focus(&handle, cx);
    }

    /// Nothing to do after making an item: the window shows it and takes the focus.
    fn focus_after_create(&mut self, cx: &mut Context<Self>) {
        self.search.update(cx, |_, cx| cx.notify());
    }

    fn query(&self, cx: &App) -> String {
        self.search.read(cx).value().trim().to_owned()
    }

    /// Works out the rows again and draws them.
    fn rebuild(&mut self, cx: &mut Context<Self>) {
        self.work_out_rows(cx);
        cx.notify();
    }

    /// Works out the rows from the library, the filter and the search.
    fn work_out_rows(&mut self, cx: &mut Context<Self>) {
        let query = self.query(cx);
        self.searched.clone_from(&query);
        let library = self.library.read(cx);
        let has_project = library.has_project();
        let loaded = library.loaded();
        let wanted = |entry: &Entry| self.kind.is_none_or(|kind| kind == entry.item.kind);
        let mut rows = Vec::new();
        if query.is_empty() {
            let folded = &self.folded;
            let mut section = |title: &'static str, found: Vec<&Entry>| {
                if !found.is_empty() {
                    let open = !folded.contains(title);
                    rows.push(Row::Header {
                        title,
                        count: found.len(),
                        open,
                    });
                    if open {
                        rows.extend(found.into_iter().map(|entry| {
                            Row::Item(Box::new(Found {
                                entry: entry.clone(),
                                snippet: None,
                            }))
                        }));
                    }
                }
            };
            let entries: Vec<&Entry> = loaded
                .entries
                .iter()
                .filter(|entry| wanted(entry))
                .collect();
            let (pinned, rest): (Vec<_>, Vec<_>) =
                entries.into_iter().partition(|entry| entry.meta.pinned);
            let had_pins = !pinned.is_empty();
            section(PINNED, pinned);
            if has_project {
                let (project, user): (Vec<_>, Vec<_>) = rest
                    .into_iter()
                    .partition(|entry| entry.item.scope == Scope::Project);
                section(THIS_PROJECT, project);
                section(EVERYWHERE, user);
            } else {
                section(if had_pins { RECENT } else { ALL }, rest);
            }
        } else {
            for hit in search(&loaded.docs, &query) {
                let entry = &loaded.entries[hit.doc];
                if wanted(entry) {
                    rows.push(Row::Item(Box::new(Found {
                        entry: entry.clone(),
                        snippet: hit.snippet,
                    })));
                }
            }
        }
        self.rows = rows;
        if self
            .selected
            .as_ref()
            .is_some_and(|item| self.row_of(item).is_none())
        {
            self.selected = None;
        }
    }

    fn row_of(&self, item: &ItemRef) -> Option<usize> {
        self.rows.iter().position(|row| match row {
            Row::Item(found) => &found.entry.item == item,
            Row::Header { .. } => false,
        })
    }

    fn item_rows(&self) -> impl Iterator<Item = (usize, &Entry)> {
        self.rows
            .iter()
            .enumerate()
            .filter_map(|(at, row)| match row {
                Row::Item(found) => Some((at, &found.entry)),
                Row::Header { .. } => None,
            })
    }

    fn select_next(&mut self, _: &SelectNext, _: &mut Window, cx: &mut Context<Self>) {
        self.step(1, cx);
    }

    fn select_previous(&mut self, _: &SelectPrevious, _: &mut Window, cx: &mut Context<Self>) {
        self.step(-1, cx);
    }

    /// Moves the selection `by` items down, or up when negative.
    fn step(&mut self, by: isize, cx: &mut Context<Self>) {
        let items: Vec<(usize, ItemRef)> = self
            .item_rows()
            .map(|(at, entry)| (at, entry.item.clone()))
            .collect();
        if items.is_empty() {
            return;
        }
        let current = self
            .selected
            .as_ref()
            .and_then(|item| items.iter().position(|(_, one)| one == item));
        let last = items.len() - 1;
        let next = match current {
            None if by > 0 => 0,
            None => last,
            Some(at) => at.saturating_add_signed(by).min(last),
        };
        let (row, item) = items[next].clone();
        self.selected = Some(item);
        self.scroll.scroll_to_item(row, ScrollStrategy::Nearest);
        cx.notify();
    }

    fn open_selected(&mut self, _: &OpenSelected, _: &mut Window, cx: &mut Context<Self>) {
        let item = self
            .selected
            .clone()
            .or_else(|| self.item_rows().next().map(|(_, entry)| entry.item.clone()));
        if let Some(item) = item {
            cx.emit(ScratchEvent::Open(item));
        }
    }

    fn clear_search(&mut self, _: &ClearSearch, window: &mut Window, cx: &mut Context<Self>) {
        if self.query(cx).is_empty() {
            return;
        }
        self.search
            .update(cx, |input, cx| input.set_value("", window, cx));
    }

    /// The titles of the groups folded away, in order.
    pub(crate) fn folded_names(&self) -> Vec<String> {
        let mut names: Vec<String> = self.folded.iter().map(|&title| title.to_owned()).collect();
        names.sort_unstable();
        names
    }

    /// Folds away the groups `names` name, and lists the others.
    pub(crate) fn fold_names(&mut self, names: &[String], cx: &mut Context<Self>) {
        self.folded = GROUPS
            .into_iter()
            .filter(|title| names.iter().any(|name| name == title))
            .collect();
        self.rebuild(cx);
    }

    /// Folds a group away, or lists it again.
    fn toggle_group(&mut self, title: &'static str, cx: &mut Context<Self>) {
        if !self.folded.remove(title) {
            self.folded.insert(title);
        }
        self.rebuild(cx);
    }

    fn set_kind(&mut self, kind: Option<Kind>, cx: &mut Context<Self>) {
        self.kind = kind;
        self.rebuild(cx);
    }

    /// Pins or unpins an item.
    fn toggle_pin(&mut self, entry: &Entry, cx: &mut Context<Self>) {
        let (item, pinned) = (entry.item.clone(), !entry.meta.pinned);
        self.library.update(cx, |library, cx| {
            library.run(
                move |store| store.update_meta(&item, |meta| meta.pinned = pinned),
                |_, _, _| {},
                cx,
            );
        });
    }

    fn delete(&mut self, item: ItemRef, cx: &mut Context<Self>) {
        let gone = item.clone();
        self.library.update(cx, |library, cx| {
            library.run(
                move |store| store.delete(&item).map(|_| ()),
                |_, _, _| {},
                cx,
            );
        });
        cx.emit(ScratchEvent::Deleted(gone));
    }

    fn move_to(&mut self, item: ItemRef, scope: Scope, cx: &mut Context<Self>) {
        let from = item.clone();
        let panel = cx.entity().downgrade();
        self.library.update(cx, |library, cx| {
            library.run(
                move |store| store.move_to(&item, scope),
                move |_, moved, cx| {
                    let _ = panel.update(cx, |_, cx| match moved {
                        Ok(to) => cx.emit(ScratchEvent::Moved { from, to }),
                        Err(err) => cx.emit(ScratchEvent::Failed(err.to_string())),
                    });
                },
                cx,
            );
        });
    }

    /// The menu of a row.
    fn row_menu(entry: &Entry, has_project: bool, cx: &mut Context<Self>) -> Menu {
        let panel = cx.entity().downgrade();
        let (item, other) = (
            entry.item.clone(),
            match entry.item.scope {
                Scope::Global => Scope::Project,
                Scope::Project => Scope::Global,
            },
        );
        let pinned = entry.meta.pinned;
        let snapshot = entry.clone();
        let mut menu = Menu::new()
            .item(
                MenuItem::new("Open")
                    .icon(IconName::ExternalLink)
                    .on_view(&panel, {
                        let item = item.clone();
                        move |_, _, cx| cx.emit(ScratchEvent::Open(item.clone()))
                    }),
            )
            .item(
                MenuItem::new(if pinned { "Unpin" } else { "Pin" })
                    .icon(if pinned {
                        IconName::PinOff
                    } else {
                        IconName::Pin
                    })
                    .on_view(&panel, move |this, _, cx| this.toggle_pin(&snapshot, cx)),
            )
            .item(
                MenuItem::new("Edit Tags…")
                    .icon(IconName::Tag)
                    .on_view(&panel, {
                        let item = item.clone();
                        move |_, _, cx| cx.emit(ScratchEvent::EditTags(item.clone()))
                    }),
            );
        if has_project || entry.item.scope == Scope::Project {
            let label = format!("Move to {}", other.label().to_lowercase());
            menu = menu.item(
                MenuItem::new(label)
                    .icon(IconName::FolderInput)
                    .on_view(&panel, {
                        let item = item.clone();
                        move |this, _, cx| this.move_to(item.clone(), other, cx)
                    }),
            );
        }
        menu.separator().item(
            MenuItem::new("Move to Trash")
                .icon(IconName::Trash)
                .danger()
                .on_view(&panel, move |this, _, cx| this.delete(item.clone(), cx)),
        )
    }

    fn render_row(
        &self,
        at: usize,
        has_project: bool,
        focused: bool,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let theme = cx.theme().clone();
        let found = match self.rows.get(at)? {
            Row::Header { title, count, open } => {
                let title = *title;
                return Some(
                    SectionHeader::new(("scratch-header", at), title)
                        .open(*open)
                        .count(*count)
                        .on_toggle(cx.listener(move |this, _, _, cx| this.toggle_group(title, cx)))
                        .into_any_element(),
                );
            }
            Row::Item(found) => found,
        };
        let entry = &found.entry;
        let item = entry.item.clone();
        let detail = match (&found.snippet, entry.progress) {
            (Some(snippet), _) => snippet.clone(),
            (None, Some((done, total))) if total > 0 => format!("{done}/{total}"),
            (None, Some(_)) => String::new(),
            (None, None) => ago(now_seconds(), entry.modified),
        };
        let tags: String = entry
            .meta
            .tags
            .iter()
            .map(|tag| format!("#{tag}"))
            .collect::<Vec<_>>()
            .join(" ");
        let row = ListRow::new(("scratch-item", at))
            .w_full()
            .icon(kind_icon(entry.item.kind))
            .label(SharedString::from(entry.title.clone()))
            .detail(SharedString::from(detail))
            // What is found of a search follows the title; when and how far sit at the end.
            .when(found.snippet.is_none(), |row| row.keep_detail().detail_end())
            .selected(self.selected.as_ref() == Some(&item) || self.shown.as_ref() == Some(&item))
            .focused(focused)
            .when(!tags.is_empty(), |row| {
                row.trailing(
                    div()
                        .text_size(zoomed(11.0))
                        .text_color(theme.muted_foreground)
                        .child(tags),
                )
            })
            .actions([IconButton::new(
                ("scratch-pin", at),
                if entry.meta.pinned {
                    IconName::PinOff
                } else {
                    IconName::Pin
                },
            )
            .row()
            .tooltip(if entry.meta.pinned { "Unpin" } else { "Pin" })
            .on_click({
                let entry = entry.clone();
                cx.listener(move |this, _, _, cx| this.toggle_pin(&entry, cx))
            })])
            .on_click({
                let item = item.clone();
                cx.listener(move |this, _, _, cx| {
                    this.selected = Some(item.clone());
                    cx.emit(ScratchEvent::Open(item.clone()));
                })
            });
        let menu_entry = entry.clone();
        let panel = cx.entity().downgrade();
        Some(
            row.context_menu(move |_, cx| {
                panel
                    .update(cx, |_, cx| Self::row_menu(&menu_entry, has_project, cx))
                    .unwrap_or_default()
            })
            .into_any_element(),
        )
    }

    /// The row that keeps one kind of item: an icon for each, so that it fits the narrowest
    /// sidebar, and the name of each in its tip.
    fn render_filters(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let kinds = std::iter::once(None).chain(Kind::ALL.map(Some));
        let filters = kinds.map(|kind| match kind {
            None => Segment::icon_only(IconName::Layers, "Everything"),
            Some(kind) => Segment::icon_only(kind_icon(kind), plural(kind)),
        });
        toolbar().child(
            FilterBar::new("scratch-filter", filters)
                .stretch()
                .selected(filter_index(self.kind))
                .on_select(cx.listener(|this, index: &usize, _, cx| {
                    this.set_kind(filter_kind(*index), cx);
                })),
        )
    }

    fn render_empty(&self, cx: &mut Context<Self>) -> AnyElement {
        let (has_project, searching) = (
            self.library.read(cx).has_project(),
            !self.query(cx).is_empty(),
        );
        let panel = cx.entity().downgrade();
        if searching {
            return EmptyState::new(IconName::SearchX, "Nothing matches")
                .hint("Try other words, or fewer.")
                .into_any_element();
        }
        let (title, hint) = if self.kind.is_some() {
            (
                "Nothing of this kind yet",
                "Make one and it is listed here.",
            )
        } else {
            (
                "Nothing here yet",
                "Notes, todos, drawings and ideas are kept on your computer as plain files.",
            )
        };
        EmptyState::new(IconName::NotebookPen, title)
            .hint(hint)
            .action(
                div()
                    .id("scratch-empty-new")
                    .child(LinkButton::new("scratch-empty-button", "New").icon(IconName::Plus))
                    .dropdown_menu(move |_, _| new_menu(&panel, has_project)),
            )
            .into_any_element()
    }
}

impl Render for ScratchpadPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let focused = self.focus.contains_focused(window, cx);
        if self.query(cx) != self.searched {
            self.work_out_rows(cx);
        }
        let library = self.library.read(cx);
        let (ready, has_project) = (library.is_ready(), library.has_project());
        let panel = cx.entity().downgrade();
        let new_button = IconButton::new("scratch-new-button", IconName::Plus)
            .size(FieldSize::Small)
            .tooltip("New")
            .dropdown("scratch-new", move |_, _| new_menu(&panel, has_project));
        let body: AnyElement = if !ready {
            // The library is being read: the items are coming.
            SkeletonRows::new(5)
                .row_height(24.0)
                .px_1()
                .into_any_element()
        } else if self.rows.is_empty() {
            self.render_empty(cx)
        } else {
            scrolled(
                uniform_list(
                    "scratch-rows",
                    self.rows.len(),
                    cx.processor(move |this, range: Range<usize>, _, cx| {
                        range
                            .filter_map(|at| this.render_row(at, has_project, focused, cx))
                            .collect::<Vec<_>>()
                    }),
                )
                .track_scroll(&self.scroll)
                .size_full()
                .px_1(),
                &self.scroll,
            )
            .into_any_element()
        };
        v_flex()
            .key_context(KEY_CONTEXT)
            .track_focus(&self.focus)
            .on_action(cx.listener(Self::select_next))
            .on_action(cx.listener(Self::select_previous))
            .on_action(cx.listener(Self::open_selected))
            .on_action(cx.listener(Self::clear_search))
            .size_full()
            .text_size(zoomed(13.0))
            .text_color(theme.sidebar_foreground)
            .child(
                controls()
                    .child(
                        toolbar()
                            .child(
                                div().flex_1().min_w_0().child(
                                    SearchField::new("scratch-search", &self.search)
                                        .size(FieldSize::Small),
                                ),
                            )
                            .child(new_button),
                    )
                    .child(self.render_filters(cx)),
            )
            .child(div().flex_1().min_h_0().child(body))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_groups_have_titles_of_their_own_to_be_folded_by() {
        let titles: HashSet<&str> = GROUPS.into_iter().collect();
        assert_eq!(titles.len(), GROUPS.len());
    }

    #[test]
    fn the_filter_bar_starts_with_everything_and_follows_the_kinds() {
        assert_eq!(filter_index(None), 0);
        assert_eq!(filter_kind(0), None);
        for (at, kind) in Kind::ALL.into_iter().enumerate() {
            assert_eq!(filter_index(Some(kind)), at + 1);
            assert_eq!(filter_kind(at + 1), Some(kind));
        }
    }

    #[test]
    fn a_filter_past_the_last_kind_keeps_everything() {
        assert_eq!(filter_kind(Kind::ALL.len() + 1), None);
    }
}
