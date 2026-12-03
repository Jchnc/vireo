//! The Extensions view of the sidebar: what is installed and what is under development, how
//! each extension stands, and the buttons that switch, reload and remove them. What comes with
//! Vireo is listed after them, in a section that is folded until it is opened or searched, and
//! that the words `@builtin` narrow the list to.
//!
//! The view lists what [`crate::extensions::items`] says and asks the window to do what is
//! clicked; it changes nothing by itself.

mod browse;

use std::collections::HashMap;
use std::ops::Range;
use std::path::PathBuf;

use vireo_ui::form::{FieldSize, IconButton, SearchField};
use vireo_ui::gpui;
use vireo_ui::gpui::assets::IconName;
use vireo_ui::gpui::component::input::{InputEvent, InputState};
use vireo_ui::gpui::component::{ActiveTheme as _, Icon, h_flex, v_flex};
use vireo_ui::gpui::prelude::FluentBuilder as _;
use vireo_ui::gpui::{
    AnyElement, App, AppContext as _, Context, Entity, EventEmitter, ExternalPaths, FocusHandle,
    Focusable, FontWeight, InteractiveElement as _, IntoElement, KeyBinding, ParentElement as _,
    Render, SharedString, StatefulInteractiveElement as _, Styled as _, Subscription,
    UniformListScrollHandle, Window, actions, div, px, uniform_list,
};
use vireo_ui::list::ListRow;
use vireo_ui::menu::{ContextMenuExt as _, Menu, MenuHandle, MenuItem};
use vireo_ui::scrolled;
use vireo_ui::sidebar::{EmptyNote, EmptyState, LinkButton, SectionHeader, controls, toolbar};
use vireo_ui::tip::{Tip, Tipped};
use vireo_ui::tool_strip::Tool;
use vireo_ui::zoom::zoomed;

use crate::extensions::catalog::{Origin, State};
use crate::extensions::gallery::{self, Entry, PAGE_PREFIX};
use crate::extensions::{self, Item};

/// The word that narrows the list to the extensions that come with Vireo.
const BUILTIN_SCOPE: &str = "@builtin";

const KEY_CONTEXT: &str = "ExtensionsPanel";

actions!(
    extensions_panel,
    [SelectNext, SelectPrevious, OpenSelected, ClearFilter]
);

/// Registers the panel's key bindings. Call once at startup.
pub(crate) fn init(cx: &mut App) {
    let context = Some(KEY_CONTEXT);
    cx.bind_keys([
        KeyBinding::new("down", SelectNext, context),
        KeyBinding::new("up", SelectPrevious, context),
        KeyBinding::new("enter", OpenSelected, context),
        KeyBinding::new("escape", ClearFilter, context),
    ]);
}

/// What the view asks of the window. Keys are those of [`Item::key`].
pub(crate) enum ExtensionsEvent {
    /// Show the extension's page.
    Open(String),
    /// Switch the extension on or off.
    Toggle(String),
    /// Start the extension over from what is on disk.
    Reload(String),
    /// Ask whether to remove the installed extension.
    Uninstall(String),
    /// Stop developing the folder; the folder itself stays.
    StopDeveloping(String),
    /// Show the extension's folder in the file manager.
    OpenFolder(String),
    /// Choose a `.vireoext` file to install.
    InstallFile,
    /// Install the `.vireoext` file that was dropped on the list.
    InstallPackage(PathBuf),
    /// Choose a folder to install.
    InstallFolder,
    /// Create an extension from a template.
    New,
    /// Choose a folder to load in place and reload when it changes.
    Develop,
    /// Show the page that lists what the running extensions do.
    ShowRunning,
    /// Read every extension again.
    ReloadAll,
    /// Show the extensions folder in the file manager.
    OpenExtensionsFolder,
    /// Browse was shown: the registries are read if they have not been.
    BrowseOpened,
    /// Show the page of an extension a registry lists, by its id.
    OpenListed(String),
    /// Install the extension a registry lists, by its id.
    Install(String),
    /// Install the newer version of an installed extension, by its id.
    Update(String),
    /// Update every extension that has a newer version.
    UpdateAll,
    /// Read the registries again and look for updates.
    CheckUpdates,
}

/// What the view lists.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mode {
    /// The extensions that are installed or under development.
    Installed,
    /// The extensions the registries offer.
    Browse,
}

impl EventEmitter<ExtensionsEvent> for ExtensionsPanel {}

/// A line of the list.
#[derive(Clone)]
enum Row {
    Section {
        title: &'static str,
        count: usize,
    },
    Extension(Box<Item>),
    /// The heading of the extensions that come with Vireo, which folds them.
    Builtin {
        count: usize,
        open: bool,
    },
    /// The button that updates every extension of the section above.
    UpdateAll(usize),
    /// An extension a registry offers.
    Listed(Box<Entry>),
    /// A line of text that is not an extension.
    Note(String),
    /// A line of guidance, in the place of the extensions there are none of.
    Hint(&'static str),
}

pub(crate) struct ExtensionsPanel {
    filter: Entity<InputState>,
    rows: Vec<Row>,
    mode: Mode,
    /// The category Browse is narrowed to.
    category: Option<String>,
    /// Whether the extensions that come with Vireo are listed when nothing is searched for.
    builtin_open: bool,
    /// The newer version of each installed extension that has one, by id.
    updates: HashMap<String, String>,
    /// Key of the selected extension, which survives the rows being worked out again.
    selected: Option<String>,
    selected_at: Option<usize>,
    scroll: UniformListScrollHandle,
    /// The icons the registries give their extensions, by id, as they are fetched for the rows
    /// that are in view.
    icons: HashMap<String, IconSlot>,
    focus: FocusHandle,
    _typing: Subscription,
}

/// Where the icon of a listed extension stands.
#[derive(Debug, Clone, PartialEq, Eq)]
enum IconSlot {
    /// Being fetched; the row shows the glyph of its kind meanwhile.
    Pending,
    /// In the cache, as a file.
    Ready(PathBuf),
    /// The registry has none, or it could not be fetched; the row keeps the glyph.
    Missing,
}

impl Focusable for ExtensionsPanel {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

/// The tools of the sidebar's header.
pub(crate) fn tools(panel: &Entity<ExtensionsPanel>) -> Vec<Tool> {
    vec![
        Tool::new("extensions-new", IconName::Plus, "New Extension…")
            .on_view(panel, |_, _, cx| cx.emit(ExtensionsEvent::New)),
        Tool::new(
            "extensions-running",
            IconName::Activity,
            "Show Running Extensions",
        )
        .on_view(panel, |_, _, cx| cx.emit(ExtensionsEvent::ShowRunning)),
        Tool::new("extensions-install", IconName::Import, "Install from File…")
            .on_view(panel, |_, _, cx| cx.emit(ExtensionsEvent::InstallFile)),
        Tool::new(
            "extensions-install-folder",
            IconName::FolderInput,
            "Install from Folder…",
        )
        .on_view(panel, |_, _, cx| cx.emit(ExtensionsEvent::InstallFolder)),
        Tool::new(
            "extensions-develop",
            IconName::FolderCode,
            "Develop Extension from Folder…",
        )
        .on_view(panel, |_, _, cx| cx.emit(ExtensionsEvent::Develop)),
        Tool::new(
            "extensions-reload",
            IconName::RefreshCw,
            "Reload Extensions",
        )
        .on_view(panel, |_, _, cx| cx.emit(ExtensionsEvent::ReloadAll)),
        Tool::new(
            "extensions-folder",
            IconName::FolderOpen,
            "Open Extensions Folder",
        )
        .on_view(panel, |_, _, cx| {
            cx.emit(ExtensionsEvent::OpenExtensionsFolder);
        }),
    ]
}

impl ExtensionsPanel {
    pub(crate) fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let filter = cx.new(|cx| InputState::new(window, cx).placeholder("Filter extensions"));
        let typing = cx.subscribe(&filter, |this, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                this.changed(cx);
            }
        });
        let mut panel = Self {
            filter,
            rows: Vec::new(),
            mode: Mode::Installed,
            category: None,
            builtin_open: false,
            updates: HashMap::new(),
            selected: None,
            selected_at: None,
            scroll: UniformListScrollHandle::new(),
            icons: HashMap::new(),
            focus: cx.focus_handle(),
            _typing: typing,
        };
        panel.work_out_rows(cx);
        panel
    }

    /// Puts the cursor in the filter.
    pub(crate) fn show(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let handle = self.filter.focus_handle(cx);
        window.focus(&handle, cx);
        self.changed(cx);
    }

    /// The extensions changed: the list is worked out again.
    pub(crate) fn changed(&mut self, cx: &mut Context<Self>) {
        self.work_out_rows(cx);
        cx.notify();
    }

    fn query(&self, cx: &App) -> String {
        self.filter.read(cx).value().trim().to_owned()
    }

    fn work_out_rows(&mut self, cx: &App) {
        let query = self.query(cx);
        self.updates = gallery::state(cx)
            .map(|browse| {
                browse
                    .updates
                    .iter()
                    .map(|update| (update.id.clone(), update.release.version.clone()))
                    .collect()
            })
            .unwrap_or_default();
        self.rows = match self.mode {
            Mode::Installed => self.installed_rows(&query, cx),
            Mode::Browse => self.browse_rows(&query, cx),
        };
        self.selected_at = self.selected.as_ref().and_then(|key| self.row_of(key));
    }

    /// Switches between what is installed and what the registries offer.
    fn set_mode(&mut self, mode: Mode, window: &mut Window, cx: &mut Context<Self>) {
        if self.mode == mode {
            return;
        }
        self.mode = mode;
        self.selected = None;
        if mode == Mode::Browse {
            cx.emit(ExtensionsEvent::BrowseOpened);
        }
        self.changed(cx);
        let handle = self.filter.focus_handle(cx);
        window.focus(&handle, cx);
    }

    /// Empties the filter.
    fn clear_filter_text(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.filter
            .update(cx, |input, cx| input.set_value("", window, cx));
    }

    /// The rows of the Installed tab: the extensions with a newer version first, then those
    /// under development and those installed, and last the ones that come with Vireo.
    fn installed_rows(&self, query: &str, cx: &App) -> Vec<Row> {
        let (builtin_only, query) = scope_of(query);
        let items: Vec<Item> = if builtin_only {
            Vec::new()
        } else {
            extensions::items(cx)
                .into_iter()
                .filter(|item| item.matches(query))
                .collect()
        };
        let none_installed = items.is_empty() && query.is_empty() && !builtin_only;
        let mut rows = Vec::new();
        let (updating, items): (Vec<Item>, Vec<Item>) = items.into_iter().partition(|item| {
            item.origin == Origin::Installed && self.updates.contains_key(&item.id)
        });
        if !updating.is_empty() {
            rows.push(Row::Section {
                title: "Updates",
                count: updating.len(),
            });
            rows.push(Row::UpdateAll(updating.len()));
            rows.extend(
                updating
                    .into_iter()
                    .map(|item| Row::Extension(Box::new(item))),
            );
        }
        for (origin, title) in [
            (Origin::Develop, "In development"),
            (Origin::Installed, "Installed"),
        ] {
            let of_origin: Vec<&Item> = items.iter().filter(|item| item.origin == origin).collect();
            if of_origin.is_empty() {
                continue;
            }
            rows.push(Row::Section {
                title,
                count: of_origin.len(),
            });
            rows.extend(
                of_origin
                    .into_iter()
                    .map(|item| Row::Extension(Box::new(item.clone()))),
            );
        }
        if none_installed {
            rows.push(Row::Hint(
                "Nothing installed yet. Install an extension from a file or a folder, or write                  your own.",
            ));
        }
        let builtin: Vec<Item> = extensions::builtin_items(cx)
            .into_iter()
            .filter(|item| item.matches(query))
            .collect();
        if !builtin.is_empty() {
            // Searching is for finding, so what matches is shown, whether the section is open.
            let open = self.builtin_open || builtin_only || !query.is_empty();
            rows.push(Row::Builtin {
                count: builtin.len(),
                open,
            });
            if open {
                rows.extend(
                    builtin
                        .into_iter()
                        .map(|item| Row::Extension(Box::new(item))),
                );
            }
        }
        rows
    }

    fn row_of(&self, key: &str) -> Option<usize> {
        self.rows.iter().position(|row| match row {
            Row::Extension(item) => item.key == key,
            Row::Listed(entry) => key.strip_prefix(PAGE_PREFIX) == Some(entry.id()),
            _ => false,
        })
    }

    /// The key of the extension a row stands for.
    fn key_of(row: &Row) -> Option<String> {
        match row {
            Row::Extension(item) => Some(item.key.clone()),
            Row::Listed(entry) => Some(format!("{PAGE_PREFIX}{}", entry.id())),
            _ => None,
        }
    }

    fn step(&mut self, by: isize, cx: &mut Context<Self>) {
        let picks: Vec<usize> = self
            .rows
            .iter()
            .enumerate()
            .filter_map(|(at, row)| Self::key_of(row).map(|_| at))
            .collect();
        if picks.is_empty() {
            return;
        }
        let current = self
            .selected_at
            .and_then(|at| picks.iter().position(|pick| *pick == at));
        let next = match current {
            None if by > 0 => 0,
            None => picks.len() - 1,
            Some(at) => at.saturating_add_signed(by).min(picks.len() - 1),
        };
        let row = picks[next];
        if let Some(key) = self.rows.get(row).and_then(Self::key_of) {
            self.selected = Some(key);
            self.selected_at = Some(row);
        }
        self.scroll
            .scroll_to_item(row, gpui::ScrollStrategy::Center);
        cx.notify();
    }

    fn select_next(&mut self, _: &SelectNext, _: &mut Window, cx: &mut Context<Self>) {
        self.step(1, cx);
    }

    fn select_previous(&mut self, _: &SelectPrevious, _: &mut Window, cx: &mut Context<Self>) {
        self.step(-1, cx);
    }

    fn open_selected(&mut self, _: &OpenSelected, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(key) = self.selected.clone() {
            cx.emit(match key.strip_prefix(PAGE_PREFIX) {
                Some(id) => ExtensionsEvent::OpenListed(id.to_owned()),
                None => ExtensionsEvent::Open(key),
            });
        }
    }

    fn clear_filter(&mut self, _: &ClearFilter, window: &mut Window, cx: &mut Context<Self>) {
        if self.query(cx).is_empty() {
            return;
        }
        self.filter
            .update(cx, |input, cx| input.set_value("", window, cx));
    }

    /// The menu of an extension, reached by a right click and by the button at the end of its
    /// row.
    fn extension_menu(item: &Item, cx: &mut Context<Self>) -> Menu {
        if item.origin == Origin::Builtin {
            return Self::builtin_menu(item, cx);
        }
        let panel = cx.entity().downgrade();
        let key = item.key.clone();
        let emit = move |event: fn(String) -> ExtensionsEvent| {
            let key = key.clone();
            move |_: &mut Self, _: &mut Window, cx: &mut Context<Self>| cx.emit(event(key.clone()))
        };
        let usable = item.is_loaded();
        let mut menu = Menu::new().item(
            MenuItem::new("Details")
                .icon(IconName::BookOpenText)
                .on_view(&panel, emit(ExtensionsEvent::Open)),
        );
        if usable {
            menu = menu
                .item(
                    MenuItem::new(if item.enabled { "Disable" } else { "Enable" })
                        .icon(if item.enabled {
                            IconName::PowerOff
                        } else {
                            IconName::Power
                        })
                        .on_view(&panel, emit(ExtensionsEvent::Toggle)),
                )
                .item(
                    MenuItem::new("Reload")
                        .icon(IconName::RotateCw)
                        .on_view(&panel, emit(ExtensionsEvent::Reload)),
                );
        }
        menu = menu.item(
            MenuItem::new("Open Folder")
                .icon(IconName::FolderOpen)
                .on_view(&panel, emit(ExtensionsEvent::OpenFolder)),
        );
        menu = menu.separator();
        match item.origin {
            Origin::Develop => menu.item(
                MenuItem::new("Stop Developing")
                    .icon(IconName::X)
                    .on_view(&panel, emit(ExtensionsEvent::StopDeveloping)),
            ),
            Origin::Installed => menu.item(
                MenuItem::new("Uninstall…")
                    .icon(IconName::Trash)
                    .danger()
                    .on_view(&panel, emit(ExtensionsEvent::Uninstall)),
            ),
            // Handled above.
            Origin::Builtin => menu,
        }
    }

    /// The menu of an extension that comes with Vireo: what it holds, and the switch. It has no
    /// folder, no script to start over and nothing to remove.
    fn builtin_menu(item: &Item, cx: &mut Context<Self>) -> Menu {
        let panel = cx.entity().downgrade();
        let key = item.key.clone();
        let emit = move |event: fn(String) -> ExtensionsEvent| {
            let key = key.clone();
            move |_: &mut Self, _: &mut Window, cx: &mut Context<Self>| cx.emit(event(key.clone()))
        };
        let menu = Menu::new().item(
            MenuItem::new("Details")
                .icon(IconName::BookOpenText)
                .on_view(&panel, emit(ExtensionsEvent::Open)),
        );
        if item.locked {
            return menu;
        }
        menu.item(
            MenuItem::new(if item.enabled { "Disable" } else { "Enable" })
                .icon(toggle_icon(item.enabled))
                .on_view(&panel, emit(ExtensionsEvent::Toggle)),
        )
    }

    /// The row of an extension: its name and what it does, its version and how it stands, and
    /// the buttons that switch and reload it and open the rest of what can be done.
    fn render_extension(
        &self,
        at: usize,
        item: &Item,
        focused: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme().clone();
        let key = item.key.clone();
        let more = MenuHandle::default();
        let narrow = vireo_ui::sidebar::is_narrow(cx);
        let roomy = vireo_ui::sidebar::is_roomy(cx);
        let dimmed = !item.enabled && item.is_loaded();
        // What comes with Vireo is not a folder: it cannot be started over, and its version is
        // Vireo's.
        let builtin = item.origin == Origin::Builtin;
        let icon_color = match &item.state {
            State::Failed(_) => theme.danger,
            _ if dimmed => theme.muted_foreground,
            _ => theme.primary,
        };
        let listener = |event: fn(String) -> ExtensionsEvent| {
            let key = key.clone();
            cx.listener(move |_, _, _, cx| cx.emit(event(key.clone())))
        };
        let buttons = [
            (roomy && item.is_loaded() && !item.locked).then(|| {
                IconButton::new(("extension-toggle", at), toggle_icon(item.enabled))
                    .tooltip(if item.enabled { "Disable" } else { "Enable" })
                    .on_click(listener(ExtensionsEvent::Toggle))
            }),
            (roomy && item.is_loaded() && !builtin).then(|| {
                IconButton::new(("extension-reload", at), IconName::RotateCw)
                    .tooltip("Reload")
                    .on_click(listener(ExtensionsEvent::Reload))
            }),
            self.update_button(at, item, cx),
            Some(
                IconButton::new(("extension-more", at), IconName::Ellipsis)
                    .tooltip("More")
                    .on_click({
                        let more = more.clone();
                        move |event, window, cx| more.open_at(event.position(), window, cx)
                    }),
            ),
        ];
        let name_color = if dimmed {
            theme.muted_foreground
        } else {
            theme.sidebar_foreground
        };
        let detail = detail_of(item, &theme);
        let row = ListRow::new(("extension-row", at))
            .w_full()
            .icon(if builtin {
                IconName::Package
            } else {
                IconName::Blocks
            })
            .icon_color(icon_color)
            .icon_opacity(if dimmed { 0.6 } else { 1.0 })
            .label(
                div()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(name_color)
                    .child(SharedString::from(item.name.clone())),
            )
            .detail(detail)
            .trailing(
                h_flex()
                    .gap_1p5()
                    .items_center()
                    .when(!narrow && !builtin, |row| {
                        row.children(self.version_label(item, cx))
                    })
                    // A built-in extension that is on has nothing to say: the section it is in
                    // does.
                    .when(!(builtin && item.enabled), |row| {
                        row.child(state_mark(at, item, cx))
                    }),
            )
            .selected(self.selected_at == Some(at))
            .focused(focused)
            .actions(buttons.into_iter().flatten())
            .on_click(cx.listener({
                let key = key.clone();
                move |this, _, _, cx| {
                    this.selected = Some(key.clone());
                    this.selected_at = this.row_of(&key);
                    cx.emit(ExtensionsEvent::Open(key.clone()));
                }
            }));
        let (snapshot, panel) = (item.clone(), cx.entity().downgrade());
        row.context_menu(move |_, cx| {
            let snapshot = snapshot.clone();
            panel
                .update(cx, |_, cx| Self::extension_menu(&snapshot, cx))
                .unwrap_or_default()
        })
        .handle(&more)
        .into_any_element()
    }

    /// The version of an extension in its row, with the newer one when it has an update.
    fn version_label(&self, item: &Item, cx: &App) -> Option<AnyElement> {
        let version = item.version.as_ref()?;
        let text = match self.updates.get(&item.id) {
            Some(newer) => format!("{version} → {newer}"),
            None => version.clone(),
        };
        Some(
            div()
                .flex_none()
                .text_size(zoomed(10.5))
                .text_color(cx.theme().muted_foreground.opacity(0.85))
                .child(SharedString::from(text))
                .into_any_element(),
        )
    }

    /// The button that installs the newer version of an extension that has one.
    fn update_button(&self, at: usize, item: &Item, cx: &mut Context<Self>) -> Option<IconButton> {
        let version = self.updates.get(&item.id)?;
        let id = item.id.clone();
        Some(
            IconButton::new(("extension-update", at), IconName::Download)
                .tooltip(format!("Update to {version}"))
                .on_click(cx.listener(move |_, _, _, cx| {
                    cx.emit(ExtensionsEvent::Update(id.clone()));
                })),
        )
    }

    fn render_row(&self, at: usize, focused: bool, cx: &mut Context<Self>) -> Option<AnyElement> {
        Some(match self.rows.get(at)? {
            Row::Section { title, count } => {
                let header = SectionHeader::new(("extensions-section", at), *title)
                    .count(*count)
                    .open(true);
                if self.mode == Mode::Browse {
                    Self::browse_slot(header)
                } else {
                    header.into_any_element()
                }
            }
            Row::Extension(item) => self.render_extension(at, item, focused, cx),
            Row::Builtin { count, open } => {
                SectionHeader::new(("extensions-section", at), "Built-in")
                    .count(*count)
                    .open(*open)
                    .on_toggle(cx.listener(|this, _, _, cx| {
                        this.builtin_open = !this.builtin_open;
                        this.changed(cx);
                    }))
                    .into_any_element()
            }
            Row::Hint(text) => div().px_2().child(EmptyNote::new(*text)).into_any_element(),
            Row::UpdateAll(count) => {
                LinkButton::new("extensions-update-all", format!("Update all ({count})"))
                    .icon(IconName::Download)
                    .tinted()
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(ExtensionsEvent::UpdateAll)))
                    .into_any_element()
            }
            Row::Listed(entry) => self.render_listed(at, entry, focused, cx),
            Row::Note(text) => self.render_note(at, text),
        })
    }

    fn render_empty(searching: bool, cx: &mut Context<Self>) -> AnyElement {
        if searching {
            return EmptyState::new(IconName::SearchX, "Nothing matches")
                .hint("Try other words, or fewer.")
                .into_any_element();
        }
        EmptyState::new(IconName::Blocks, "No extensions yet")
            .hint(
                "Extensions add themes, commands and tools. Install one from a file or a \
                 folder, or write your own.",
            )
            .action(
                v_flex()
                    .gap_1()
                    .child(
                        LinkButton::new("extensions-empty-install", "Install from File…")
                            .icon(IconName::Import)
                            .on_click(
                                cx.listener(|_, _, _, cx| cx.emit(ExtensionsEvent::InstallFile)),
                            ),
                    )
                    .child(
                        LinkButton::new("extensions-empty-new", "New Extension…")
                            .icon(IconName::Plus)
                            .on_click(cx.listener(|_, _, _, cx| cx.emit(ExtensionsEvent::New))),
                    ),
            )
            .into_any_element()
    }
}

/// The line under the name of an extension: why it failed, or who took over what it holds, or
/// what it does.
fn detail_of(item: &Item, theme: &gpui::component::Theme) -> AnyElement {
    match (&item.state, &item.note) {
        (State::Failed(reason), _) => div()
            .text_color(theme.danger)
            .child(SharedString::from(first_line(reason)))
            .into_any_element(),
        // Something of an installed extension is in use in its place.
        (_, Some(note)) => div()
            .text_color(theme.primary)
            .child(SharedString::from(note.clone()))
            .into_any_element(),
        (_, None) => div()
            .child(SharedString::from(
                item.description.clone().unwrap_or_default(),
            ))
            .into_any_element(),
    }
}

fn toggle_icon(enabled: bool) -> IconName {
    if enabled {
        IconName::PowerOff
    } else {
        IconName::Power
    }
}

/// The first line of a message, which is the part a row has room for.
pub(crate) fn first_line(text: &str) -> &str {
    text.lines().next().unwrap_or(text)
}

/// How the extension stands: a green dot while its script runs, a hollow one while it waits for
/// its event, "Off" once switched off and a red mark, with the reason on hover, when it failed.
fn state_mark(at: usize, item: &Item, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let (mark, tip): (AnyElement, String) = match &item.state {
        State::Active => (dot(theme.success, true), "Running".to_owned()),
        State::Idle => (
            dot(theme.muted_foreground, false),
            "Not started yet. It starts when something it listens for happens.".to_owned(),
        ),
        State::Disabled => (
            div()
                .text_size(zoomed(10.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme.muted_foreground)
                .child("Off")
                .into_any_element(),
            "Disabled".to_owned(),
        ),
        State::Failed(reason) => (
            Icon::new(IconName::TriangleAlert)
                .size(zoomed(13.0))
                .text_color(theme.danger)
                .into_any_element(),
            reason.clone(),
        ),
    };
    Tipped::new(
        ("extension-state", at),
        Tip::new(tip),
        div().id(("extension-mark", at)).child(mark),
    )
    .into_any_element()
}

/// A filled or hollow dot.
fn dot(color: gpui::Hsla, filled: bool) -> AnyElement {
    div()
        .size(zoomed(7.0))
        .rounded_full()
        .mx(px(2.0))
        .when(filled, |dot| dot.bg(color))
        .when(!filled, |dot| dot.border_1().border_color(color))
        .into_any_element()
}

/// Whether the filter asks for the extensions that come with Vireo only, which `@builtin` as
/// the first word does, and the words that are left to look for.
fn scope_of(query: &str) -> (bool, &str) {
    let query = query.trim();
    let (first, rest) = query.split_once(char::is_whitespace).unwrap_or((query, ""));
    if first.eq_ignore_ascii_case(BUILTIN_SCOPE) {
        (true, rest.trim())
    } else {
        (false, query)
    }
}

impl Render for ExtensionsPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let drop_tint = theme.primary.opacity(0.08);
        let focused = self.focus.contains_focused(window, cx);
        let searching = !self.query(cx).is_empty();
        let body: AnyElement = if self.rows.is_empty() && self.mode == Mode::Browse {
            self.render_browse_empty(searching, cx)
        } else if self.rows.is_empty() {
            Self::render_empty(searching, cx)
        } else {
            scrolled(
                uniform_list(
                    "extensions-rows",
                    self.rows.len(),
                    cx.processor(move |this, range: Range<usize>, _, cx| {
                        this.fetch_icons(range.clone(), cx);
                        range
                            .filter_map(|at| this.render_row(at, focused, cx))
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
            .on_action(cx.listener(Self::clear_filter))
            .size_full()
            .text_size(zoomed(13.0))
            .text_color(theme.sidebar_foreground)
            .drag_over::<ExternalPaths>(move |style, _, _, _| style.bg(drop_tint))
            .on_drop(cx.listener(|_, paths: &ExternalPaths, _, cx| {
                for path in paths
                    .paths()
                    .iter()
                    .filter(|path| vireo_extensions::is_package(path))
                {
                    cx.emit(ExtensionsEvent::InstallPackage(path.clone()));
                }
            }))
            .child(
                controls().child(toolbar().child(div().flex_1().min_w_0().child(
                    SearchField::new("extensions-filter", &self.filter).size(FieldSize::Small),
                ))),
            )
            .child(self.render_tabs(cx))
            .children(
                (self.mode == Mode::Browse)
                    .then(|| self.render_categories(cx))
                    .flatten(),
            )
            .child(div().flex_1().min_h_0().child(body))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_builtin_scope_is_the_first_word_and_the_rest_is_what_is_looked_for() {
        assert_eq!(scope_of("@builtin"), (true, ""));
        assert_eq!(scope_of("  @Builtin  rust "), (true, "rust"));
        assert_eq!(scope_of("rust"), (false, "rust"));
        // Anywhere else it is only a word.
        assert_eq!(scope_of("rust @builtin"), (false, "rust @builtin"));
        assert_eq!(scope_of("@builtins"), (false, "@builtins"));
        assert_eq!(scope_of(""), (false, ""));
    }
}
