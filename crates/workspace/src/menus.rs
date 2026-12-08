//! The menus of the title bar, as one declarative list.
//!
//! Adding a command to a menu is one line in [`GROUPS`]: its label and the
//! action it dispatches, with the condition it needs ([`When`]) and the setting
//! it shows as a checkmark ([`Mark`]) if it has any. The keys beside each
//! command come from the keymap, so a rebinding shows at once. A test checks
//! that every action in the list is registered.

use std::path::{Path, PathBuf};
use std::rc::Rc;

use vireo_editor_view::actions as editor;
use vireo_ui::gpui::{Action, App, Window};
use vireo_ui::menu::{Build, Menu, MenuItem, Title};

use crate::actions::{
    AddFolderToWorkspace, AddLaunchConfiguration, AddWatchExpression, CheckForUpdates,
    ChooseAccent, ClearAllBookmarks, ClearFileBookmarks, CloneRepository, CloseAllTabs,
    CloseBottomPanel, CloseFolder, CloseTab, CloseWindow, CommandPalette, CompareActiveFileWith,
    ConfigureLaunch, ConfigureSnippets, ConfigureTasks, ConnectToHost, EditBookmarkLabel, Exit,
    ExplainError, FocusTerminal, GoToBookmark, GoToFile, GoToLine, GoToSymbolInFile,
    GoToSymbolInWorkspace, NavigateBack, NavigateForward, NewBrowserTab, NewFile, NewRequestTab,
    NewTerminal, NewWindow, NextBookmark, NextProblem, NextTab, Open, OpenExtensionsFolder,
    OpenFolder, OpenFolderInNewWindow, OpenFolderSettingsJson, OpenInBrowser, OpenSettings,
    OpenSettingsJson, OpenWorkspaceFile, PauseDebugging, PreviousBookmark, PreviousProblem,
    PreviousTab, ReloadExtensions, RemoveAllBreakpoints, RemoveFolderFromWorkspace, ResetZoom,
    RestartDebugging, RestartTask, RestartToUpdate, RunAllTests, RunBuildTask, RunFailedTests,
    RunTask, RunTestTask, Save, SaveAll, SaveAs, SaveWorkspaceAs, SelectIconTheme, SelectTheme,
    ShowAbout, ShowBookmarks, ShowDebug, ShowExplorer, ShowKeybindings, ShowOnboarding,
    ShowReplace, ShowRequests, ShowScratchpad, ShowSearch, ShowSourceControl, ShowTaskOutput,
    ShowTesting, StartDebugging, StepInto, StepOut, StepOver, StopDebugging, SwitchWindow,
    TerminateTask, ToggleAutoSave, ToggleBookmark, ToggleBreadcrumbs, ToggleBreakpoint,
    ToggleDebugConsole, ToggleInlayHints, ToggleMaximizedPanel, ToggleMinimap,
    TogglePerformanceOverlay, TogglePreview, ToggleProblems, ToggleSidebar, ToggleStickyScroll,
    ToggleTerminal, ToggleWordWrap, ZoomIn, ZoomOut,
};
use crate::actions::{
    ClearCommandHistory, ExportSettings, ImportSettings, ResetDismissedNotices, ResetSettings,
};
use crate::actions::{
    DevelopExtension, ExportRemoteConnections, ImportRemoteConnections, InstallExtensionFromFile,
    InstallExtensionFromFolder, NewExtension, NewRemoteConnection, RemoteDisconnect,
    RemoteOpenFolder, RemoteReconnect, ShowExtensions, ShowRemote,
};
use crate::group_actions::{CloseGroup, JoinAllGroups, SplitDown, SplitRight};
use crate::settings::{AutoSave, Settings};
use crate::workspace_file::{is_workspace_file, name_of};

/// What a command needs before it can be chosen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum When {
    /// Always.
    Always,
    /// A text file is the tab in view.
    Editor,
    /// Any tab is in view, such as settings.
    Tab,
    /// A folder is open.
    Folder,
    /// A file has changes that are not saved.
    Unsaved,
    /// A task is running.
    Task,
    /// An update is downloaded and waits for a restart.
    Update,
    /// A program is being debugged.
    Debugging,
    /// A folder on a remote host is open.
    Remote,
}

/// A setting a command turns on and off, which shows as a checkmark.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Mark {
    AutoSave,
    WordWrap,
    Minimap,
    StickyScroll,
    Breadcrumbs,
    InlayHints,
    Explorer,
    Search,
    SourceControl,
    Testing,
    Debug,
    Bookmarks,
    Scratchpad,
    Requests,
    Remote,
    Extensions,
    Terminal,
    Problems,
    DebugConsole,
}

/// A command of a menu.
pub(crate) struct Item {
    pub label: &'static str,
    /// Makes the action the command dispatches.
    pub action: fn() -> Box<dyn Action>,
    pub when: When,
    pub mark: Option<Mark>,
}

impl Item {
    const fn new(label: &'static str, action: fn() -> Box<dyn Action>) -> Self {
        Self {
            label,
            action,
            when: When::Always,
            mark: None,
        }
    }

    /// Available only while `when` holds.
    const fn when(mut self, when: When) -> Self {
        self.when = when;
        self
    }

    /// Checked while the setting `mark` is on.
    const fn marked(mut self, mark: Mark) -> Self {
        self.mark = Some(mark);
        self
    }
}

/// One line of a menu.
pub(crate) enum Node {
    Item(Item),
    Separator,
    /// A command that opens a menu of its own beside it.
    Submenu(&'static str, &'static [Node]),
    /// A submenu of the folders opened lately.
    Recent(&'static str),
}

/// A menu of the bar, with the letter that opens it from the keyboard.
pub(crate) struct Group {
    pub title: &'static str,
    pub mnemonic: char,
    pub nodes: &'static [Node],
}

/// A command that dispatches `$action`.
macro_rules! command {
    ($label:literal, $action:expr) => {
        Item::new($label, || Box::new($action))
    };
}

/// The menus of the title bar, in order.
pub(crate) static GROUPS: &[Group] = &[
    Group {
        title: "File",
        mnemonic: 'f',
        nodes: FILE,
    },
    Group {
        title: "Edit",
        mnemonic: 'e',
        nodes: EDIT,
    },
    Group {
        title: "Selection",
        mnemonic: 's',
        nodes: SELECTION,
    },
    Group {
        title: "View",
        mnemonic: 'v',
        nodes: VIEW,
    },
    Group {
        title: "Go",
        mnemonic: 'g',
        nodes: GO,
    },
    Group {
        title: "Run",
        mnemonic: 'r',
        nodes: RUN,
    },
    Group {
        title: "Terminal",
        mnemonic: 't',
        nodes: TERMINAL,
    },
    Group {
        title: "Help",
        mnemonic: 'h',
        nodes: HELP,
    },
];

const FILE: &[Node] = &[
    Node::Item(command!("New File", NewFile)),
    Node::Item(command!("New Window", NewWindow)),
    Node::Separator,
    Node::Item(command!("Open File…", Open)),
    Node::Item(command!("Open Folder…", OpenFolder)),
    Node::Item(command!(
        "Open Folder in New Window…",
        OpenFolderInNewWindow
    )),
    Node::Item(command!("Clone Repository…", CloneRepository)),
    Node::Recent("Open Recent"),
    Node::Submenu("Remote", REMOTE),
    Node::Separator,
    Node::Submenu("Workspace", WORKSPACE),
    Node::Separator,
    Node::Item(command!("Save", Save).when(When::Editor)),
    Node::Item(command!("Save As…", SaveAs).when(When::Editor)),
    Node::Item(command!("Save All", SaveAll).when(When::Unsaved)),
    Node::Item(command!("Auto Save", ToggleAutoSave).marked(Mark::AutoSave)),
    Node::Separator,
    Node::Item(command!("Compare Active File With…", CompareActiveFileWith).when(When::Editor)),
    Node::Submenu("Browser", BROWSER),
    Node::Separator,
    Node::Submenu("Preferences", PREFERENCES),
    Node::Separator,
    Node::Item(command!("Close Editor", CloseTab).when(When::Tab)),
    Node::Submenu("Close More", CLOSE),
    Node::Item(command!("Close Window", CloseWindow)),
    Node::Item(command!("Switch Window…", SwitchWindow)),
    Node::Separator,
    Node::Item(command!("Exit", Exit)),
];

/// The folders and files that make up a workspace, which are used less often than the files
/// themselves.
const WORKSPACE: &[Node] = &[
    Node::Item(command!("Open Workspace from File…", OpenWorkspaceFile)),
    Node::Item(command!("Add Folder to Workspace…", AddFolderToWorkspace)),
    Node::Item(
        command!("Remove Folder from Workspace…", RemoveFolderFromWorkspace).when(When::Folder),
    ),
    Node::Separator,
    Node::Item(command!("Save Workspace As…", SaveWorkspaceAs).when(When::Folder)),
];

const BROWSER: &[Node] = &[
    Node::Item(command!("New Browser Tab", NewBrowserTab)),
    Node::Item(command!("New Request Tab", NewRequestTab)),
    Node::Separator,
    Node::Item(command!("Open Active File in Browser", OpenInBrowser).when(When::Editor)),
];

const CLOSE: &[Node] = &[
    Node::Item(command!("Close All Editors", CloseAllTabs).when(When::Tab)),
    Node::Item(command!("Close Editor Group", CloseGroup).when(When::Tab)),
    Node::Separator,
    Node::Item(command!("Close Folder", CloseFolder).when(When::Folder)),
];

const PREFERENCES: &[Node] = &[
    Node::Item(command!("Settings", OpenSettings)),
    Node::Item(command!("Open Settings (JSON)", OpenSettingsJson)),
    Node::Item(command!("Open Folder Settings (JSON)", OpenFolderSettingsJson).when(When::Folder)),
    Node::Separator,
    Node::Item(command!("Keyboard Shortcuts", ShowKeybindings)),
    Node::Item(command!("Color Theme…", SelectTheme)),
    Node::Item(command!("File Icon Theme…", SelectIconTheme)),
    Node::Item(command!("Window Accent…", ChooseAccent).when(When::Folder)),
    Node::Item(command!("Configure User Snippets", ConfigureSnippets)),
    Node::Separator,
    Node::Item(command!("Export Settings…", ExportSettings)),
    Node::Item(command!("Import Settings…", ImportSettings)),
    Node::Item(command!("Reset Settings to Default…", ResetSettings)),
    Node::Item(command!(
        "Clear Command, Tool and File History…",
        ClearCommandHistory
    )),
    Node::Item(command!("Reset Dismissed Notices", ResetDismissedNotices)),
];

const EDIT: &[Node] = &[
    Node::Item(command!("Undo", editor::Undo).when(When::Editor)),
    Node::Item(command!("Redo", editor::Redo).when(When::Editor)),
    Node::Separator,
    Node::Item(command!("Cut", editor::Cut).when(When::Editor)),
    Node::Item(command!("Copy", editor::Copy).when(When::Editor)),
    Node::Item(command!("Paste", editor::Paste).when(When::Editor)),
    Node::Item(command!("Paste Without Formatting", editor::PastePlain).when(When::Editor)),
    Node::Separator,
    Node::Item(command!("Find…", editor::Find).when(When::Editor)),
    Node::Item(command!("Replace…", editor::FindReplace).when(When::Editor)),
    Node::Separator,
    Node::Item(command!("Find in Files", ShowSearch).when(When::Folder)),
    Node::Item(command!("Replace in Files", ShowReplace).when(When::Folder)),
    Node::Separator,
    Node::Item(command!("Toggle Line Comment", editor::ToggleComment).when(When::Editor)),
    Node::Item(command!("Toggle Block Comment", editor::ToggleBlockComment).when(When::Editor)),
    Node::Item(command!("Format Document", editor::FormatDocument).when(When::Editor)),
    Node::Item(command!("Format Selection", editor::FormatSelection).when(When::Editor)),
    Node::Separator,
    Node::Submenu("Lines", LINES),
    Node::Submenu("Transform", TRANSFORM),
    Node::Submenu("Folding", FOLDING),
    Node::Submenu("Emmet", EMMET),
];

const EMMET: &[Node] = &[
    Node::Item(command!("Expand Abbreviation", editor::ExpandAbbreviation).when(When::Editor)),
    Node::Item(
        command!("Wrap with Abbreviation…", editor::WrapWithAbbreviation).when(When::Editor),
    ),
    Node::Separator,
    Node::Item(command!("Balance Outward", editor::BalanceOutward).when(When::Editor)),
    Node::Item(command!("Balance Inward", editor::BalanceInward).when(When::Editor)),
    Node::Item(command!("Go to Matching Pair", editor::GoToMatchingPair).when(When::Editor)),
    Node::Separator,
    Node::Item(command!("Remove Tag", editor::RemoveTag).when(When::Editor)),
];

const LINES: &[Node] = &[
    Node::Item(command!("Join Lines", editor::JoinLines).when(When::Editor)),
    Node::Item(command!("Delete Line", editor::DeleteLines).when(When::Editor)),
    Node::Separator,
    Node::Item(command!("Sort Lines Ascending", editor::SortLinesAscending).when(When::Editor)),
    Node::Item(command!("Sort Lines Descending", editor::SortLinesDescending).when(When::Editor)),
    Node::Separator,
    Node::Item(
        command!("Trim Trailing Whitespace", editor::TrimTrailingWhitespace).when(When::Editor),
    ),
];

const TRANSFORM: &[Node] = &[
    Node::Item(command!("To Uppercase", editor::TransformToUppercase).when(When::Editor)),
    Node::Item(command!("To Lowercase", editor::TransformToLowercase).when(When::Editor)),
    Node::Item(command!("To Title Case", editor::TransformToTitleCase).when(When::Editor)),
];

const FOLDING: &[Node] = &[
    Node::Item(command!("Toggle Fold", editor::ToggleFold).when(When::Editor)),
    Node::Item(command!("Fold", editor::Fold).when(When::Editor)),
    Node::Item(command!("Unfold", editor::Unfold).when(When::Editor)),
    Node::Separator,
    Node::Item(command!("Fold All", editor::FoldAll).when(When::Editor)),
    Node::Item(command!("Unfold All", editor::UnfoldAll).when(When::Editor)),
];

const SELECTION: &[Node] = &[
    Node::Item(command!("Select All", editor::SelectAll).when(When::Editor)),
    Node::Item(command!("Expand Selection", editor::ExpandSelection).when(When::Editor)),
    Node::Item(command!("Shrink Selection", editor::ShrinkSelection).when(When::Editor)),
    Node::Item(command!("Select Next Occurrence", editor::SelectNextOccurrence).when(When::Editor)),
    Node::Separator,
    Node::Item(command!("Add Cursor Above", editor::AddCursorAbove).when(When::Editor)),
    Node::Item(command!("Add Cursor Below", editor::AddCursorBelow).when(When::Editor)),
    Node::Item(command!("Single Cursor", editor::CollapseSelections).when(When::Editor)),
    Node::Separator,
    Node::Submenu("Column Selection", COLUMN_SELECTION),
    Node::Separator,
    Node::Item(command!("Move Line Up", editor::MoveLinesUp).when(When::Editor)),
    Node::Item(command!("Move Line Down", editor::MoveLinesDown).when(When::Editor)),
    Node::Item(command!("Duplicate Selection", editor::DuplicateLines).when(When::Editor)),
];

const COLUMN_SELECTION: &[Node] = &[
    Node::Item(command!("Extend Up", editor::ColumnSelectUp).when(When::Editor)),
    Node::Item(command!("Extend Down", editor::ColumnSelectDown).when(When::Editor)),
    Node::Item(command!("Extend Left", editor::ColumnSelectLeft).when(When::Editor)),
    Node::Item(command!("Extend Right", editor::ColumnSelectRight).when(When::Editor)),
];

const VIEW: &[Node] = &[
    Node::Item(command!("Command Palette…", CommandPalette)),
    Node::Separator,
    Node::Item(command!("Explorer", ShowExplorer).marked(Mark::Explorer)),
    Node::Item(
        command!("Search", ShowSearch)
            .marked(Mark::Search)
            .when(When::Folder),
    ),
    Node::Item(command!("Source Control", ShowSourceControl).marked(Mark::SourceControl)),
    Node::Item(
        command!("Testing", ShowTesting)
            .marked(Mark::Testing)
            .when(When::Folder),
    ),
    Node::Item(command!("Run and Debug", ShowDebug).marked(Mark::Debug)),
    Node::Item(command!("Requests", ShowRequests).marked(Mark::Requests)),
    Node::Item(command!("Bookmarks", ShowBookmarks).marked(Mark::Bookmarks)),
    Node::Item(command!("Scratchpad", ShowScratchpad).marked(Mark::Scratchpad)),
    Node::Item(command!("Remote", ShowRemote).marked(Mark::Remote)),
    Node::Item(command!("Extensions", ShowExtensions).marked(Mark::Extensions)),
    Node::Item(command!("Problems", ToggleProblems).marked(Mark::Problems)),
    Node::Item(command!("Debug Console", ToggleDebugConsole).marked(Mark::DebugConsole)),
    Node::Item(command!("Terminal", ToggleTerminal).marked(Mark::Terminal)),
    Node::Separator,
    Node::Submenu("Editor Layout", LAYOUT),
    Node::Item(command!("Toggle Side Bar", ToggleSidebar)),
    Node::Item(command!("Maximize Panel", ToggleMaximizedPanel)),
    Node::Item(command!("Markdown Preview", TogglePreview).when(When::Editor)),
    Node::Separator,
    Node::Item(command!("Word Wrap", ToggleWordWrap).marked(Mark::WordWrap)),
    Node::Item(command!("Minimap", ToggleMinimap).marked(Mark::Minimap)),
    Node::Item(command!("Sticky Scroll", ToggleStickyScroll).marked(Mark::StickyScroll)),
    Node::Item(command!("Breadcrumbs", ToggleBreadcrumbs).marked(Mark::Breadcrumbs)),
    Node::Item(command!("Inlay Hints", ToggleInlayHints).marked(Mark::InlayHints)),
    Node::Separator,
    Node::Item(command!("Zoom In", ZoomIn)),
    Node::Item(command!("Zoom Out", ZoomOut)),
    Node::Item(command!("Reset Zoom", ResetZoom)),
];

const LAYOUT: &[Node] = &[
    Node::Item(command!("Split Right", SplitRight).when(When::Editor)),
    Node::Item(command!("Split Down", SplitDown).when(When::Editor)),
    Node::Item(command!("Join All Groups", JoinAllGroups)),
];

const GO: &[Node] = &[
    Node::Item(command!("Back", NavigateBack)),
    Node::Item(command!("Forward", NavigateForward)),
    Node::Separator,
    Node::Item(command!("Next Editor", NextTab).when(When::Tab)),
    Node::Item(command!("Previous Editor", PreviousTab).when(When::Tab)),
    Node::Separator,
    Node::Item(command!("Go to File…", GoToFile).when(When::Folder)),
    Node::Item(command!("Go to Symbol in Editor…", GoToSymbolInFile).when(When::Editor)),
    Node::Item(command!("Go to Symbol in Workspace…", GoToSymbolInWorkspace).when(When::Folder)),
    Node::Item(command!("Go to Line…", GoToLine).when(When::Editor)),
    Node::Separator,
    Node::Item(command!("Go to Definition", editor::GoToDefinition).when(When::Editor)),
    Node::Item(command!("Find All References", editor::FindReferences).when(When::Editor)),
    Node::Item(command!("Go to Matching Bracket", editor::JumpToBracket).when(When::Editor)),
    Node::Separator,
    Node::Item(command!("Next Change", editor::NextChange).when(When::Editor)),
    Node::Item(command!("Previous Change", editor::PreviousChange).when(When::Editor)),
    Node::Separator,
    Node::Item(command!("Next Problem", NextProblem)),
    Node::Item(command!("Previous Problem", PreviousProblem)),
    Node::Separator,
    Node::Submenu("Bookmarks", BOOKMARKS),
];

const REMOTE: &[Node] = &[
    Node::Item(command!("Connect…", ConnectToHost)),
    Node::Item(command!("New Connection…", NewRemoteConnection)),
    Node::Item(command!("Import Connections…", ImportRemoteConnections)),
    Node::Item(command!("Export Connections…", ExportRemoteConnections)),
    Node::Item(command!("Show Remote", ShowRemote).marked(Mark::Remote)),
    Node::Separator,
    Node::Item(command!("Open Folder on Host…", RemoteOpenFolder).when(When::Remote)),
    Node::Item(command!("Reconnect", RemoteReconnect).when(When::Remote)),
    Node::Item(command!("Disconnect", RemoteDisconnect).when(When::Remote)),
];

const BOOKMARKS: &[Node] = &[
    Node::Item(command!("Toggle Bookmark", ToggleBookmark).when(When::Editor)),
    Node::Item(command!("Name Bookmark…", EditBookmarkLabel).when(When::Editor)),
    Node::Separator,
    Node::Item(command!("Next Bookmark", NextBookmark).when(When::Folder)),
    Node::Item(command!("Previous Bookmark", PreviousBookmark).when(When::Folder)),
    Node::Item(command!("Go to Bookmark…", GoToBookmark).when(When::Folder)),
    Node::Separator,
    Node::Item(command!("Show Bookmarks", ShowBookmarks).marked(Mark::Bookmarks)),
    Node::Separator,
    Node::Item(command!("Clear Bookmarks in File", ClearFileBookmarks).when(When::Editor)),
    Node::Item(command!("Clear All Bookmarks", ClearAllBookmarks).when(When::Folder)),
];

const RUN: &[Node] = &[
    Node::Item(command!("Start Debugging", StartDebugging).when(When::Folder)),
    Node::Item(command!("Stop Debugging", StopDebugging).when(When::Debugging)),
    Node::Item(command!("Restart Debugging", RestartDebugging).when(When::Debugging)),
    Node::Item(command!("Pause", PauseDebugging).when(When::Debugging)),
    Node::Separator,
    Node::Item(command!("Step Over", StepOver).when(When::Debugging)),
    Node::Item(command!("Step Into", StepInto).when(When::Debugging)),
    Node::Item(command!("Step Out", StepOut).when(When::Debugging)),
    Node::Separator,
    Node::Item(command!("Toggle Breakpoint", ToggleBreakpoint).when(When::Editor)),
    Node::Item(command!("Add Watch Expression", AddWatchExpression).when(When::Folder)),
    Node::Item(command!("Remove All Breakpoints", RemoveAllBreakpoints).when(When::Folder)),
    Node::Item(command!("Configure Launch…", ConfigureLaunch).when(When::Folder)),
    Node::Item(command!("Add Launch Configuration…", AddLaunchConfiguration).when(When::Folder)),
    Node::Separator,
    Node::Item(command!("Run Task…", RunTask).when(When::Folder)),
    Node::Item(command!("Run Build Task", RunBuildTask).when(When::Folder)),
    Node::Item(command!("Run Test Task", RunTestTask).when(When::Folder)),
    Node::Item(command!("Run All Tests", RunAllTests).when(When::Folder)),
    Node::Item(command!("Run Failed Tests", RunFailedTests).when(When::Folder)),
    Node::Separator,
    Node::Item(command!("Restart Running Task", RestartTask).when(When::Task)),
    Node::Item(command!("Terminate Task", TerminateTask).when(When::Task)),
    Node::Item(command!("Show Task Output", ShowTaskOutput).when(When::Task)),
    Node::Separator,
    Node::Item(command!("Configure Tasks…", ConfigureTasks).when(When::Folder)),
];

const TERMINAL: &[Node] = &[
    Node::Item(command!("New Terminal", NewTerminal)),
    Node::Separator,
    Node::Item(command!("Show Terminal", ToggleTerminal).marked(Mark::Terminal)),
    Node::Item(command!("Focus Terminal", FocusTerminal)),
    Node::Item(command!("Maximize Panel", ToggleMaximizedPanel)),
    Node::Item(command!("Close Panel", CloseBottomPanel)),
];

const HELP: &[Node] = &[
    Node::Item(command!("Show All Commands", CommandPalette)),
    Node::Item(command!("Keyboard Shortcuts Reference", ShowKeybindings)),
    Node::Item(command!("Welcome & Setup", ShowOnboarding)),
    Node::Separator,
    Node::Item(command!("Explain Error at Cursor", ExplainError).when(When::Editor)),
    Node::Submenu("Extensions", EXTENSIONS),
    Node::Submenu("Developer", DEVELOPER),
    Node::Separator,
    Node::Item(command!("Check for Updates…", CheckForUpdates)),
    Node::Item(command!("Restart to Update", RestartToUpdate).when(When::Update)),
    Node::Separator,
    Node::Item(command!("About Vireo", ShowAbout)),
];

const EXTENSIONS: &[Node] = &[
    Node::Item(command!("Show Extensions", ShowExtensions).marked(Mark::Extensions)),
    Node::Item(command!("Install from File…", InstallExtensionFromFile)),
    Node::Item(command!("Install from Folder…", InstallExtensionFromFolder)),
    Node::Separator,
    Node::Item(command!("New Extension…", NewExtension)),
    Node::Item(command!("Develop Extension from Folder…", DevelopExtension)),
    Node::Separator,
    Node::Item(command!("Open Extensions Folder", OpenExtensionsFolder)),
    Node::Item(command!("Reload Extensions", ReloadExtensions)),
];

const DEVELOPER: &[Node] = &[Node::Item(command!(
    "Toggle Performance Overlay",
    TogglePerformanceOverlay
))];

/// Opens a folder in the window.
type Opener = Rc<dyn Fn(&mut Window, &mut App)>;

/// A folder opened lately, as a menu lists it.
pub(crate) struct Recent {
    pub folder: PathBuf,
    pub open: Opener,
}

/// What the window knows that decides how the commands look: which are
/// available and which are checked.
pub(crate) struct Facts {
    /// The conditions that hold now; [`When::Always`] needs no entry.
    pub holding: Vec<When>,
    pub settings: Settings,
    /// The view of the side bar, while it shows.
    pub sidebar: Option<Mark>,
    /// The view of the bottom panel, while it shows.
    pub panel: Option<Mark>,
    pub recent: Vec<Recent>,
}

impl Facts {
    fn allows(&self, when: When) -> bool {
        when == When::Always || self.holding.contains(&when)
    }

    fn is_marked(&self, mark: Mark) -> bool {
        let (editor, files) = (&self.settings.editor, &self.settings.files);
        match mark {
            Mark::AutoSave => files.auto_save != AutoSave::Off,
            Mark::WordWrap => editor.word_wrap.is_on(),
            Mark::Minimap => editor.minimap,
            Mark::StickyScroll => editor.sticky_scroll,
            Mark::Breadcrumbs => editor.breadcrumbs,
            Mark::InlayHints => editor.inlay_hints.is_on(),
            Mark::Explorer
            | Mark::Search
            | Mark::SourceControl
            | Mark::Testing
            | Mark::Debug
            | Mark::Bookmarks
            | Mark::Scratchpad
            | Mark::Requests
            | Mark::Remote
            | Mark::Extensions => self.sidebar == Some(mark),
            Mark::Terminal | Mark::Problems | Mark::DebugConsole => self.panel == Some(mark),
        }
    }
}

/// The titles of the bar.
pub(crate) fn titles() -> Vec<Title> {
    GROUPS
        .iter()
        .map(|group| Title::new(group.title).mnemonic(group.mnemonic))
        .collect()
}

/// The menus of the bar as `facts` have them, in the order of [`titles`].
pub(crate) fn builds(facts: Facts) -> Vec<Build> {
    let facts = Rc::new(facts);
    GROUPS
        .iter()
        .map(|group| {
            let facts = Rc::clone(&facts);
            Rc::new(move |menu: Menu| fill(menu, group.nodes, &facts)) as Build
        })
        .collect()
}

/// Adds `nodes` to `menu`.
fn fill(menu: Menu, nodes: &'static [Node], facts: &Rc<Facts>) -> Menu {
    nodes.iter().fold(menu, |menu, node| match node {
        Node::Item(item) => menu.item(entry(item, facts)),
        Node::Separator => menu.separator(),
        Node::Submenu(label, nodes) => {
            let facts = Rc::clone(facts);
            menu.item(MenuItem::submenu(*label, move |menu| {
                fill(menu, nodes, &facts)
            }))
        }
        Node::Recent(label) => menu.item(recent(label, facts)),
    })
}

/// The row of a command.
fn entry(item: &Item, facts: &Facts) -> MenuItem {
    MenuItem::dispatch(item.label, (item.action)())
        .disabled(!facts.allows(item.when))
        .checked(item.mark.is_some_and(|mark| facts.is_marked(mark)))
}

/// The row that opens the list of recent folders; unavailable while there are none.
fn recent(label: &'static str, facts: &Rc<Facts>) -> MenuItem {
    let facts = Rc::clone(facts);
    let none = facts.recent.is_empty();
    MenuItem::submenu(label, move |menu| {
        let names = names(&facts.recent);
        facts
            .recent
            .iter()
            .zip(names)
            .fold(menu, |menu, (recent, name)| {
                let open = Rc::clone(&recent.open);
                menu.item(MenuItem::new(name).on_click(move |window, cx| open(window, cx)))
            })
    })
    .disabled(none)
}

/// The names to list `recent` folders by: the name of the folder, with its parent
/// where two folders share a name. A workspace is named by its file, without the
/// extension, and says that it is one.
fn names(recent: &[Recent]) -> Vec<String> {
    let name = |path: &Path| {
        if is_workspace_file(path) {
            return format!("{} (workspace)", name_of(path));
        }
        path.file_name().map_or_else(
            || path.display().to_string(),
            |name| name.to_string_lossy().into_owned(),
        )
    };
    recent
        .iter()
        .map(|this| {
            let own = name(&this.folder);
            let shared = recent
                .iter()
                .filter(|other| name(&other.folder) == own)
                .count()
                > 1;
            match this.folder.parent().filter(|_| shared) {
                Some(parent) => format!("{own} · {}", name(parent)),
                None => own,
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;

    fn items(nodes: &'static [Node], found: &mut Vec<&'static Item>) {
        for node in nodes {
            match node {
                Node::Item(item) => found.push(item),
                Node::Submenu(_, nodes) => items(nodes, found),
                Node::Separator | Node::Recent(_) => {}
            }
        }
    }

    fn every_item() -> Vec<&'static Item> {
        let mut found = Vec::new();
        for group in GROUPS {
            items(group.nodes, &mut found);
        }
        found
    }

    fn facts() -> Facts {
        Facts {
            holding: vec![When::Editor, When::Tab, When::Folder],
            settings: Settings::default(),
            sidebar: Some(Mark::Explorer),
            panel: None,
            recent: Vec::new(),
        }
    }

    #[test]
    fn every_action_listed_is_registered() {
        let registered: HashSet<&str> = vireo_ui::gpui::generate_list_of_all_registered_actions()
            .map(|action| action.name)
            .collect();
        for item in every_item() {
            let name = (item.action)().name();
            assert!(
                registered.contains(name),
                "{} is not registered",
                item.label
            );
        }
    }

    #[test]
    fn every_action_listed_is_handled_by_the_window_or_its_editor() {
        for item in every_item() {
            let name = (item.action)().name();
            assert!(
                name.starts_with("workspace::") || name.starts_with("editor::"),
                "{name} is neither a workspace nor an editor action"
            );
        }
    }

    #[test]
    fn the_mnemonics_are_distinct_letters_of_their_titles() {
        let mut seen = HashSet::new();
        for group in GROUPS {
            assert!(seen.insert(group.mnemonic), "{}", group.title);
            assert!(
                group.title.to_ascii_lowercase().contains(group.mnemonic),
                "{}",
                group.title
            );
        }
        assert_eq!(titles().len(), GROUPS.len());
    }

    #[test]
    fn a_menu_is_built_for_every_title() {
        assert_eq!(builds(facts()).len(), GROUPS.len());
    }

    #[test]
    fn commands_wait_for_what_they_need() {
        let mut facts = facts();
        assert!(facts.allows(When::Editor) && !facts.allows(When::Unsaved));
        facts.holding.retain(|when| *when == When::Tab);
        assert!(facts.allows(When::Always) && facts.allows(When::Tab));
        assert!(!facts.allows(When::Editor) && !facts.allows(When::Folder));
    }

    #[test]
    fn checkmarks_follow_the_settings_and_the_views_showing() {
        let mut facts = facts();
        assert!(!facts.is_marked(Mark::WordWrap));
        facts.settings.editor.word_wrap = crate::settings::WordWrap::On;
        facts.settings.files.auto_save = AutoSave::AfterDelay;
        assert!(facts.is_marked(Mark::WordWrap) && facts.is_marked(Mark::AutoSave));
        assert!(facts.is_marked(Mark::Explorer) && !facts.is_marked(Mark::Search));
        assert!(!facts.is_marked(Mark::Terminal));
        facts.panel = Some(Mark::Terminal);
        assert!(facts.is_marked(Mark::Terminal) && !facts.is_marked(Mark::Problems));
    }

    fn recent(folder: &str) -> Recent {
        Recent {
            folder: PathBuf::from(folder),
            open: Rc::new(|_, _| {}),
        }
    }

    #[test]
    fn recent_folders_are_told_apart_only_when_they_share_a_name() {
        let folders = [
            recent("/work/api"),
            recent("/work/web"),
            recent("/play/web"),
        ];
        assert_eq!(names(&folders), ["api", "web · work", "web · play"]);
    }

    #[test]
    fn a_workspace_is_listed_by_its_file_without_the_extension() {
        let folders = [recent("/work/api"), recent("/work/shop.vireo-workspace")];
        assert_eq!(names(&folders), ["api", "shop (workspace)"]);
    }
}
