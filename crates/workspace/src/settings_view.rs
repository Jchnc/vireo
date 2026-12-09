//! The settings tab: every setting as a row with a control, written to
//! `settings.json` as it is changed.
//!
//! The file stays the source of truth. The view reads it again when it
//! changes on disk or is saved from an editor, and writes only the values
//! that differ from the defaults, so the file stays as short as the user
//! keeps it.
//!
//! A switch at the top picks which file the rows edit: the user's, or the
//! open folder's `.vireo/settings.json`, which overrides it for that folder.
//! In the folder's scope only the settings a folder may set are listed, and
//! what the folder sets is kept in its file even when it equals a default.

use std::cell::Cell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

use serde_json::{Number, Value};
use vireo_ui::ActiveVireoTheme as _;
use vireo_ui::ScrollGutter as _;
use vireo_ui::form::{
    Button, ButtonKind, FieldSize, IconButton, NumberField, SearchField, Segment, SegmentedControl,
    SelectField, Switch, TextField,
};
use vireo_ui::gpui::assets::IconName as Lucide;
use vireo_ui::gpui::component::input::{InputEvent, InputState, NumberInputEvent, StepAction};
use vireo_ui::gpui::component::scroll::ScrollableElement as _;
use vireo_ui::gpui::component::searchable_list::SearchableListItem;
use vireo_ui::gpui::component::select::{SelectEvent, SelectState};
use vireo_ui::gpui::component::{ActiveTheme as _, Icon, Sizable as _, Theme, h_flex, v_flex};
use vireo_ui::gpui::prelude::FluentBuilder as _;
use vireo_ui::gpui::{
    Action, AnyElement, App, AppContext as _, Context, Div, Entity, EventEmitter, FocusHandle,
    Focusable, FontWeight, InteractiveElement as _, IntoElement, KeyDownEvent, ParentElement as _,
    Render, SharedString, StatefulInteractiveElement as _, Styled, Subscription, Task, Window,
    canvas, div,
};
use vireo_ui::tip::{Tip, Tipped};

use crate::actions::{
    ClearCommandHistory, ExportSettings, ImportSettings, OpenFolderSettingsJson,
    OpenKeybindingsFile, OpenSettingsJson, ResetDismissedNotices, ResetSettings, SelectIconTheme,
    SelectTheme, ShowKeybindings,
};
use crate::ghost;
use crate::settings::catalogue::{
    CATALOGUE, FolderList, Kind, Scope, Section, SettingSpec, groups, matches_query,
};
use crate::settings::document::default_of;
use crate::settings::extension;
use crate::settings::ligatures::FontLigatures;

pub(crate) mod controls;
mod file_state;
mod registries;
mod trusted;

use controls::{
    CONTROL_WIDTH, Fit, RAIL_WIDTH, SettingRow, empty_state, folder_badge, group_card, group_title,
    nav_item, note_row, page_header, rail_item,
};
pub(crate) use file_state::Target;
use file_state::{FileState, Notice};
use registries::{RegistriesEditor, RegistriesEvent};
use trusted::{TrustedFoldersEditor, TrustedFoldersEvent};
use vireo_ui::zoom::{unscale, zoomed};

/// Pause after the last keystroke in a field before it is written.
const WRITE_DELAY: Duration = Duration::from_millis(400);

/// How often the file is looked at for changes made by other programs.
const POLL_INTERVAL: Duration = Duration::from_secs(1);

const NAV_WIDTH: f32 = 200.0;
const ROW_TEXT: f32 = 13.0;

/// Widest the content of a page grows, so rows stay readable on big windows.
pub(crate) const CONTENT_WIDTH: f32 = 816.0;

/// What the view tells the workspace.
pub(crate) enum SettingsEvent {
    /// The file was written with this text; apply it.
    Written {
        /// Which file it is.
        target: Target,
        /// What it holds now.
        text: String,
    },
    /// The page shown or the search typed changed, which is another place to go back to.
    Moved,
}

/// The pages of the section list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Page {
    Section(Section),
    Appearance,
    Keyboard,
    /// The settings extensions declare.
    Extensions,
    /// Taking the settings to another machine, and starting over.
    Profile,
}

impl Default for Page {
    /// The page the settings open on.
    fn default() -> Self {
        Self::Section(Section::Editor)
    }
}

impl Page {
    const ALL: [Self; 19] = [
        Self::Section(Section::Editor),
        Self::Section(Section::Files),
        Self::Section(Section::Format),
        Self::Section(Section::Terminal),
        Self::Section(Section::Tasks),
        Self::Section(Section::Git),
        Self::Section(Section::Window),
        Self::Section(Section::Workbench),
        Self::Section(Section::LocalHistory),
        Self::Section(Section::Search),
        Self::Section(Section::Requests),
        Self::Section(Section::Update),
        Self::Section(Section::Gallery),
        Self::Section(Section::Emmet),
        Self::Section(Section::Security),
        Self::Appearance,
        Self::Keyboard,
        Self::Extensions,
        Self::Profile,
    ];

    /// Whether the page has anything to show in the file `target`.
    fn is_listed_in(self, target: Target) -> bool {
        !Group::of(self, target).is_empty()
    }

    /// What names the page in the history of places, and in the state file.
    pub(crate) fn key(self) -> &'static str {
        match self {
            Self::Section(section) => section.key(),
            Self::Appearance => "appearance",
            Self::Keyboard => "keyboard",
            Self::Extensions => "extensions",
            Self::Profile => "profile",
        }
    }

    /// The page that `key` names, when there is one.
    pub(crate) fn from_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|page| page.key() == key)
    }

    pub(crate) fn title(self) -> &'static str {
        match self {
            Self::Section(section) => section.title(),
            Self::Appearance => "Appearance",
            Self::Keyboard => "Keyboard",
            Self::Extensions => "Extensions",
            Self::Profile => "Import & Export",
        }
    }

    /// One line telling what the page covers.
    fn summary(self) -> &'static str {
        match self {
            Self::Section(section) => section.summary(),
            Self::Appearance => "Colors of the window and the editor.",
            Self::Keyboard => "The keys of every command, and how to change them.",
            Self::Extensions => "What the installed extensions let you adjust.",
            Self::Profile => "Take your settings to another machine, or start over.",
        }
    }

    fn icon(self) -> Lucide {
        match self {
            Self::Section(Section::Editor) => Lucide::Code,
            Self::Section(Section::Files) => Lucide::FileText,
            Self::Section(Section::Format) => Lucide::WandSparkles,
            Self::Section(Section::Terminal) => Lucide::SquareTerminal,
            Self::Section(Section::Tasks) => Lucide::Hammer,
            Self::Section(Section::Git) => Lucide::GitBranch,
            Self::Section(Section::Window) => Lucide::AppWindow,
            Self::Section(Section::Workbench) => Lucide::PanelTop,
            Self::Section(Section::LocalHistory) => Lucide::FileClock,
            Self::Section(Section::Search) => Lucide::Search,
            Self::Section(Section::Requests) => Lucide::SendHorizontal,
            Self::Section(Section::Update) => Lucide::CloudDownload,
            Self::Section(Section::Gallery) => Lucide::Blocks,
            Self::Section(Section::Emmet) => Lucide::Zap,
            Self::Section(Section::Security) => Lucide::ShieldCheck,
            Self::Appearance => Lucide::Palette,
            Self::Keyboard => Lucide::Keyboard,
            Self::Extensions => Lucide::Plug,
            Self::Profile => Lucide::Import,
        }
    }
}

/// A row that opens something else instead of holding a value.
struct Link {
    page: Page,
    title: &'static str,
    description: &'static str,
    button: &'static str,
    action: fn() -> Box<dyn Action>,
    /// The current choice, shown beside the button.
    current: Option<fn(&App) -> Option<String>>,
}

const LINKS: &[Link] = &[
    Link {
        page: Page::Appearance,
        title: "Color Theme",
        description: "Colors of the window and the editor; each is previewed as you choose.",
        button: "Select Theme…",
        action: || Box::new(SelectTheme),
        current: Some(vireo_ui::active_theme_name),
    },
    Link {
        page: Page::Appearance,
        title: "File Icon Theme",
        description: "The icons of files and folders in the tree, the tabs and the lists; each is previewed as you choose.",
        button: "Select Icon Theme…",
        action: || Box::new(SelectIconTheme),
        current: Some(vireo_ui::active_icon_theme_name),
    },
    Link {
        page: Page::Keyboard,
        title: "Keyboard Shortcuts",
        description: "Search the keys of every command, or press keys to see what they do, and change them.",
        button: "Open Shortcuts",
        action: || Box::new(ShowKeybindings),
        current: None,
    },
    Link {
        page: Page::Keyboard,
        title: "Keyboard Shortcuts File",
        description: "Edit keybindings.json directly to rebind or free keys.",
        button: "Open File",
        action: || Box::new(OpenKeybindingsFile),
        current: None,
    },
    Link {
        page: Page::Profile,
        title: "Export Settings",
        description: "Save your settings, shortcuts, snippets and themes in one profile file to use on another machine.",
        button: "Export…",
        action: || Box::new(ExportSettings),
        current: None,
    },
    Link {
        page: Page::Profile,
        title: "Import Settings",
        description: "Take the parts you choose from a profile file, after seeing what each would change. Your current setup is backed up first.",
        button: "Import…",
        action: || Box::new(ImportSettings),
        current: None,
    },
    Link {
        page: Page::Profile,
        title: "Reset Settings to Default",
        description: "Bring the parts you choose back to a fresh install. You can undo it right after.",
        button: "Reset…",
        action: || Box::new(ResetSettings),
        current: None,
    },
    Link {
        page: Page::Profile,
        title: "Command, Tool and File History",
        description: "What the command palette remembers of the commands and tools you run and the files you open, which it offers first. Clearing it starts the ranking over.",
        button: "Clear…",
        action: || Box::new(ClearCommandHistory),
        current: None,
    },
    Link {
        page: Page::Profile,
        title: "Dismissed Notices",
        description: "Notices you turned off with Don't Show Again. Resetting shows each of them again the next time it applies.",
        button: "Reset",
        action: || Box::new(ResetDismissedNotices),
        current: None,
    },
];

/// One row of a page.
#[derive(Clone, Copy)]
enum Row {
    Setting(&'static SettingSpec),
    Link(&'static Link),
}

impl Row {
    fn matches(self, query: &str) -> bool {
        match self {
            Self::Setting(spec) => spec.matches(query),
            Self::Link(link) => matches_query(query, &[link.title, link.description, link.button]),
        }
    }

    fn title(self) -> &'static str {
        match self {
            Self::Setting(spec) => spec.title,
            Self::Link(link) => link.title,
        }
    }
}

/// Rows listed together under one title.
struct Group {
    title: Option<&'static str>,
    rows: Vec<Row>,
}

impl Group {
    /// The groups of `page` that the file `target` has rows for: a folder's
    /// file has no rows for what belongs to the window, nor for the links.
    fn of(page: Page, target: Target) -> Vec<Self> {
        let groups = match page {
            Page::Section(section) => groups(section)
                .into_iter()
                .map(|group| Self {
                    title: Some(group.title),
                    rows: group
                        .settings
                        .into_iter()
                        .filter(|spec| target == Target::User || spec.scope.allows_folder())
                        .map(Row::Setting)
                        .collect(),
                })
                .collect(),
            Page::Extensions if target == Target::User => extension::entries()
                .into_iter()
                .map(|entries| Self {
                    title: Some(entries.name),
                    rows: entries.specs.iter().copied().map(Row::Setting).collect(),
                })
                .collect(),
            Page::Extensions => Vec::new(),
            _ => vec![Self {
                title: None,
                rows: LINKS
                    .iter()
                    .filter(|link| link.page == page && target == Target::User)
                    .map(Row::Link)
                    .collect(),
            }],
        };
        groups
            .into_iter()
            .filter(|group| !group.rows.is_empty())
            .collect()
    }
}

/// What to list: the groups of `page`, or with a search every matching row
/// of every page, one untitled group per page.
fn listing(page: Page, query: &str, target: Target) -> Vec<(Page, Vec<Group>)> {
    if query.trim().is_empty() {
        return vec![(page, Group::of(page, target))];
    }
    Page::ALL
        .into_iter()
        .filter_map(|page| {
            let rows: Vec<Row> = Group::of(page, target)
                .into_iter()
                .flat_map(|group| group.rows)
                .filter(|row| row.matches(query))
                .collect();
            (!rows.is_empty()).then(|| (page, vec![Group { title: None, rows }]))
        })
        .collect()
}

/// The titles of the rows `listed` holds, in the order they are listed.
fn titles_of(listed: &[(Page, Vec<Group>)]) -> impl Iterator<Item = &'static str> + '_ {
    listed
        .iter()
        .flat_map(|(_, groups)| groups)
        .flat_map(|group| &group.rows)
        .map(|row| row.title())
}

/// One entry of a dropdown.
#[derive(Clone)]
struct Choice {
    value: &'static str,
    label: &'static str,
}

impl SearchableListItem for Choice {
    type Value = &'static str;

    fn title(&self) -> SharedString {
        self.label.into()
    }

    fn value(&self) -> &Self::Value {
        &self.value
    }
}

/// Parses `text` as a number of the range a setting accepts.
fn parse_number(text: &str, min: f64, max: f64, whole: bool) -> Result<f64, String> {
    let range = format!(
        "Enter {} from {} to {}.",
        if whole { "a whole number" } else { "a number" },
        format_number(min),
        format_number(max)
    );
    let number: f64 = text.trim().parse().map_err(|_| range.clone())?;
    if !number.is_finite() || !(min..=max).contains(&number) || (whole && number.fract() != 0.0) {
        return Err(range);
    }
    Ok(number)
}

/// A number as typed, without float noise: `14`, `1.4`.
fn format_number(number: f64) -> String {
    ((number * 100.0).round() / 100.0).to_string()
}

/// A number as it is written to the file.
#[expect(
    clippy::cast_possible_truncation,
    reason = "whole settings are small and range checked"
)]
fn number_value(number: f64, whole: bool) -> Value {
    if whole {
        Value::from(number.round() as i64)
    } else {
        Number::from_f64(number).map_or(Value::Null, Value::Number)
    }
}

/// What the field of a ligatures setting says for `value`: `on`, `off` or the features.
fn ligatures_text(value: &Value) -> String {
    serde_json::from_value::<FontLigatures>(value.clone())
        .map(|ligatures| ligatures.field_text())
        .unwrap_or_default()
}

/// Whether a numeric setting holds whole numbers.
fn is_whole(spec: &SettingSpec) -> bool {
    default_of(spec.key).is_some_and(|default| !default.is_f64())
}

/// The settings tab.
pub(crate) struct SettingsView {
    user: FileState,
    folder: FileState,
    /// The file the rows edit.
    target: Target,
    /// The open folder, when it is on this machine.
    folder_root: Option<PathBuf>,
    page: Page,
    query: Entity<InputState>,
    inputs: HashMap<&'static str, Entity<InputState>>,
    selects: HashMap<&'static str, Entity<SelectState<Vec<Choice>>>>,
    /// The list that edits the registries of the gallery, which looks at them as it is shown.
    registries: Entity<RegistriesEditor>,
    /// The list that edits the folders the user trusts.
    trusted_folders: Entity<TrustedFoldersEditor>,
    /// The list of the folders the user chose to keep restricted.
    kept_restricted: Entity<TrustedFoldersEditor>,
    /// Why what is typed in a field was not accepted, by key.
    errors: HashMap<&'static str, String>,
    /// Focus handles of the reset buttons' holders, by key.
    resets: HashMap<&'static str, FocusHandle>,
    /// Changes not yet written.
    write_pending: bool,
    write: Task<()>,
    focus_handle: FocusHandle,
    /// The width the tab was drawn at last, which decides what it gives up.
    width: Rc<Cell<f32>>,
    _poll: Task<()>,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<SettingsEvent> for SettingsView {}

impl Focusable for SettingsView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl SettingsView {
    pub(crate) fn new(
        folder_root: Option<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let query = cx.new(|cx| InputState::new(window, cx).placeholder("Search settings"));
        let mut subscriptions = vec![cx.subscribe(&query, |this, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                this.suggest_title(cx);
                cx.emit(SettingsEvent::Moved);
                cx.notify();
            }
        })];
        let mut inputs = HashMap::new();
        let mut selects = HashMap::new();
        let mut resets = HashMap::new();
        for spec in CATALOGUE.iter().chain(extension::specs()) {
            resets.insert(spec.key, cx.focus_handle());
            match spec.kind {
                Kind::Text { .. } | Kind::Number { .. } | Kind::Ligatures => {
                    let placeholder = match spec.kind {
                        Kind::Text { placeholder } => placeholder,
                        Kind::Ligatures => "on",
                        _ => "",
                    };
                    let input = cx.new(|cx| InputState::new(window, cx).placeholder(placeholder));
                    subscriptions.push(cx.subscribe_in(
                        &input,
                        window,
                        move |this, input, event: &InputEvent, window, cx| {
                            this.input_event(spec, input, event, window, cx);
                        },
                    ));
                    subscriptions.push(cx.subscribe_in(
                        &input,
                        window,
                        move |this, input, event: &NumberInputEvent, window, cx| {
                            let NumberInputEvent::Step(action) = event;
                            this.step(spec, *action, input, window, cx);
                        },
                    ));
                    inputs.insert(spec.key, input);
                }
                Kind::Enum(choices) => {
                    let items = choices
                        .iter()
                        .map(|&(value, label)| Choice { value, label })
                        .collect::<Vec<_>>();
                    let select = cx.new(|cx| SelectState::new(items, None, window, cx));
                    subscriptions.push(cx.subscribe_in(
                        &select,
                        window,
                        move |this, _, event: &SelectEvent<Vec<Choice>>, window, cx| {
                            let SelectEvent::Confirm(Some(value)) = event else {
                                return;
                            };
                            this.commit(
                                spec,
                                &Value::String((*value).to_owned()),
                                true,
                                window,
                                cx,
                            );
                        },
                    ));
                    selects.insert(spec.key, select);
                }
                Kind::Bool | Kind::Registries | Kind::Folders(_) => {}
            }
        }
        let registries = Self::registries_list(&mut subscriptions, window, cx);
        let (trusted_folders, kept_restricted) = Self::folder_lists(&mut subscriptions, window, cx);
        let poll = cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor().timer(POLL_INTERVAL).await;
                if this.update_in(cx, SettingsView::poll).is_err() {
                    break;
                }
            }
        });
        let mut this = Self {
            user: FileState::new(Target::User),
            folder: FileState::new(Target::Folder),
            target: Target::User,
            folder_root,
            page: Page::default(),
            query,
            inputs,
            selects,
            registries,
            trusted_folders,
            kept_restricted,
            errors: HashMap::new(),
            resets,
            write_pending: false,
            write: Task::ready(()),
            focus_handle: cx.focus_handle(),
            width: Rc::new(Cell::new(0.0)),
            _poll: poll,
            _subscriptions: subscriptions,
        };
        this.reload(window, cx);
        this
    }

    /// The list that edits the registries of the gallery, whose changes are written to the
    /// setting.
    fn registries_list(
        subscriptions: &mut Vec<Subscription>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<RegistriesEditor> {
        let registries = cx.new(|cx| RegistriesEditor::new(window, cx));
        subscriptions.push(cx.subscribe_in(
            &registries,
            window,
            |this, _, event: &RegistriesEvent, window, cx| {
                let RegistriesEvent::Changed(text) = event;
                if let Some(spec) = crate::settings::catalogue::spec("gallery.registries") {
                    this.commit(spec, &Value::String(text.clone()), true, window, cx);
                }
            },
        ));
        registries
    }

    /// The lists that edit the folders the user trusts and the ones kept restricted.
    fn folder_lists(
        subscriptions: &mut Vec<Subscription>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> (Entity<TrustedFoldersEditor>, Entity<TrustedFoldersEditor>) {
        (
            Self::folders_list(
                FolderList::Trusted,
                "security.trusted_folders",
                subscriptions,
                window,
                cx,
            ),
            Self::folders_list(
                FolderList::KeptRestricted,
                "security.kept_restricted",
                subscriptions,
                window,
                cx,
            ),
        )
    }

    /// The list that edits the folders of the setting `key`, whose changes are written to it.
    fn folders_list(
        kind: FolderList,
        key: &'static str,
        subscriptions: &mut Vec<Subscription>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<TrustedFoldersEditor> {
        let folders = cx.new(|_| TrustedFoldersEditor::new(kind));
        subscriptions.push(cx.subscribe_in(
            &folders,
            window,
            move |this, _, event: &TrustedFoldersEvent, window, cx| {
                let TrustedFoldersEvent::Changed(list) = event;
                if let Some(spec) = crate::settings::catalogue::spec(key) {
                    this.commit(spec, &Value::from(list.clone()), true, window, cx);
                }
            },
        ));
        folders
    }

    /// Suggests in the search field the rest of the title of the first setting it lists that
    /// what is typed begins.
    fn suggest_title(&self, cx: &mut Context<Self>) {
        let typed = self.query.read(cx).value().to_string();
        let listed = listing(self.page, &typed, self.target);
        ghost::show(&self.query, ghost::complete(&typed, titles_of(&listed)), cx);
    }

    /// Moves the cursor into the search field.
    pub(crate) fn focus_search(&self, window: &mut Window, cx: &mut Context<Self>) {
        let handle = self.query.read(cx).focus_handle(cx);
        window.focus(&handle, cx);
    }

    /// Tells whether an editor tab holds unsaved changes to the user's file
    /// or the folder's; they would be overwritten, so the controls wait.
    pub(crate) fn set_json_unsaved(&mut self, user: bool, folder: bool, cx: &mut Context<Self>) {
        if self.user.unsaved != user || self.folder.unsaved != folder {
            self.user.unsaved = user;
            self.folder.unsaved = folder;
            cx.notify();
        }
    }

    /// Tells which folder is open, if it is on this machine, as the folder's
    /// settings file is in it.
    pub(crate) fn set_folder(
        &mut self,
        root: Option<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.folder_root == root {
            return;
        }
        self.flush(cx);
        self.folder_root = root;
        self.folder = FileState::new(Target::Folder);
        if self.folder_root.is_none() {
            self.target = Target::User;
            self.keep_page_listed();
        }
        self.reload(window, cx);
    }

    /// Reads both files again, as after one was saved from an editor.
    pub(crate) fn reload(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        for target in Target::ALL {
            let text = target.read(self.folder_root.as_deref());
            self.load(target, text);
        }
        self.errors.clear();
        self.sync_controls(window, cx);
        cx.notify();
    }

    /// Writes changes still waiting for their pause to end; returns the
    /// file and the text written, if any.
    pub(crate) fn flush(&mut self, cx: &mut Context<Self>) -> Option<(Target, String)> {
        if !std::mem::take(&mut self.write_pending) {
            return None;
        }
        self.write = Task::ready(());
        let target = self.target;
        let path = target.path(self.folder_root.as_deref())?;
        let written = self.state_mut(target).write(target, &path);
        if let Some(text) = &written {
            cx.emit(SettingsEvent::Written {
                target,
                text: text.clone(),
            });
        }
        cx.notify();
        written.map(|text| (target, text))
    }

    /// Picks up changes other programs made to the files.
    fn poll(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut changed = false;
        for target in Target::ALL {
            let text = target.read(self.folder_root.as_deref());
            let writing = self.write_pending && target == self.target;
            if text != self.state(target).known && !writing {
                self.load(target, text);
                changed = true;
            }
        }
        if changed {
            self.errors.clear();
            self.sync_controls(window, cx);
            cx.notify();
        }
    }

    fn state(&self, target: Target) -> &FileState {
        match target {
            Target::User => &self.user,
            Target::Folder => &self.folder,
        }
    }

    fn state_mut(&mut self, target: Target) -> &mut FileState {
        match target {
            Target::User => &mut self.user,
            Target::Folder => &mut self.folder,
        }
    }

    fn load(&mut self, target: Target, text: Option<String>) {
        self.state_mut(target).load(target, text);
    }

    fn notice(&self) -> Option<Notice> {
        self.state(self.target).notice()
    }

    /// The value `spec` has in the file being edited: the folder's file
    /// gives what it sets, and what it does not set is the user's.
    fn value_of(&self, spec: &SettingSpec) -> Value {
        match self.target {
            Target::User => self.user.document.value(spec),
            Target::Folder => self
                .folder
                .document
                .explicit(spec)
                .cloned()
                .unwrap_or_else(|| self.user.document.value(spec)),
        }
    }

    /// Whether the file being edited sets `spec`: to other than the default
    /// in the user's file, at all in the folder's.
    fn is_set(&self, spec: &SettingSpec) -> bool {
        self.state(self.target).document.is_modified(spec)
    }

    /// Whether the open folder sets `spec`, whatever file is edited.
    fn folder_overrides(&self, spec: &SettingSpec) -> bool {
        spec.scope == Scope::Folder && self.folder.document.is_modified(spec)
    }

    /// Switches to the file `target`, once changes still waiting are written.
    fn set_target(&mut self, target: Target, window: &mut Window, cx: &mut Context<Self>) {
        if self.target == target || (target == Target::Folder && self.folder_root.is_none()) {
            return;
        }
        self.flush(cx);
        self.target = target;
        self.errors.clear();
        self.keep_page_listed();
        self.sync_controls(window, cx);
        cx.notify();
    }

    /// Goes to the first page when the one shown has nothing in the file
    /// being edited.
    fn keep_page_listed(&mut self) {
        if !self.page.is_listed_in(self.target) {
            self.page = Page::default();
        }
    }

    /// Shows the values of the file being edited in the fields and
    /// dropdowns.
    fn sync_controls(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        for spec in CATALOGUE.iter().chain(extension::specs()) {
            let value = self.value_of(spec);
            if let Some(input) = self.inputs.get(spec.key) {
                let text = match &value {
                    _ if matches!(spec.kind, Kind::Ligatures) => ligatures_text(&value),
                    Value::String(text) => text.clone(),
                    Value::Number(number) => format_number(number.as_f64().unwrap_or_default()),
                    _ => String::new(),
                };
                input.update(cx, |state, cx| {
                    if state.value() != text.as_str() {
                        state.set_value(text, window, cx);
                    }
                });
            }
            if let (Some(select), Kind::Enum(choices), Some(name)) =
                (self.selects.get(spec.key), spec.kind, value.as_str())
                && let Some(&(chosen, _)) = choices.iter().find(|(choice, _)| *choice == name)
            {
                select.update(cx, |state, cx| {
                    state.set_selected_value(&chosen, window, cx);
                });
            }
        }
    }

    // --- Changing values ---------------------------------------------------

    /// Sets `spec` in the document and writes it, now or after a pause.
    fn commit(
        &mut self,
        spec: &'static SettingSpec,
        value: &Value,
        now: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.notice().is_some_and(|notice| notice.locks()) {
            return;
        }
        let target = self.target;
        self.state_mut(target).document.set(spec, value);
        self.write_pending = true;
        if now {
            self.flush(cx);
        } else {
            self.write = cx.spawn_in(window, async move |this, cx| {
                cx.background_executor().timer(WRITE_DELAY).await;
                let _ = this.update(cx, SettingsView::flush);
            });
        }
        cx.notify();
    }

    fn input_event(
        &mut self,
        spec: &'static SettingSpec,
        input: &Entity<InputState>,
        event: &InputEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            InputEvent::Change => self.typed(spec, input, window, cx),
            InputEvent::PressEnter { .. } => {
                self.flush(cx);
            }
            InputEvent::Blur => {
                self.flush(cx);
                // What was typed was not accepted; show what is in effect.
                if self.errors.remove(spec.key).is_some() {
                    self.sync_controls(window, cx);
                    cx.notify();
                }
            }
            InputEvent::Focus => {}
        }
    }

    fn typed(
        &mut self,
        spec: &'static SettingSpec,
        input: &Entity<InputState>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let text = input.read(cx).value();
        match spec.kind {
            Kind::Number { min, max, .. } => {
                let whole = is_whole(spec);
                match parse_number(&text, min, max, whole) {
                    Ok(number) => {
                        self.errors.remove(spec.key);
                        self.commit(spec, &number_value(number, whole), false, window, cx);
                    }
                    Err(message) => {
                        self.errors.insert(spec.key, message);
                        cx.notify();
                    }
                }
            }
            Kind::Ligatures => match FontLigatures::from_field(&text) {
                Ok(ligatures) => {
                    self.errors.remove(spec.key);
                    let value = serde_json::to_value(&ligatures).unwrap_or(Value::Null);
                    self.commit(spec, &value, false, window, cx);
                }
                Err(message) => {
                    self.errors.insert(spec.key, message);
                    cx.notify();
                }
            },
            _ => self.commit(
                spec,
                &Value::String(text.trim().to_owned()),
                false,
                window,
                cx,
            ),
        }
    }

    /// The stepper buttons and arrow keys of a number field.
    fn step(
        &mut self,
        spec: &'static SettingSpec,
        action: StepAction,
        input: &Entity<InputState>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Kind::Number { min, max, step } = spec.kind else {
            return;
        };
        let whole = is_whole(spec);
        let current = parse_number(&input.read(cx).value(), min, max, whole)
            .ok()
            .or_else(|| self.value_of(spec).as_f64())
            .unwrap_or(min);
        let next = match action {
            StepAction::Increment => current + step,
            StepAction::Decrement => current - step,
        };
        let next = (next.clamp(min, max) * 100.0).round() / 100.0;
        self.errors.remove(spec.key);
        input.update(cx, |state, cx| {
            state.set_value(format_number(next), window, cx);
        });
        self.commit(spec, &number_value(next, whole), false, window, cx);
    }

    fn reset(&mut self, spec: &'static SettingSpec, window: &mut Window, cx: &mut Context<Self>) {
        if self.notice().is_some_and(|notice| notice.locks()) {
            return;
        }
        let target = self.target;
        self.state_mut(target).document.reset(spec);
        self.errors.remove(spec.key);
        self.write_pending = true;
        self.flush(cx);
        self.sync_controls(window, cx);
        cx.notify();
    }

    fn select_page(&mut self, page: Page, window: &mut Window, cx: &mut Context<Self>) {
        self.show_page(page, "", window, cx);
    }

    /// The page shown and what was typed in the search field: where the user is in the settings.
    pub(crate) fn place(&self, cx: &App) -> (Page, String) {
        (self.page, self.query.read(cx).value().to_string())
    }

    /// Shows `page` with `search` typed in the search field, as the user left them.
    pub(crate) fn show_page(
        &mut self,
        page: Page,
        search: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.page = page;
        self.keep_page_listed();
        self.query
            .update(cx, |state, cx| state.set_value(search, window, cx));
        cx.emit(SettingsEvent::Moved);
        cx.notify();
    }

    // --- Rendering ---------------------------------------------------------

    /// What the tab gives up at the width it was last drawn at.
    fn fit(&self) -> Fit {
        Fit::of(unscale(self.width.get()))
    }

    /// Measures the tab as it is drawn, and draws it again when its width
    /// has changed, as the layout depends on it.
    fn measure(&self, cx: &Context<Self>) -> impl IntoElement + use<> {
        let (width, view) = (self.width.clone(), cx.entity().downgrade());
        canvas(
            |_, _, _| (),
            move |bounds, (), _, cx| {
                let now = bounds.size.width.as_f32();
                if (width.get() - now).abs() > 0.5 {
                    let before = Fit::of(unscale(width.get()));
                    width.set(now);
                    // Only a change of fit needs another frame.
                    if before != Fit::of(unscale(now)) {
                        let view = view.clone();
                        cx.defer(move |cx| {
                            let _ = view.update(cx, |_, cx| cx.notify());
                        });
                    }
                }
            },
        )
        .absolute()
        .size_full()
    }

    fn render_nav(&self, fit: Fit, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme().clone();
        let target = self.target;
        // A search lists settings of every page, so no page is the one shown.
        let searching = !self.query.read(cx).value().trim().is_empty();
        let pages = Page::ALL
            .into_iter()
            .enumerate()
            .filter(|(_, page)| page.is_listed_in(target));
        if fit.rail {
            let items = pages.map(|(index, page)| {
                rail_item(
                    ("settings-page", index),
                    page.icon(),
                    page.title(),
                    page == self.page && !searching,
                )
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.select_page(page, window, cx);
                }))
            });
            return v_flex()
                .flex_none()
                .w(zoomed(RAIL_WIDTH))
                .h_full()
                .py_3()
                .gap_1()
                .items_center()
                .bg(theme.sidebar)
                .border_r_1()
                .border_color(theme.border)
                .overflow_y_scrollbar()
                .children(items)
                .into_any_element();
        }
        let items = pages.map(|(index, page)| {
            let select = cx.listener(move |this, _, window, cx| {
                this.select_page(page, window, cx);
            });
            nav_item(
                ("settings-page", index),
                page.icon(),
                page.title(),
                page == self.page && !searching,
                &theme,
            )
            .on_click(select)
            .on_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
                if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                    this.select_page(page, window, cx);
                    cx.stop_propagation();
                }
            }))
        });
        v_flex()
            .flex_none()
            .w(zoomed(NAV_WIDTH))
            .h_full()
            .p_3()
            .gap_0p5()
            .bg(theme.sidebar)
            .border_r_1()
            .border_color(theme.border)
            .child(
                div()
                    .px_2p5()
                    .pt_1()
                    .pb_2()
                    .text_size(zoomed(11.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(theme.muted_foreground)
                    .child("Settings"),
            )
            .children(items)
            .into_any_element()
    }

    fn render_header(&self, fit: Fit, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme().clone();
        let search = SearchField::new("settings-search", &self.query)
            .size(FieldSize::Large)
            .flex_1()
            .text_size(zoomed(ROW_TEXT));
        let target = self.target;
        let (open, open_tip): (fn() -> Box<dyn Action>, _) = match target {
            Target::User => (|| Box::new(OpenSettingsJson), "Open settings.json"),
            Target::Folder => (
                || Box::new(OpenFolderSettingsJson),
                "Open .vireo/settings.json",
            ),
        };
        let open_json = move |_: &_, window: &mut Window, cx: &mut App| {
            window.dispatch_action(open(), cx);
        };
        if fit.stacked {
            // The search and the file button share the first line, and the
            // switch has the one under it.
            return v_flex()
                .flex_none()
                .gap_2()
                .p_3()
                .border_b_1()
                .border_color(theme.border)
                .child(
                    h_flex()
                        .w_full()
                        .gap_2()
                        .items_center()
                        .child(search)
                        .child(
                            IconButton::new("settings-open-json", Lucide::Braces)
                                .size(FieldSize::Large)
                                .tooltip(open_tip)
                                .on_click(open_json),
                        ),
                )
                .child(h_flex().w_full().child(self.render_scope_switch(cx)))
                .into_any_element();
        }
        h_flex()
            .flex_none()
            .h(zoomed(56.0))
            .px_6()
            .justify_center()
            .items_center()
            .border_b_1()
            .border_color(theme.border)
            .child(
                h_flex()
                    .w_full()
                    .max_w(zoomed(CONTENT_WIDTH - 48.0))
                    .gap_3()
                    .items_center()
                    .child(self.render_scope_switch(cx))
                    .child(search)
                    .child(
                        Button::new("settings-open-json", "Open JSON")
                            .kind(ButtonKind::Ghost)
                            .size(FieldSize::Large)
                            .icon(Lucide::Braces)
                            .tooltip(open_tip)
                            .on_click(open_json),
                    ),
            )
            .into_any_element()
    }

    /// The switch between the user's settings and the folder's.
    fn render_scope_switch(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let folder = match &self.folder_root {
            Some(root) => Segment::new("Folder").icon(Lucide::FolderOpen).tooltip(
                Tip::new(folder_name(root))
                    .detail("Settings for this folder only. They override your own."),
            ),
            None => Segment::new("Folder")
                .icon(Lucide::FolderOpen)
                .disabled(true)
                .tooltip(
                    Tip::new("No folder is open")
                        .detail("Open a folder to give it settings of its own."),
                ),
        };
        let user = Segment::new("User").icon(Lucide::User).tooltip(
            Tip::new("Your settings").detail("Used in every folder. Saved in settings.json."),
        );
        SegmentedControl::new("settings-scope", [user, folder])
            .size(FieldSize::Large)
            .selected(
                Target::ALL
                    .iter()
                    .position(|t| *t == self.target)
                    .unwrap_or(0),
            )
            .on_select(cx.listener(|this, index: &usize, window, cx| {
                if let Some(&target) = Target::ALL.get(*index) {
                    this.set_target(target, window, cx);
                }
            }))
    }

    fn render_notice(
        notice: &Notice,
        target: Target,
        fit: Fit,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let (message, button) = match notice {
            Notice::Broken(err) => (
                format!(
                    "{} has a mistake, so it is left as it is. {err}",
                    target.file_name()
                ),
                format!("Open {}", target.file_name()),
            ),
            Notice::Unsaved => (
                format!(
                    "{} has unsaved changes in an editor tab. Save or close it to edit settings here.",
                    target.file_name()
                ),
                format!("Show {}", target.file_name()),
            ),
            Notice::WriteFailed(err) => (
                format!("{} could not be written. {err}", target.file_name()),
                format!("Open {}", target.file_name()),
            ),
        };
        let open = match target {
            Target::User => || -> Box<dyn Action> { Box::new(OpenSettingsJson) },
            Target::Folder => || -> Box<dyn Action> { Box::new(OpenFolderSettingsJson) },
        };
        let warning = Icon::new(Lucide::TriangleAlert)
            .small()
            .text_color(theme.warning);
        let button = Button::new("settings-notice", button)
            .size(FieldSize::Small)
            .on_click(move |_, window, cx| {
                window.dispatch_action(open(), cx);
            });
        let card = if fit.stacked {
            // The button goes under the message, which needs the width.
            v_flex().w_full().gap_2().items_start().child(
                h_flex()
                    .gap_2()
                    .items_start()
                    .child(div().flex_none().pt(zoomed(2.0)).child(warning))
                    .child(div().flex_1().min_w_0().child(message)),
            )
        } else {
            h_flex()
                .w_full()
                .gap_3()
                .items_center()
                .child(warning)
                .child(div().flex_1().min_w_0().child(message))
        };
        h_flex()
            .flex_none()
            .when(fit.stacked, |el| el.px_3().pt_3())
            .when(!fit.stacked, |el| el.px_6().pt_4())
            .justify_center()
            .child(
                card.max_w(zoomed(CONTENT_WIDTH - 48.0))
                    .px_3()
                    .py_2()
                    .rounded(zoomed(8.0))
                    .border_1()
                    .border_color(theme.warning.opacity(0.5))
                    .bg(theme.warning.opacity(0.12))
                    .text_size(zoomed(12.5))
                    .child(button),
            )
    }

    fn render_rows(
        &self,
        locked: bool,
        fit: Fit,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let query = self.query.read(cx).value().to_string();
        let searching = !query.trim().is_empty();
        let listed = listing(self.page, &query, self.target);
        let theme = cx.theme().clone();
        let mut content = v_flex()
            .w_full()
            .max_w(zoomed(CONTENT_WIDTH))
            .when(fit.stacked, Styled::px_3)
            .when(!fit.stacked, Styled::px_6)
            .pb_10()
            .when(!searching, |el| {
                el.child(page_header(self.page.title(), self.page.summary(), &theme))
            })
            .when(self.target == Target::Folder, |el| {
                el.children(self.folder_notes(searching, &theme))
            })
            .when(searching && listed.is_empty(), |el| {
                el.child(empty_state(&query, &theme))
            });
        for (page, groups) in listed {
            if searching {
                content = content.child(group_title(page.title(), &theme));
            }
            for group in groups {
                if let Some(title) = group.title {
                    content = content.child(group_title(title, &theme));
                }
                let count = group.rows.len();
                let rows = group
                    .rows
                    .into_iter()
                    .enumerate()
                    .map(|(index, row)| {
                        // A list wants the whole width, under the words that describe it.
                        let wide =
                            matches!(row, Row::Setting(spec) if matches!(spec.kind, Kind::Registries | Kind::Folders(_)));
                        let row = match row {
                            Row::Setting(spec) => self.setting_row(spec, locked, fit, window, cx),
                            Row::Link(link) => Self::link_row(link, &theme, cx),
                        };
                        row.edges(index == 0, index + 1 == count)
                            .stacked(fit.stacked || wide)
                            .narrow(fit.stacked)
                            .render(&theme)
                    })
                    .collect();
                content = content.child(group_card(rows, &theme));
            }
        }
        div()
            .id("settings-rows")
            .flex_1()
            .min_h_0()
            .scroll_gutter()
            .child(h_flex().w_full().justify_center().child(content))
            .overflow_y_scrollbar()
            .into_any_element()
    }

    /// What to know about editing the folder's file: how it relates to the
    /// user's, and, on the terminal page, what a folder may not set.
    fn folder_notes(&self, searching: bool, theme: &Theme) -> Vec<Div> {
        let mut notes = vec![note_row(
            Lucide::FolderOpen,
            format!(
                "These settings are saved in {} and apply to this folder only. What they leave out keeps its value from your own settings.",
                Target::Folder.file_name()
            ),
            theme,
        )];
        if self.page == Page::Section(Section::Terminal) || searching {
            notes.push(note_row(
                Lucide::ShieldCheck,
                "The shell and its arguments are only set in your own settings. A folder that could choose them could run any program when its terminal opens.",
                theme,
            ));
        }
        notes
    }

    fn setting_row(
        &self,
        spec: &'static SettingSpec,
        locked: bool,
        fit: Fit,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> SettingRow {
        let value = self.value_of(spec);
        let control = self.render_control(spec, &value, locked, fit.stacked, cx);
        let modified = self.is_set(spec);
        let folder = self.target == Target::Folder;
        let reset = modified.then(|| {
            let holder = self.resets.get(spec.key).cloned();
            // Shown while the pointer is over the row or the button has the
            // focus; not while a view around it does, as `in_focus` would.
            let focused = holder
                .as_ref()
                .is_some_and(|handle| handle.contains_focused(window, cx));
            div()
                .when_some(holder, |el, handle| el.track_focus(&handle))
                .when(!focused, Styled::invisible)
                .group_hover(spec.key, Styled::visible)
                .child(
                    IconButton::new(
                        SharedString::from(format!("reset-{}", spec.key)),
                        Lucide::RotateCcw,
                    )
                    .size(FieldSize::Small)
                    .tooltip(if folder {
                        "Reset to Your Setting"
                    } else {
                        "Reset to Default"
                    })
                    .focusable(true)
                    .disabled(locked)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.reset(spec, window, cx);
                    })),
                )
                .into_any_element()
        });
        SettingRow::new(spec.key, spec.title, spec.description, control)
            .key(spec.key)
            .modified(modified)
            .modified_tip(if folder {
                "Set by this folder"
            } else {
                "Changed from the default"
            })
            .badge(
                self.folder_overrides(spec)
                    .then(|| self.folder_badge(spec, cx)),
            )
            .error(self.errors.get(spec.key).cloned())
            .reset(reset)
    }

    /// The mark on a row the folder sets: in the user's file it leads to the
    /// folder's, in the folder's file it only says where the value is from.
    fn folder_badge(&self, spec: &'static SettingSpec, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let id = SharedString::from(format!("folder-badge-{}", spec.key));
        let value = self
            .folder
            .document
            .explicit(spec)
            .map(display_value)
            .unwrap_or_default();
        let badge = folder_badge(id.clone(), &theme);
        if self.target == Target::Folder {
            return Tipped::new(id, "Set by this folder", badge).into_any_element();
        }
        let tip = Tip::new("Overridden by this folder").detail(format!(
            "It is {value} here. Click to edit the folder's setting."
        ));
        let badge = badge.on_click(cx.listener(|this, _, window, cx| {
            this.set_target(Target::Folder, window, cx);
        }));
        Tipped::new(id, tip, badge).into_any_element()
    }

    fn render_control(
        &self,
        spec: &'static SettingSpec,
        value: &Value,
        locked: bool,
        stacked: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = SharedString::from(format!("field-{}", spec.key));
        let invalid = self.errors.contains_key(spec.key);
        match spec.kind {
            Kind::Bool => Switch::new(spec.key, value.as_bool().unwrap_or_default())
                .name(spec.title)
                .disabled(locked)
                .on_change(cx.listener(move |this, checked: &bool, window, cx| {
                    this.commit(spec, &Value::Bool(*checked), true, window, cx);
                }))
                .into_any_element(),
            Kind::Number { .. } => self.inputs.get(spec.key).map_or_else(
                || div().into_any_element(),
                |input| {
                    control_width(NumberField::new(id, spec.title, input), stacked)
                        .invalid(invalid)
                        .disabled(locked)
                        .into_any_element()
                },
            ),
            Kind::Text { .. } | Kind::Ligatures => self.inputs.get(spec.key).map_or_else(
                || div().into_any_element(),
                |input| {
                    control_width(TextField::new(id, input), stacked)
                        .invalid(invalid)
                        .disabled(locked)
                        .into_any_element()
                },
            ),
            Kind::Registries => {
                let text = value.as_str().unwrap_or_default().to_owned();
                self.registries
                    .update(cx, |registries, cx| registries.set_text(&text, cx));
                div()
                    .w_full()
                    .when(locked, |el| el.opacity(0.5))
                    .child(self.registries.clone())
                    .into_any_element()
            }
            Kind::Folders(which) => {
                let list = value
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|path| path.as_str().map(str::to_owned))
                    .collect();
                let editor = match which {
                    FolderList::Trusted => &self.trusted_folders,
                    FolderList::KeptRestricted => &self.kept_restricted,
                };
                editor.update(cx, |folders, cx| folders.set_list(list, cx));
                div()
                    .w_full()
                    .when(locked, |el| el.opacity(0.5))
                    .child(editor.clone())
                    .into_any_element()
            }
            Kind::Enum(_) => self.selects.get(spec.key).map_or_else(
                || div().into_any_element(),
                |select| {
                    control_width(SelectField::new(id, spec.title, select), stacked)
                        .disabled(locked)
                        .into_any_element()
                },
            ),
        }
    }

    fn link_row(link: &'static Link, theme: &Theme, cx: &mut Context<Self>) -> SettingRow {
        let current = link.current.and_then(|current| current(cx));
        let action = link.action;
        let control = h_flex()
            .gap_3()
            .items_center()
            .when_some(current, |el, name| {
                el.child(
                    div()
                        .text_size(zoomed(12.0))
                        .text_color(theme.muted_foreground)
                        .child(name),
                )
            })
            .child(
                Button::new(link.title, link.button).on_click(move |_, window, cx| {
                    window.dispatch_action(action(), cx);
                }),
            )
            .into_any_element();
        SettingRow::new(link.title, link.title, link.description, control)
    }
}

/// `field` as wide as the column of controls, or as the room there is when
/// the rows are stacked.
fn control_width<T: Styled>(field: T, stacked: bool) -> T {
    if stacked {
        field.w_full()
    } else {
        field.w(zoomed(CONTROL_WIDTH))
    }
}

/// The name of the folder at `root`, as the last part of its path.
fn folder_name(root: &Path) -> String {
    root.file_name().map_or_else(
        || root.display().to_string(),
        |name| name.to_string_lossy().into_owned(),
    )
}

/// A value as a person writes it: text without its quotes.
fn display_value(value: &Value) -> String {
    match value {
        Value::String(text) if text.is_empty() => "empty".to_owned(),
        Value::String(text) => text.clone(),
        other => other.to_string(),
    }
}

impl Render for SettingsView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let notice = self.notice();
        let locked = notice.as_ref().is_some_and(Notice::locks);
        let background = vireo_ui::color(cx.vireo_theme().colors.editor_background);
        let fit = self.fit();
        let nav = self.render_nav(fit, cx);
        let header = self.render_header(fit, cx);
        let banner = notice.map(|notice| Self::render_notice(&notice, self.target, fit, cx));
        let rows = self.render_rows(locked, fit, window, cx);
        h_flex()
            .id("settings-view")
            .key_context("SettingsView")
            .track_focus(&self.focus_handle)
            .relative()
            .size_full()
            .bg(background)
            .child(self.measure(cx))
            .child(nav)
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .child(header)
                    .children(banner)
                    .child(rows),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn keys(groups: &[Group]) -> Vec<&'static str> {
        groups
            .iter()
            .flat_map(|group| &group.rows)
            .map(|row| match row {
                Row::Setting(spec) => spec.key,
                Row::Link(link) => link.title,
            })
            .collect()
    }

    #[test]
    fn a_page_lists_its_own_rows() {
        let listed = listing(Page::Section(Section::Files), "", Target::User);
        assert_eq!(listed.len(), 1);
        assert_eq!(
            keys(&listed[0].1),
            [
                "files.auto_save",
                "files.auto_save_delay",
                "files.trim_trailing_whitespace",
                "files.insert_final_newline",
                "files.format_on_save",
                "files.env_censor"
            ]
        );
        let keyboard = listing(Page::Keyboard, "   ", Target::User);
        assert_eq!(
            keys(&keyboard[0].1),
            ["Keyboard Shortcuts", "Keyboard Shortcuts File"]
        );
    }

    #[test]
    fn a_search_suggests_the_rest_of_the_first_title_it_begins() {
        let page = Page::Section(Section::Window);
        let suggest = |typed: &str| {
            let listed = listing(page, typed, Target::User);
            ghost::complete(typed, titles_of(&listed))
        };
        assert_eq!(suggest("color th").as_deref(), Some("eme"));
        assert_eq!(suggest("word w").as_deref(), Some("rap"));
        assert_eq!(suggest("zzzz"), None);
        assert_eq!(suggest(""), None);
    }

    #[test]
    fn a_page_lists_titled_groups_and_a_search_does_not() {
        let editor = listing(Page::Section(Section::Editor), "", Target::User);
        let titles: Vec<_> = editor[0].1.iter().map(|group| group.title).collect();
        assert_eq!(titles.first(), Some(&Some("Font")));
        assert!(titles.iter().all(Option::is_some));
        let keyboard = listing(Page::Keyboard, "", Target::User);
        assert_eq!(keyboard[0].1.len(), 1);
        assert_eq!(keyboard[0].1[0].title, None);

        let found = listing(Page::Section(Section::Editor), "cursor", Target::User);
        assert!(found.iter().all(|(_, groups)| groups.len() == 1));
        assert!(found.iter().all(|(_, groups)| groups[0].title.is_none()));
    }

    #[test]
    fn a_search_spans_every_page_and_drops_empty_ones() {
        let listed = listing(Page::Section(Section::Window), "word wrap", Target::User);
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].0, Page::Section(Section::Editor));
        assert_eq!(keys(&listed[0].1), ["editor.word_wrap"]);

        let listed = listing(Page::Section(Section::Window), "color theme", Target::User);
        assert_eq!(listed.len(), 1);
        assert_eq!(keys(&listed[0].1), ["Color Theme"]);

        let listed = listing(Page::Section(Section::Window), "save", Target::User);
        let pages: Vec<_> = listed.iter().map(|(page, _)| *page).collect();
        assert!(pages.contains(&Page::Section(Section::Files)));
        assert!(listing(Page::Appearance, "no such setting", Target::User).is_empty());
    }

    #[test]
    fn the_folders_file_lists_only_what_a_folder_may_set() {
        let folder = |page| Group::of(page, Target::Folder);
        // The window's own settings and the links have no page there.
        for page in [
            Page::Section(Section::Window),
            Page::Appearance,
            Page::Keyboard,
            Page::Profile,
        ] {
            assert!(folder(page).is_empty(), "{}", page.title());
            assert!(!page.is_listed_in(Target::Folder));
            assert!(page.is_listed_in(Target::User));
        }
        // Of the workbench's, only the accent color goes with the folder.
        let workbench = folder(Page::Section(Section::Workbench));
        assert_eq!(keys(&workbench), ["workbench.accent_color"]);
        assert!(Page::Section(Section::Workbench).is_listed_in(Target::Folder));
        // The terminal's shell is left to the user, the rest is not.
        let terminal = folder(Page::Section(Section::Terminal));
        let listed = keys(&terminal);
        assert!(!listed.contains(&"terminal.shell"));
        assert!(listed.contains(&"terminal.scrollback"));
        // The user's file lists every setting of the catalogue.
        let every: usize = Page::ALL
            .into_iter()
            .flat_map(|page| Group::of(page, Target::User))
            .flat_map(|group| group.rows)
            .filter(|row| matches!(row, Row::Setting(_)))
            .count();
        assert_eq!(every, CATALOGUE.len());
    }

    #[test]
    fn a_search_in_the_folders_file_skips_what_it_cannot_set() {
        assert!(
            listing(Page::Section(Section::Editor), "zoom", Target::Folder)
                .iter()
                .all(|(_, groups)| !keys(groups).contains(&"window.zoom"))
        );
        let user = listing(Page::Section(Section::Editor), "zoom", Target::User);
        assert!(
            user.iter()
                .any(|(_, groups)| keys(groups).contains(&"window.zoom"))
        );
        assert!(
            listing(
                Page::Section(Section::Editor),
                "color theme",
                Target::Folder
            )
            .is_empty()
        );
    }

    #[test]
    fn values_are_shown_as_a_person_writes_them() {
        assert_eq!(display_value(&serde_json::json!("on")), "on");
        assert_eq!(display_value(&serde_json::json!("")), "empty");
        assert_eq!(display_value(&serde_json::json!(4)), "4");
        assert_eq!(display_value(&serde_json::json!(false)), "false");
        assert_eq!(folder_name(Path::new("/work/project")), "project");
    }

    #[test]
    fn numbers_are_checked_against_their_range() {
        assert_eq!(parse_number(" 12 ", 1.0, 16.0, true), Ok(12.0));
        assert_eq!(parse_number("1.4", 0.0, 4.0, false), Ok(1.4));
        assert!(parse_number("0", 1.0, 16.0, true).is_err());
        assert!(parse_number("17", 1.0, 16.0, true).is_err());
        assert!(parse_number("2.5", 1.0, 16.0, true).is_err());
        assert!(parse_number("", 1.0, 16.0, true).is_err());
        assert!(parse_number("abc", 1.0, 16.0, true).is_err());
        assert!(parse_number("NaN", 0.0, 4.0, false).is_err());
        let message = parse_number("99", 1.0, 16.0, true).expect_err("out of range");
        assert_eq!(message, "Enter a whole number from 1 to 16.");
    }

    #[test]
    fn numbers_show_without_float_noise() {
        assert_eq!(format_number(14.0), "14");
        assert_eq!(format_number(0.1 + 0.2), "0.3");
        assert_eq!(format_number(1.4), "1.4");
    }

    #[test]
    fn whole_settings_are_the_ones_with_whole_defaults() {
        let tab_size = CATALOGUE.iter().find(|spec| spec.key == "editor.tab_size");
        let font_size = CATALOGUE.iter().find(|spec| spec.key == "editor.font_size");
        assert!(tab_size.is_some_and(is_whole));
        assert!(font_size.is_some_and(|spec| !is_whole(spec)));
        assert_eq!(number_value(4.0, true), serde_json::json!(4));
        assert_eq!(number_value(1.4, false), serde_json::json!(1.4));
    }
}
