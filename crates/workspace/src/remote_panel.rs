//! The Remote view of the sidebar: the machines the person works on, saved, and the hosts of
//! their SSH config that could be.
//!
//! The view lists what the saved connections hold (see [`crate::connections`]), gathered the way
//! [`vireo_remote::Connections::sections`] says, with how each one stands in this window, and asks
//! the window to do what is clicked. It connects to nothing by itself.

use std::collections::{HashMap, HashSet};
use std::ops::Range;

use vireo_editor_view::AccentColor;
use vireo_remote::{
    Connection, ConnectionKind, HostConfig, SectionKind, Session, Tint, default_config_path,
    ssh_config_hosts,
};
use vireo_ui::ActiveVireoTheme as _;
use vireo_ui::form::{FieldSize, IconButton, SearchField};
use vireo_ui::gpui;
use vireo_ui::gpui::assets::IconName;
use vireo_ui::gpui::component::input::{InputEvent, InputState};
use vireo_ui::gpui::component::{ActiveTheme as _, Icon, h_flex, v_flex};
use vireo_ui::gpui::prelude::FluentBuilder as _;
use vireo_ui::gpui::{
    AnyElement, App, AppContext as _, Context, Entity, EventEmitter, FocusHandle, Focusable,
    FontWeight, Hsla, InteractiveElement as _, IntoElement, KeyBinding, ParentElement as _, Render,
    SharedString, StatefulInteractiveElement as _, Styled as _, Subscription,
    UniformListScrollHandle, Window, actions, div, px, uniform_list,
};
use vireo_ui::list::ListRow;
use vireo_ui::menu::{ContextMenuExt as _, Menu, MenuHandle, MenuItem};
use vireo_ui::scrolled;
use vireo_ui::sidebar::{EmptyNote, EmptyState, LinkButton, SectionHeader, controls, toolbar};
use vireo_ui::tip::{Tip, Tipped};
use vireo_ui::tool_strip::Tool;
use vireo_ui::zoom::zoomed;

use crate::connections;

const KEY_CONTEXT: &str = "RemotePanel";

actions!(
    remote_panel,
    [SelectNext, SelectPrevious, ConnectSelected, ClearFilter]
);

/// Registers the panel's key bindings. Call once at startup.
pub(crate) fn init(cx: &mut App) {
    let context = Some(KEY_CONTEXT);
    cx.bind_keys([
        KeyBinding::new("down", SelectNext, context),
        KeyBinding::new("up", SelectPrevious, context),
        KeyBinding::new("enter", ConnectSelected, context),
        KeyBinding::new("escape", ClearFilter, context),
    ]);
}

/// How a connection stands in this window.
#[derive(Clone)]
pub(crate) enum Live {
    /// Signing in.
    Connecting,
    /// Signed in, and a folder of it is open.
    Connected(Session),
    /// Lost, and being tried again: which try it is on, counting from one.
    Reconnecting(u32),
    /// The last attempt failed, for the reason given.
    Failed(String),
}

/// What the view asks of the window. The ids are those of saved connections.
pub(crate) enum RemoteEvent {
    /// Connect and open the folder the connection opens.
    Connect(String),
    /// Connect and ask for a folder.
    OpenFolder(String),
    /// Change the connection.
    Edit(String),
    /// Add a connection.
    New,
    /// Save a copy under another name.
    Duplicate(String),
    /// Ask whether to delete it.
    Delete(String),
    /// Put the `ssh` command that reaches it on the clipboard.
    CopyCommand(String),
    /// Connect again a connection that was lost, and open the folder it had open.
    Reconnect(String),
    /// Close the connection and the folders of it.
    Disconnect(String),
    /// Mark it as a favorite, or take the mark away.
    ToggleFavorite(String),
    /// Save the host of the SSH config of this name as a connection.
    SaveHost(String),
    /// Connect to the host of the SSH config of this name.
    ConnectHost(String),
    /// Bring connections in from a file or another program.
    Import,
    /// Take connections to a file; the ids are those ticked to begin with, all when none.
    Export(Vec<String>),
}

impl EventEmitter<RemoteEvent> for RemotePanel {}

/// What can be folded away.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum Fold {
    Section(SectionKind),
    SshConfig,
}

/// What a group of the user's is named by among the parts that are folded, so that it is never
/// taken for one of the others.
const GROUP_PREFIX: &str = "group:";

impl Fold {
    /// The name the part is kept by when it is folded away.
    fn name(&self) -> String {
        match self {
            Self::Section(SectionKind::Favorites) => "favorites".to_owned(),
            Self::Section(SectionKind::Recent) => "recent".to_owned(),
            Self::Section(SectionKind::Ungrouped) => "ungrouped".to_owned(),
            Self::Section(SectionKind::Group(name)) => format!("{GROUP_PREFIX}{name}"),
            Self::SshConfig => "ssh-config".to_owned(),
        }
    }

    /// The part a name stands for, when it stands for one.
    fn named(name: &str) -> Option<Self> {
        Some(match name {
            "favorites" => Self::Section(SectionKind::Favorites),
            "recent" => Self::Section(SectionKind::Recent),
            "ungrouped" => Self::Section(SectionKind::Ungrouped),
            "ssh-config" => Self::SshConfig,
            _ => Self::Section(SectionKind::Group(
                name.strip_prefix(GROUP_PREFIX)?.to_owned(),
            )),
        })
    }
}

/// What the keys select, which survives the rows being worked out again.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Pick {
    Saved(String),
    Host(String),
}

/// A line of the list.
#[derive(Clone)]
enum Row {
    /// A part of the list: its title, how many it holds and whether they are listed.
    Section {
        fold: Fold,
        title: SharedString,
        count: usize,
        open: bool,
    },
    /// A saved connection.
    Saved(Box<Connection>),
    /// A host of the SSH config that is not saved.
    Host(Box<HostConfig>),
    /// An invitation to save the first connection.
    Invite,
}

pub(crate) struct RemotePanel {
    filter: Entity<InputState>,
    /// What the filter was worked out for, since clearing the field does not say so.
    filtered: String,
    /// How the connections stand in this window.
    live: HashMap<String, Live>,
    /// The hosts of the SSH config, once read.
    hosts: Option<Vec<HostConfig>>,
    rows: Vec<Row>,
    /// What the saved file said was off, if anything.
    notice: Option<SharedString>,
    folded: HashSet<Fold>,
    /// How many changes of the saved list the rows were worked out for.
    seen: u64,
    selected: Option<Pick>,
    /// The row that is drawn as selected: the first that is `selected`, since a connection can be
    /// listed twice (a favorite, or a recent one, is also in its group).
    selected_at: Option<usize>,
    scroll: UniformListScrollHandle,
    focus: FocusHandle,
    _typing: Subscription,
    _changes: Subscription,
}

impl Focusable for RemotePanel {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

/// The tools of the sidebar's header.
pub(crate) fn tools(panel: &Entity<RemotePanel>) -> Vec<Tool> {
    vec![
        Tool::new("remote-new", IconName::Plus, "New Connection")
            .on_view(panel, |_, _, cx| cx.emit(RemoteEvent::New)),
        Tool::new("remote-import", IconName::Import, "Import Connections…")
            .on_view(panel, |_, _, cx| cx.emit(RemoteEvent::Import)),
        Tool::new("remote-export", IconName::FileDown, "Export Connections…")
            .on_view(panel, |_, _, cx| cx.emit(RemoteEvent::Export(Vec::new()))),
    ]
}

/// The icon of a kind of connection.
pub(crate) fn kind_icon(kind: ConnectionKind) -> IconName {
    match kind {
        ConnectionKind::Ssh => IconName::Server,
        ConnectionKind::Sftp => IconName::FolderSync,
    }
}

/// What a tint is drawn in on the sidebar.
pub(crate) fn tint_color(tint: Tint, cx: &App) -> Hsla {
    let accent = match tint {
        Tint::Red => AccentColor::Red,
        Tint::Orange => AccentColor::Orange,
        Tint::Yellow => AccentColor::Yellow,
        Tint::Green => AccentColor::Green,
        Tint::Teal => AccentColor::Teal,
        Tint::Blue => AccentColor::Blue,
        Tint::Purple => AccentColor::Violet,
        Tint::Pink => AccentColor::Pink,
    };
    let theme = cx.vireo_theme();
    accent.on(theme, theme.colors.sidebar_background, theme.colors.text)
}

impl RemotePanel {
    pub(crate) fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let filter = cx.new(|cx| InputState::new(window, cx).placeholder("Filter connections"));
        let typing = cx.subscribe(&filter, |this, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                this.rebuild(cx);
            }
        });
        let mut panel = Self {
            filter,
            filtered: String::new(),
            live: HashMap::new(),
            hosts: None,
            rows: Vec::new(),
            notice: None,
            folded: HashSet::new(),
            seen: connections::generation(),
            selected: None,
            selected_at: None,
            scroll: UniformListScrollHandle::new(),
            focus: cx.focus_handle(),
            _typing: typing,
            _changes: connections::on_change(cx, Self::rebuild),
        };
        Self::read_hosts(cx);
        panel.rebuild(cx);
        panel
    }

    /// Puts the cursor in the filter, and reads the SSH config again, for it may have changed.
    pub(crate) fn show(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        Self::read_hosts(cx);
        let handle = self.filter.focus_handle(cx);
        window.focus(&handle, cx);
        self.rebuild(cx);
    }

    /// Tells how the connections stand in this window.
    pub(crate) fn set_live(&mut self, live: HashMap<String, Live>, cx: &mut Context<Self>) {
        self.live = live;
        cx.notify();
    }

    /// The saved connections changed: the list is worked out again.
    pub(crate) fn changed(&mut self, cx: &mut Context<Self>) {
        self.rebuild(cx);
    }

    fn read_hosts(cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let hosts = cx
                .background_spawn(async { ssh_config_hosts(&default_config_path()) })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.hosts = Some(hosts);
                this.rebuild(cx);
            });
        })
        .detach();
    }

    fn query(&self, cx: &App) -> String {
        self.filter.read(cx).value().trim().to_owned()
    }

    /// Works out the rows again and draws them.
    fn rebuild(&mut self, cx: &mut Context<Self>) {
        self.work_out_rows(cx);
        cx.notify();
    }

    /// Works out the rows from the saved connections, the config hosts and the filter.
    fn work_out_rows(&mut self, cx: &App) {
        self.seen = connections::generation();
        self.filtered = self.query(cx);
        let query = self.filtered.clone();
        let mut rows = Vec::new();
        // What the saved file said was off is drawn above the list, being taller than a row.
        self.notice = connections::notice().map(SharedString::from);
        let (saved, shown) = connections::with(|saved| {
            let mut shown = Vec::new();
            let sections = saved.sections(&query);
            // What is in no group is the rest once there are groups, and all of them before.
            let ungrouped_title = if sections.len() > 1 {
                "Other"
            } else {
                "Connections"
            }
            .to_owned();
            for section in sections {
                let (title, key) = match &section.kind {
                    SectionKind::Favorites => ("Favorites".to_owned(), section.kind.clone()),
                    SectionKind::Recent => ("Recent".to_owned(), section.kind.clone()),
                    SectionKind::Group(name) => (name.clone(), section.kind.clone()),
                    SectionKind::Ungrouped => (ungrouped_title.clone(), section.kind.clone()),
                };
                shown.push((
                    title,
                    key,
                    section
                        .connections
                        .into_iter()
                        .cloned()
                        .collect::<Vec<Connection>>(),
                ));
            }
            // A config host that is saved already is the saved connection.
            let unsaved: Vec<HostConfig> = self
                .hosts
                .iter()
                .flatten()
                .filter(|host| {
                    saved
                        .find_machine(&host.host_name, host.port, &host.user)
                        .is_none()
                })
                .filter(|host| host_matches(host, &query))
                .cloned()
                .collect();
            ((saved.is_empty(), unsaved), shown)
        });
        let (nothing_saved, hosts) = saved;
        for (title, kind, connections) in shown {
            let fold = Fold::Section(kind);
            let open = !self.folded.contains(&fold);
            rows.push(Row::Section {
                fold,
                title: title.into(),
                count: connections.len(),
                open,
            });
            if open {
                rows.extend(connections.into_iter().map(|c| Row::Saved(Box::new(c))));
            }
        }
        if nothing_saved && query.is_empty() && !hosts.is_empty() && connections::writable() {
            rows.insert(0, Row::Invite);
        }
        if !hosts.is_empty() {
            let open = !self.folded.contains(&Fold::SshConfig);
            rows.push(Row::Section {
                fold: Fold::SshConfig,
                title: "SSH config".into(),
                count: hosts.len(),
                open,
            });
            if open {
                rows.extend(hosts.into_iter().map(|host| Row::Host(Box::new(host))));
            }
        }
        self.rows = rows;
        self.selected_at = self
            .selected
            .as_ref()
            .and_then(|pick| first_row_of(&self.rows, pick));
    }

    /// Selects `pick`.
    fn select(&mut self, pick: Pick) {
        self.selected_at = first_row_of(&self.rows, &pick);
        self.selected = Some(pick);
    }

    /// The names of the parts folded away, in order.
    pub(crate) fn folded_names(&self) -> Vec<String> {
        let mut names: Vec<String> = self.folded.iter().map(Fold::name).collect();
        names.sort_unstable();
        names
    }

    /// Folds away the parts `names` name, and lists the others.
    pub(crate) fn fold_names(&mut self, names: &[String], cx: &mut Context<Self>) {
        self.folded = names.iter().filter_map(|name| Fold::named(name)).collect();
        self.rebuild(cx);
    }

    fn toggle(&mut self, fold: &Fold, cx: &mut Context<Self>) {
        if !self.folded.remove(fold) {
            self.folded.insert(fold.clone());
        }
        self.rebuild(cx);
    }

    /// Whether the row is one the keys can stop at, and what it is.
    fn pick_of(row: &Row) -> Option<Pick> {
        match row {
            Row::Saved(connection) => Some(Pick::Saved(connection.id.clone())),
            Row::Host(host) => Some(Pick::Host(host.alias.clone())),
            _ => None,
        }
    }

    fn step(&mut self, by: isize, cx: &mut Context<Self>) {
        let picks: Vec<(usize, Pick)> = self
            .rows
            .iter()
            .enumerate()
            .filter_map(|(at, row)| Some((at, Self::pick_of(row)?)))
            .collect();
        if picks.is_empty() {
            return;
        }
        let current = self
            .selected
            .as_ref()
            .and_then(|pick| picks.iter().position(|(_, other)| other == pick));
        let next = match current {
            None if by > 0 => 0,
            None => picks.len() - 1,
            Some(at) => at.saturating_add_signed(by).min(picks.len() - 1),
        };
        let (row, pick) = picks[next].clone();
        self.select(pick);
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

    fn connect_selected(&mut self, _: &ConnectSelected, _: &mut Window, cx: &mut Context<Self>) {
        match self.selected.clone() {
            Some(Pick::Saved(id)) => cx.emit(RemoteEvent::Connect(id)),
            Some(Pick::Host(alias)) => cx.emit(RemoteEvent::ConnectHost(alias)),
            None => {}
        }
    }

    fn clear_filter(&mut self, _: &ClearFilter, window: &mut Window, cx: &mut Context<Self>) {
        if self.query(cx).is_empty() {
            return;
        }
        self.filter
            .update(cx, |input, cx| input.set_value("", window, cx));
    }

    /// The menu of a saved connection, in the ways it can be reached: a right click, and the
    /// button at the end of the row.
    fn saved_menu(connection: &Connection, live: Option<&Live>, cx: &mut Context<Self>) -> Menu {
        let panel = cx.entity().downgrade();
        let id = connection.id.clone();
        let emit = move |event: fn(String) -> RemoteEvent| {
            let id = id.clone();
            move |this: &mut Self, _: &mut Window, cx: &mut Context<Self>| {
                let _ = this;
                cx.emit(event(id.clone()));
            }
        };
        let connected = matches!(live, Some(Live::Connected(session)) if session.is_connected());
        let lost = matches!(live, Some(Live::Connected(_) | Live::Reconnecting(_))) && !connected;
        let mut menu = Menu::new();
        if lost {
            menu = menu.item(
                MenuItem::new("Reconnect")
                    .icon(IconName::RotateCw)
                    .on_view(&panel, emit(RemoteEvent::Reconnect)),
            );
        }
        let mut menu = menu
            .item(
                MenuItem::new(if connected { "Open Again" } else { "Connect" })
                    .icon(IconName::Plug)
                    .on_view(&panel, emit(RemoteEvent::Connect)),
            )
            .item(
                MenuItem::new("Open Folder…")
                    .icon(IconName::FolderOpen)
                    .on_view(&panel, emit(RemoteEvent::OpenFolder)),
            );
        if connected || lost {
            menu = menu.item(
                MenuItem::new("Disconnect")
                    .icon(IconName::Unplug)
                    .on_view(&panel, emit(RemoteEvent::Disconnect)),
            );
        }
        menu.separator()
            .item(
                MenuItem::new("Edit…")
                    .icon(IconName::Pencil)
                    .on_view(&panel, emit(RemoteEvent::Edit)),
            )
            .item(
                MenuItem::new(if connection.favorite {
                    "Remove from Favorites"
                } else {
                    "Add to Favorites"
                })
                .icon(if connection.favorite {
                    IconName::StarOff
                } else {
                    IconName::Star
                })
                .on_view(&panel, emit(RemoteEvent::ToggleFavorite)),
            )
            .item(
                MenuItem::new("Duplicate")
                    .icon(IconName::CopyPlus)
                    .on_view(&panel, emit(RemoteEvent::Duplicate)),
            )
            .item(
                MenuItem::new("Export…")
                    .icon(IconName::FileDown)
                    .on_view(&panel, emit(|id| RemoteEvent::Export(vec![id]))),
            )
            .item(
                MenuItem::new(match connection.kind {
                    ConnectionKind::Ssh => "Copy SSH Command",
                    ConnectionKind::Sftp => "Copy SFTP Command",
                })
                .icon(IconName::SquareTerminal)
                .on_view(&panel, emit(RemoteEvent::CopyCommand)),
            )
            .separator()
            .item(
                MenuItem::new("Delete…")
                    .icon(IconName::Trash)
                    .danger()
                    .on_view(&panel, emit(RemoteEvent::Delete)),
            )
    }

    /// The row of a saved connection: its name and address, its kind, how it stands, and the
    /// buttons that connect, open a folder, edit and open the rest of what can be done.
    fn render_saved(
        &self,
        at: usize,
        connection: &Connection,
        focused: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme().clone();
        let live = self.live.get(&connection.id);
        let connected = matches!(live, Some(Live::Connected(session)) if session.is_connected());
        let lost = matches!(live, Some(Live::Connected(_) | Live::Reconnecting(_))) && !connected;
        let id = connection.id.clone();
        let more = MenuHandle::default();
        let tint = connection
            .tint
            .map_or(theme.muted_foreground, |tint| tint_color(tint, cx));

        let first = if lost {
            IconButton::new(("remote-reconnect", at), IconName::RotateCw)
                .tooltip("Reconnect")
                .on_click(cx.listener({
                    let id = id.clone();
                    move |_, _, _, cx| cx.emit(RemoteEvent::Reconnect(id.clone()))
                }))
        } else if connected {
            IconButton::new(("remote-disconnect", at), IconName::Unplug)
                .tooltip("Disconnect")
                .on_click(cx.listener({
                    let id = id.clone();
                    move |_, _, _, cx| cx.emit(RemoteEvent::Disconnect(id.clone()))
                }))
        } else {
            IconButton::new(("remote-connect", at), IconName::Plug)
                .tooltip("Connect")
                .on_click(cx.listener({
                    let id = id.clone();
                    move |_, _, _, cx| cx.emit(RemoteEvent::Connect(id.clone()))
                }))
        };
        let narrow = vireo_ui::sidebar::is_narrow(cx);
        // Where the sidebar has room for the name and every button, they all show; the rest is
        // in the menu.
        let roomy = vireo_ui::sidebar::is_roomy(cx);
        let buttons = [
            Some(first),
            roomy.then(|| {
                IconButton::new(("remote-open-folder", at), IconName::FolderOpen)
                    .tooltip("Open Folder…")
                    .on_click(cx.listener({
                        let id = id.clone();
                        move |_, _, _, cx| cx.emit(RemoteEvent::OpenFolder(id.clone()))
                    }))
            }),
            roomy.then(|| {
                IconButton::new(("remote-edit", at), IconName::Pencil)
                    .tooltip("Edit")
                    .on_click(cx.listener({
                        let id = id.clone();
                        move |_, _, _, cx| cx.emit(RemoteEvent::Edit(id.clone()))
                    }))
            }),
            Some(
                IconButton::new(("remote-more", at), IconName::Ellipsis)
                    .tooltip("More")
                    .on_click({
                        let more = more.clone();
                        move |event, window, cx| more.open_at(event.position(), window, cx)
                    }),
            ),
        ];
        let row = ListRow::new(("remote-row", at))
            .w_full()
            .icon(kind_icon(connection.kind))
            .icon_color(tint)
            .label(
                div()
                    .font_weight(FontWeight::MEDIUM)
                    .child(connection.name.clone()),
            )
            .detail(SharedString::from(connection.address()))
            .trailing(
                h_flex()
                    .gap_1p5()
                    .children(status_mark(at, live, connected, cx))
                    .when(!narrow, |row| {
                        row.children(last_used(at, connection, theme.muted_foreground))
                            .child(kind_label(connection.kind, theme.muted_foreground))
                    }),
            )
            .selected(self.selected_at == Some(at))
            .focused(focused)
            .actions(buttons.into_iter().flatten())
            .on_click(cx.listener({
                let id = id.clone();
                move |this, _, _, cx| {
                    this.select(Pick::Saved(id.clone()));
                    cx.emit(RemoteEvent::Connect(id.clone()));
                }
            }));
        let (snapshot, live) = (connection.clone(), live.cloned());
        let panel = cx.entity().downgrade();
        row.context_menu(move |_, cx| {
            let (snapshot, live) = (snapshot.clone(), live.clone());
            panel
                .update(cx, |_, cx| Self::saved_menu(&snapshot, live.as_ref(), cx))
                .unwrap_or_default()
        })
        .handle(&more)
        .into_any_element()
    }

    /// The row of a host of the SSH config: where it is, and the buttons that save it and
    /// connect to it.
    fn render_host(
        &self,
        at: usize,
        host: &HostConfig,
        focused: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let alias = host.alias.clone();
        let address = if host.port == vireo_remote::DEFAULT_PORT {
            format!("{}@{}", host.user, host.host_name)
        } else {
            format!("{}@{}:{}", host.user, host.host_name, host.port)
        };
        let save = IconButton::new(("remote-save-host", at), IconName::Plus)
            .tooltip("Save as a Connection")
            .on_click(cx.listener({
                let alias = alias.clone();
                move |_, _, _, cx| cx.emit(RemoteEvent::SaveHost(alias.clone()))
            }));
        let connect = IconButton::new(("remote-connect-host", at), IconName::Plug)
            .tooltip("Connect")
            .on_click(cx.listener({
                let alias = alias.clone();
                move |_, _, _, cx| cx.emit(RemoteEvent::ConnectHost(alias.clone()))
            }));
        ListRow::new(("remote-host", at))
            .w_full()
            .icon(IconName::Server)
            .icon_opacity(0.7)
            .label(SharedString::from(alias.clone()))
            .detail(SharedString::from(address))
            .selected(self.selected_at == Some(at))
            .focused(focused)
            .actions([connect, save])
            .on_click(cx.listener(move |this, _, _, cx| {
                this.select(Pick::Host(alias.clone()));
                cx.emit(RemoteEvent::ConnectHost(alias.clone()));
            }))
            .into_any_element()
    }

    fn render_row(&self, at: usize, focused: bool, cx: &mut Context<Self>) -> Option<AnyElement> {
        Some(match self.rows.get(at)? {
            Row::Section {
                fold,
                title,
                count,
                open,
            } => {
                let fold = fold.clone();
                SectionHeader::new(("remote-section", at), title.clone())
                    .open(*open)
                    .count(*count)
                    .on_toggle(cx.listener(move |this, _, _, cx| this.toggle(&fold, cx)))
                    .into_any_element()
            }
            Row::Saved(connection) => self.render_saved(at, connection, focused, cx),
            Row::Host(host) => self.render_host(at, host, focused, cx),
            Row::Invite => ListRow::new(("remote-invite", at))
                .w_full()
                .icon(IconName::Plus)
                .icon_color(cx.theme().primary)
                .label(SharedString::from("Add your first connection"))
                .on_click(cx.listener(|_, _, _, cx| cx.emit(RemoteEvent::New)))
                .into_any_element(),
        })
    }

    fn render_empty(searching: bool, cx: &mut Context<Self>) -> AnyElement {
        if searching {
            return EmptyState::new(IconName::SearchX, "Nothing matches")
                .hint("Try other words, or fewer.")
                .into_any_element();
        }
        EmptyState::new(IconName::Server, "No connections yet")
            .hint(
                "Save the machines you work on, and open their folders and terminals in one click. \
                 Passwords and passphrases stay in your system keychain.",
            )
            .action(
                LinkButton::new("remote-empty-new", "New Connection")
                    .icon(IconName::Plus)
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(RemoteEvent::New))),
            )
            .into_any_element()
    }
}

/// The first row that is `pick`: a connection listed twice (as a favorite and in its group, or as
/// a recent one) is selected where it is listed first, and not in both.
fn first_row_of(rows: &[Row], pick: &Pick) -> Option<usize> {
    rows.iter()
        .position(|row| RemotePanel::pick_of(row).as_ref() == Some(pick))
}

/// Whether a host of the SSH config is what the filter looks for.
fn host_matches(host: &HostConfig, query: &str) -> bool {
    let query = query.to_lowercase();
    query.is_empty()
        || [&host.alias, &host.host_name, &host.user]
            .into_iter()
            .any(|text| text.to_lowercase().contains(&query))
}

/// The small word that says what a connection does on the host.
fn kind_label(kind: ConnectionKind, color: Hsla) -> impl IntoElement {
    div()
        .text_size(zoomed(10.5))
        .font_weight(FontWeight::MEDIUM)
        .text_color(color.opacity(0.85))
        .child(kind.label())
}

/// When the connection was last used, in a few muted characters; nothing for one that never was.
/// The tip says it in words.
fn last_used(at: usize, connection: &Connection, color: Hsla) -> Option<AnyElement> {
    let now = connections::now();
    let (short, words) = (
        connection.last_used_short(now)?,
        connection.last_used_text(now)?,
    );
    Some(
        Tipped::new(
            ("remote-last-used-tip", at),
            Tip::new(format!("Last used {words}")),
            div()
                .id(("remote-last-used", at))
                .flex_none()
                .text_size(zoomed(10.5))
                .text_color(color.opacity(0.75))
                .child(short),
        )
        .into_any_element(),
    )
}

/// How the connection stands: a turning ring while it signs in, a green dot while it is up and a
/// red mark, with the reason on hover, once it failed.
fn status_mark(at: usize, live: Option<&Live>, connected: bool, cx: &App) -> Option<AnyElement> {
    let theme = cx.theme();
    match live? {
        Live::Connecting => Some(
            vireo_ui::loading::Spinner::new()
                .size(12.0)
                .into_any_element(),
        ),
        Live::Reconnecting(attempt) => Some(
            Tipped::new(
                ("remote-status", at),
                Tip::new(format!(
                    "Lost. Trying again, {attempt} of {}",
                    vireo_remote::reconnect::RETRIES
                )),
                div()
                    .id(("remote-reconnecting", at))
                    .child(vireo_ui::loading::Spinner::new().size(12.0)),
            )
            .into_any_element(),
        ),
        Live::Connected(_) => {
            let color = if connected {
                theme.success
            } else {
                theme.warning
            };
            let tip = if connected {
                "Connected"
            } else {
                "The connection was lost. Choose Reconnect to get it back."
            };
            Some(
                Tipped::new(
                    ("remote-status", at),
                    Tip::new(tip),
                    div()
                        .id(("remote-dot", at))
                        .size(zoomed(7.0))
                        .rounded_full()
                        .bg(color)
                        .mx(px(2.0)),
                )
                .into_any_element(),
            )
        }
        Live::Failed(reason) => Some(
            Tipped::new(
                ("remote-status", at),
                Tip::new(reason.clone()).detail("The last attempt to connect failed"),
                div().id(("remote-failed", at)).child(
                    Icon::new(IconName::TriangleAlert)
                        .size(zoomed(13.0))
                        .text_color(theme.danger),
                ),
            )
            .into_any_element(),
        ),
    }
}

impl Render for RemotePanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let focused = self.focus.contains_focused(window, cx);
        if self.query(cx) != self.filtered || self.seen != connections::generation() {
            self.work_out_rows(cx);
        }
        let searching = !self.filtered.is_empty();
        let hosts_read = self.hosts.is_some();
        let body: AnyElement = if self.rows.is_empty() && (hosts_read || searching) {
            Self::render_empty(searching, cx)
        } else {
            scrolled(
                uniform_list(
                    "remote-rows",
                    self.rows.len(),
                    cx.processor(move |this, range: Range<usize>, _, cx| {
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
            .on_action(cx.listener(Self::connect_selected))
            .on_action(cx.listener(Self::clear_filter))
            .size_full()
            .text_size(zoomed(13.0))
            .text_color(theme.sidebar_foreground)
            .child(controls().child(
                toolbar().child(
                    div().flex_1().min_w_0().child(
                        SearchField::new("remote-filter", &self.filter).size(FieldSize::Small),
                    ),
                ),
            ))
            .children(
                self.notice
                    .clone()
                    .map(|notice| EmptyNote::new(notice).icon(IconName::TriangleAlert)),
            )
            .child(div().flex_1().min_h_0().child(body))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_part_that_can_be_folded_is_named_and_found_again_by_its_name() {
        let parts = [
            Fold::Section(SectionKind::Favorites),
            Fold::Section(SectionKind::Recent),
            Fold::Section(SectionKind::Ungrouped),
            Fold::SshConfig,
            Fold::Section(SectionKind::Group("Work".to_owned())),
            // A group may be called as a part is: it is still its own.
            Fold::Section(SectionKind::Group("recent".to_owned())),
            Fold::Section(SectionKind::Group(String::new())),
        ];
        let names: HashSet<String> = parts.iter().map(Fold::name).collect();
        assert_eq!(names.len(), parts.len(), "{names:?}");
        for part in &parts {
            assert_eq!(Fold::named(&part.name()).as_ref(), Some(part));
        }
        // What a layout of another version may hold is not taken for a part.
        assert_eq!(Fold::named("staged"), None);
        assert_eq!(Fold::named(""), None);
    }

    fn host(alias: &str, host_name: &str, user: &str) -> HostConfig {
        HostConfig {
            alias: alias.into(),
            host_name: host_name.into(),
            port: 22,
            user: user.into(),
            identity_files: Vec::new(),
            proxy: None,
        }
    }

    #[test]
    fn a_config_host_is_found_by_its_alias_its_address_or_its_user() {
        let host = host("devbox", "10.0.0.5", "Ana");
        for query in ["", "dev", "10.0", "ana"] {
            assert!(host_matches(&host, query), "{query}");
        }
        assert!(!host_matches(&host, "staging"));
    }

    #[test]
    fn a_connection_listed_twice_is_selected_in_the_first_place_only() {
        let saved = |id: &str| {
            Row::Saved(Box::new(Connection {
                id: id.into(),
                ..Connection::default()
            }))
        };
        let rows = [
            Row::Invite,
            saved("a"),
            saved("b"),
            saved("a"),
            Row::Host(Box::new(host("devbox", "10.0.0.5", "ana"))),
        ];
        assert_eq!(first_row_of(&rows, &Pick::Saved("a".into())), Some(1));
        assert_eq!(first_row_of(&rows, &Pick::Saved("b".into())), Some(2));
        assert_eq!(first_row_of(&rows, &Pick::Host("devbox".into())), Some(4));
        assert_eq!(first_row_of(&rows, &Pick::Saved("gone".into())), None);
    }

    #[test]
    fn every_kind_and_tint_has_a_look() {
        assert_eq!(kind_icon(ConnectionKind::Ssh), IconName::Server);
        assert_eq!(kind_icon(ConnectionKind::Sftp), IconName::FolderSync);
        assert_eq!(Tint::ALL.len(), 8);
    }
}
