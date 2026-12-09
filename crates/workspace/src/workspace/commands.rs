//! Commands reached from the palette, the status bar and tab menus:
//! go to line, language and indentation pickers and closing tabs in bulk.

use std::collections::HashSet;

use serde_json::json;
use vireo_editor_core::LineEnding;
use vireo_editor_view::actions as editor;
use vireo_editor_view::{EditorView, languages};
use vireo_ui::gpui::{Action, App, Context, Entity, Window};

use super::groups::TabKey;
use super::pins::Keeping;
use super::remote::QuickInputHooks;
use super::{Then, Workspace};
use crate::actions::{
    AddFolderToWorkspace, AddLaunchConfiguration, AddScratchHere, AddWatchExpression, AutoAccent,
    CancelClone, CaptureIdea, CheckForUpdates, CheckoutBranch, ChooseAccent, CloneRepository,
    CloseAllTabs, CloseBottomPanel, CloseFolder, CloseOtherTabs, CloseTab, CloseTabsToRight,
    CloseWindow, CollapseAllFolders, CommandPalette, CompareActiveFileWith, ConfigureLaunch,
    ConfigureSnippets, ConfigureTasks, ConnectToHost, CopyRequestAsCurl, DevelopExtension, Exit,
    ExplainError, ExportRemoteConnections, FocusActiveEditor, FocusBreadcrumbs, FocusNextPart,
    FocusPreviousPart, FocusProblems, FocusTerminal, GitFetch, GitPublish, GitPull, GitPush,
    GitStash, GitStashApply, GitStashBranch, GitStashDrop, GitStashIncludeUntracked,
    GitStashKeepIndex, GitStashPop, GitStashShowChanges, GitStashStaged, GitSync, GoToFile,
    GoToLine, GoToSymbolInFile, GoToSymbolInWorkspace, ImportRemoteConnections,
    ImportRequestFromCurl, InsertSnippet, InstallExtensionFromFile, InstallExtensionFromFolder,
    InstallShellCommand, KeepSelectionInKeychain, ManageTrust, NavigateBack, NavigateForward,
    NewBrowserTab, NewExtension, NewFile, NewRemoteConnection, NewRequestTab, NewScratchDrawing,
    NewScratchNote, NewScratchTodoList, NewTerminal, NewWindow, NextProblem, NextTab, Open,
    OpenChanges, OpenExtensionsFolder, OpenFolder, OpenFolderInNewWindow, OpenFolderSettingsJson,
    OpenInBrowser, OpenKeybindingsFile, OpenSettings, OpenSettingsJson, OpenWebPanelDevTools,
    OpenWith, OpenWorkspaceFile, PauseDebugging, PreviousProblem, PreviousTab, RandomAccent,
    RefreshExplorer, RefreshTests, ReloadExtensions, RemoteDisconnect, RemoteOpenFolder,
    RemoteReconnect, RemoveAllBreakpoints, RemoveFolderFromWorkspace, ResetAccent, ResetZoom,
    RestartDebugging, RestartLanguageServers, RestartTask, RestartToUpdate, RevealActiveFile,
    RunAllTests, RunBuildTask, RunFailedTests, RunTask, RunTestTask, Save, SaveAll, SaveAs,
    SaveWorkspaceAs, SelectIconTheme, SelectIndentation, SelectLanguage, SelectLaunchConfiguration,
    SelectLineEnding, SelectTheme, SendRequest, ShowAbout, ShowCommitGraph, ShowDebug,
    ShowExplorer, ShowExtensions, ShowKeybindings, ShowLocalHistory, ShowOnboarding, ShowRemote,
    ShowReplace, ShowRequests, ShowRestrictions, ShowRunningExtensions, ShowScratchpad, ShowSearch,
    ShowSourceControl, ShowTaskOutput, ShowTesting, StartDebugging, StepInto, StepOut, StepOver,
    StopDebugging, StopTests, SwitchWindow, TerminateTask, ToggleAutoSave, ToggleBreadcrumbs,
    ToggleBreakpoint, ToggleDebugConsole, ToggleEnvValues, ToggleInlayHints, ToggleMaximizedPanel,
    ToggleMinimap, TogglePerformanceOverlay, TogglePreview, ToggleProblems, ToggleSidebar,
    ToggleStickyScroll, ToggleTerminal, ToggleTestWatch, ToggleWordWrap, TrustFolder,
    UninstallShellCommand, ViewFileHistory, ZoomIn, ZoomOut,
};
use crate::actions::{
    ClearAllBookmarks, ClearFileBookmarks, EditBookmarkLabel, GoToBookmark, NextBookmark,
    PreviousBookmark, ShowBookmarks, ToggleBookmark,
};
use crate::actions::{
    ClearCommandHistory, ExportSettings, ImportSettings, ResetDismissedNotices, ResetSettings,
};
use crate::extensions::RunExtensionCommand;
use crate::file_icons;
use crate::go_to::habits::{Habits, Kind};
use crate::go_to::{CommandEntry, CommandId};
use crate::group::Batch;
use crate::group_actions::{
    AddTabToNewGroup, CloseGroup, FocusGroup1, FocusGroup2, FocusGroup3, FocusNextGroup,
    FocusPreviousGroup, JoinAllGroups, MoveEditorToNextGroup, MoveEditorToPreviousGroup,
    RemoveTabFromGroup, ReopenClosedTab, ReopenSavedGroup, ShowRecentlyClosed, SplitDown,
    SplitRight, TogglePinTab, ToggleTabGroup,
};
use crate::keybindings::shortcut;
use crate::quick_input::{QuickInputOptions, QuickItem, items_with_current};
use crate::shortcuts::{self, Command as ShortcutCommand};

/// Commands offered before anything is typed when too few were run lately.
const SUGGESTED_COMMANDS: [&str; 5] = [
    "View: Toggle Terminal",
    "View: Search in Folder",
    "Git: Checkout to…",
    "Tasks: Run Task…",
    "Preferences: Settings",
];

struct Command {
    label: &'static str,
    action: fn() -> Box<dyn Action>,
    /// Other names the palette finds it under.
    aliases: &'static [&'static str],
}

macro_rules! command {
    ($label:literal, $action:expr) => {
        command!($label, $action, [])
    };
    ($label:literal, $action:expr, $aliases:expr) => {
        Command {
            label: $label,
            action: || Box::new($action),
            aliases: &$aliases,
        }
    };
}

/// The action of a command of Vireo that extensions name by its stable id, which is not the
/// label the palette shows it under: see [`vireo_extensions::BUILTIN_COMMANDS`].
pub(crate) fn builtin_action(id: &str) -> Option<Box<dyn Action>> {
    let title = vireo_extensions::builtin_command(id)?.title;
    commands()
        .into_iter()
        .find(|command| command.label == title)
        .map(|command| (command.action)())
}

fn commands() -> Vec<Command> {
    [
        code_commands(),
        workbench_commands(),
        shell_commands(),
        extension_commands(),
        remote_commands(),
        merge_commands(),
        task_commands(),
        testing_commands(),
        debug_commands(),
        bookmark_commands(),
        scratchpad_commands(),
        request_commands(),
        snippet_commands(),
        editor_commands(),
    ]
    .into_iter()
    .flatten()
    .collect()
}

/// The `vireo` command of a terminal, on the system whose applications no terminal knows.
fn shell_commands() -> Vec<Command> {
    if cfg!(target_os = "macos") {
        vec![
            command!(
                "Shell Command: Install 'vireo' in PATH",
                InstallShellCommand
            ),
            command!(
                "Shell Command: Uninstall 'vireo' from PATH",
                UninstallShellCommand
            ),
        ]
    } else {
        Vec::new()
    }
}

/// Files, navigation, folding and language features.
fn code_commands() -> Vec<Command> {
    vec![
        command!("File: New File", NewFile),
        command!("File: Open File…", Open),
        command!("File: Open Folder…", OpenFolder),
        command!("File: Open Folder in New Window…", OpenFolderInNewWindow),
        command!("File: Open Workspace from File…", OpenWorkspaceFile),
        command!("Workspace: Add Folder to Workspace…", AddFolderToWorkspace),
        command!(
            "Workspace: Remove Folder from Workspace…",
            RemoveFolderFromWorkspace
        ),
        command!("Workspace: Save Workspace As…", SaveWorkspaceAs),
        command!("Workspace: Trust This Folder", TrustFolder),
        command!("Workspace: Manage Trust…", ManageTrust),
        command!("Workspace: What Restricted Mode Limits", ShowRestrictions),
        command!("Window: New Window", NewWindow),
        command!("Window: Close Window", CloseWindow),
        command!("Window: Switch Window…", SwitchWindow),
        command!("Window Accent: Choose Color…", ChooseAccent),
        command!("Window Accent: Random Color", RandomAccent),
        command!("Window Accent: Match Repository or Folder Name", AutoAccent),
        command!("Window Accent: Reset", ResetAccent),
        command!("File: Save", Save),
        command!("File: Save As…", SaveAs),
        command!("File: Save All", SaveAll),
        command!("File: Toggle Auto Save", ToggleAutoSave),
        command!("File: Close Folder", CloseFolder),
        command!("File: Exit", Exit),
        command!("File: Show Local History", ShowLocalHistory),
        command!("File: Compare Active File With…", CompareActiveFileWith),
        command!("Go Back", NavigateBack),
        command!("Go Forward", NavigateForward),
        command!("Go to File…", GoToFile),
        command!("Go to Line…", GoToLine),
        command!("Go to Symbol in Editor…", GoToSymbolInFile),
        command!("Go to Symbol in Workspace…", GoToSymbolInWorkspace),
        command!("Go to Definition", editor::GoToDefinition),
        command!("Go to Matching Bracket", editor::JumpToBracket),
        command!("Go to Next Change", editor::NextChange),
        command!("Go to Next Problem", NextProblem),
        command!("Go to Previous Problem", PreviousProblem),
        command!("Go to Previous Change", editor::PreviousChange),
        command!("Fold", editor::Fold),
        command!("Unfold", editor::Unfold),
        command!("Toggle Fold", editor::ToggleFold),
        command!("Fold All", editor::FoldAll),
        command!("Unfold All", editor::UnfoldAll),
        command!("Fold Level 1", editor::FoldLevel1),
        command!("Fold Level 2", editor::FoldLevel2),
        command!("Fold Level 3", editor::FoldLevel3),
        command!("Fold Level 4", editor::FoldLevel4),
        command!("Fold Level 5", editor::FoldLevel5),
        command!("Fold Level 6", editor::FoldLevel6),
        command!("Fold Level 7", editor::FoldLevel7),
        command!("Fold All Block Comments", editor::FoldAllBlockComments),
        command!("Fold All Except Cursor", editor::FoldAllExceptCursor),
        command!("Rename Symbol", editor::RenameSymbol),
        command!("Language Servers: Restart", RestartLanguageServers),
        command!("Find All References", editor::FindReferences),
        command!("Format Document", editor::FormatDocument),
        command!("Format Selection", editor::FormatSelection),
        command!("Paste Plain", editor::PastePlain),
        command!("Quick Fix…", editor::CodeActions),
        command!("Emmet: Expand Abbreviation", editor::ExpandAbbreviation),
        command!(
            "Emmet: Wrap with Abbreviation…",
            editor::WrapWithAbbreviation
        ),
        command!("Emmet: Balance Outward", editor::BalanceOutward),
        command!("Emmet: Balance Inward", editor::BalanceInward),
        command!("Emmet: Go to Matching Pair", editor::GoToMatchingPair),
        command!("Emmet: Remove Tag", editor::RemoveTag),
        command!("Find…", editor::Find),
        command!("Replace…", editor::FindReplace),
    ]
}

/// The HTTP client: a request tab, sending, and cURL.
fn request_commands() -> Vec<Command> {
    vec![
        command!("Request: New Request", NewRequestTab),
        command!("Request: Show Requests and History", ShowRequests),
        command!("Request: Send", SendRequest),
        command!("Request: Copy as cURL", CopyRequestAsCurl),
        command!(
            "Request: Keep Selection in Keychain",
            KeepSelectionInKeychain
        ),
        command!("Request: Import cURL from Clipboard", ImportRequestFromCurl),
    ]
}

/// Working on other machines. `ConnectToHost` keeps the name it had, so that keys bound to it
/// still work.
fn remote_commands() -> Vec<Command> {
    vec![
        command!(
            "Remote: Connect…",
            ConnectToHost,
            ["Connect to Host", "Remote: Connect to Host"]
        ),
        command!("Remote: Show Connections", ShowRemote),
        command!("Remote: New Connection…", NewRemoteConnection),
        command!("Remote: Import Connections…", ImportRemoteConnections),
        command!("Remote: Export Connections…", ExportRemoteConnections),
        command!("Remote: Open Folder on Host…", RemoteOpenFolder),
        command!("Remote: Reconnect", RemoteReconnect),
        command!("Remote: Disconnect", RemoteDisconnect),
    ]
}

/// Installing, writing and managing extensions, and bringing back notices that were turned off.
fn extension_commands() -> Vec<Command> {
    vec![
        command!("Extensions: Show Extensions", ShowExtensions),
        command!("Extensions: Show Running Extensions", ShowRunningExtensions),
        command!("Extensions: Install from File…", InstallExtensionFromFile),
        command!(
            "Extensions: Install from Folder…",
            InstallExtensionFromFolder
        ),
        command!("Extensions: New Extension…", NewExtension),
        command!(
            "Extensions: Develop Extension from Folder…",
            DevelopExtension
        ),
        command!("Extensions: Open Extensions Folder", OpenExtensionsFolder),
        command!("Extensions: Reload Extensions", ReloadExtensions),
        command!(
            "Extensions: Open Developer Tools of the Web Page",
            OpenWebPanelDevTools
        ),
        command!(
            "Preferences: Reset Dismissed Notices",
            ResetDismissedNotices
        ),
    ]
}

/// Views, panels, git, preferences and tabs.
fn workbench_commands() -> Vec<Command> {
    vec![
        command!("Git: Clone Repository…", CloneRepository),
        command!("Git: Cancel Clone", CancelClone),
        command!("Help: Show Welcome / Onboarding", ShowOnboarding),
        command!("Markdown: Toggle Preview", TogglePreview),
        command!("View: Zoom In", ZoomIn),
        command!("View: Zoom Out", ZoomOut),
        command!("View: Reset Zoom", ResetZoom),
        command!("View: Toggle Sidebar", ToggleSidebar),
        command!("View: Toggle Word Wrap", ToggleWordWrap),
        command!("View: Toggle Minimap", ToggleMinimap),
        command!("View: Toggle Sticky Scroll", ToggleStickyScroll),
        command!("View: Toggle Breadcrumbs", ToggleBreadcrumbs),
        command!("View: Focus Breadcrumbs", FocusBreadcrumbs),
        command!("View: Toggle Inlay Hints", ToggleInlayHints),
        command!("View: Toggle Hidden .env Values", ToggleEnvValues),
        command!("View: Show Explorer", ShowExplorer),
        command!("Explorer: Collapse All Folders", CollapseAllFolders),
        command!("Explorer: Refresh", RefreshExplorer),
        command!("Explorer: Reveal Active File", RevealActiveFile),
        command!("View: Search in Folder", ShowSearch),
        command!("Replace in Folder…", ShowReplace),
        command!("View: Source Control", ShowSourceControl),
        command!("Git: Open Changes", OpenChanges),
        command!("Git: Checkout to…", CheckoutBranch),
        command!("Git: Fetch", GitFetch),
        command!("Git: Pull", GitPull),
        command!("Git: Push", GitPush),
        command!("Git: Publish Branch", GitPublish),
        command!("Git: Sync", GitSync),
        command!("Git: View File History", ViewFileHistory),
        command!("Git: Show Commit Graph", ShowCommitGraph),
        command!("Git: Stash…", GitStash),
        command!("Git: Stash (Include Untracked)…", GitStashIncludeUntracked),
        command!("Git: Stash (Keep Index)…", GitStashKeepIndex),
        command!("Git: Stash Staged…", GitStashStaged),
        command!("Git: Apply Stash…", GitStashApply),
        command!("Git: Pop Stash…", GitStashPop),
        command!("Git: Drop Stash…", GitStashDrop),
        command!("Git: Show Stash Changes…", GitStashShowChanges),
        command!("Git: Create Branch from Stash…", GitStashBranch),
        command!("Git: Show Hunk", editor::ShowHunk),
        command!("Git: Stage Hunk", editor::StageHunk),
        command!("Git: Stage Selected Ranges", editor::StageSelectedRanges),
        command!("Git: Revert Hunk", editor::RevertHunk),
        command!(
            "Developer: Toggle Performance Overlay",
            TogglePerformanceOverlay
        ),
        command!("View: Toggle Terminal", ToggleTerminal),
        command!("View: Toggle Maximized Panel", ToggleMaximizedPanel),
        command!("View: Toggle Problems", ToggleProblems),
        command!("Problems: Explain Error at Cursor", ExplainError),
        command!("View: Close Panel", CloseBottomPanel),
        command!("View: Focus Active Editor", FocusActiveEditor),
        command!("View: Focus Terminal", FocusTerminal),
        command!("View: Focus Problems", FocusProblems),
        command!("View: Focus Next Part", FocusNextPart),
        command!("View: Focus Previous Part", FocusPreviousPart),
        command!("Terminal: New Terminal", NewTerminal),
        command!("Preferences: Color Theme…", SelectTheme),
        command!("Preferences: File Icon Theme…", SelectIconTheme),
        command!("Preferences: Settings", OpenSettings),
        command!("Preferences: Open Settings (JSON)", OpenSettingsJson),
        command!(
            "Preferences: Open Folder Settings (JSON)",
            OpenFolderSettingsJson
        ),
        command!("Preferences: Keyboard Shortcuts", ShowKeybindings),
        command!("Preferences: Export Settings…", ExportSettings),
        command!("Preferences: Import Settings…", ImportSettings),
        command!("Preferences: Reset Settings to Default…", ResetSettings),
        command!(
            "Preferences: Clear Command, Tool and File History…",
            ClearCommandHistory
        ),
        command!("Help: About Vireo", ShowAbout),
        command!("Help: Check for Updates", CheckForUpdates),
        command!("Help: Restart to Update", RestartToUpdate),
        command!(
            "Preferences: Open Keyboard Shortcuts File",
            OpenKeybindingsFile
        ),
        command!("Browser: New Tab", NewBrowserTab),
        command!("Browser: Open Active File in Browser", OpenInBrowser),
        command!("File: Open With…", OpenWith),
        command!("Tabs: Close Tab", CloseTab),
        command!("Tabs: Close Other Tabs", CloseOtherTabs),
        command!("Tabs: Close Tabs to the Right", CloseTabsToRight),
        command!("Tabs: Close All Tabs", CloseAllTabs),
        command!("Tabs: Next Tab", NextTab),
        command!("Tabs: Previous Tab", PreviousTab),
        command!("Tabs: Add to New Group", AddTabToNewGroup),
        command!("Tabs: Remove from Group", RemoveTabFromGroup),
        command!("Tabs: Collapse/Expand Group", ToggleTabGroup),
        command!("Tabs: Pin/Unpin Tab", TogglePinTab),
        command!("Tabs: Reopen Closed Tab", ReopenClosedTab),
        command!("Tabs: Show Recently Closed…", ShowRecentlyClosed),
        command!("Tabs: Reopen Saved Group…", ReopenSavedGroup),
    ]
}

/// Moving between merge conflicts and settling them.
fn merge_commands() -> Vec<Command> {
    vec![
        command!("Merge: Go to Next Conflict", editor::NextConflict),
        command!("Merge: Go to Previous Conflict", editor::PreviousConflict),
        command!("Merge: Accept Current Change", editor::AcceptCurrent),
        command!("Merge: Accept Incoming Change", editor::AcceptIncoming),
        command!("Merge: Accept Both Changes", editor::AcceptBoth),
        command!(
            "Merge: Accept All Current Changes",
            editor::AcceptAllCurrent
        ),
        command!(
            "Merge: Accept All Incoming Changes",
            editor::AcceptAllIncoming
        ),
        command!(
            "Merge: Compare the Sides of the Conflict",
            editor::CompareConflict
        ),
    ]
}

/// Running builds, tests and scripts.
fn task_commands() -> Vec<Command> {
    vec![
        command!("Tasks: Run Task…", RunTask),
        command!("Tasks: Run Build Task", RunBuildTask),
        command!("Tasks: Run Test Task", RunTestTask),
        command!("Tasks: Restart Running Task", RestartTask),
        command!("Tasks: Terminate Task", TerminateTask),
        command!("Tasks: Show Task Terminal", ShowTaskOutput),
        command!("Tasks: Configure Tasks", ConfigureTasks),
    ]
}

/// Listing and running the tests of the folder.
fn testing_commands() -> Vec<Command> {
    vec![
        command!("Testing: Show Test Explorer", ShowTesting),
        command!("Testing: Run All Tests", RunAllTests),
        command!("Testing: Run Failed Tests", RunFailedTests),
        command!("Testing: Stop Running Tests", StopTests),
        command!("Testing: Toggle Watch Mode", ToggleTestWatch),
        command!("Testing: Refresh Tests", RefreshTests),
    ]
}

/// The notes, todo lists, drawings and ideas the user keeps.
fn scratchpad_commands() -> Vec<Command> {
    vec![
        command!("Scratchpad: Show Scratchpad", ShowScratchpad),
        command!("Scratchpad: Capture an Idea", CaptureIdea),
        command!("Scratchpad: New Note", NewScratchNote),
        command!("Scratchpad: New Todo List", NewScratchTodoList),
        command!("Scratchpad: New Drawing", NewScratchDrawing),
        command!("Scratchpad: Add Todo / Idea Here", AddScratchHere),
    ]
}

/// Breakpoints and the debugging session.
fn debug_commands() -> Vec<Command> {
    vec![
        command!("Debug: Show Run and Debug", ShowDebug),
        command!("Debug: Start Debugging", StartDebugging),
        command!("Debug: Stop Debugging", StopDebugging),
        command!("Debug: Restart Debugging", RestartDebugging),
        command!("Debug: Pause", PauseDebugging),
        command!("Debug: Step Over", StepOver),
        command!("Debug: Step Into", StepInto),
        command!("Debug: Step Out", StepOut),
        command!("Debug: Toggle Breakpoint", ToggleBreakpoint),
        command!("Debug: Remove All Breakpoints", RemoveAllBreakpoints),
        command!("Debug: Add Watch Expression", AddWatchExpression),
        command!(
            "Debug: Select Launch Configuration",
            SelectLaunchConfiguration
        ),
        command!("Debug: Configure Launch", ConfigureLaunch),
        command!("Debug: Add Launch Configuration", AddLaunchConfiguration),
        command!("Debug: Show Debug Console", ToggleDebugConsole),
    ]
}

/// Marking lines, walking from one marked line to the next, and the list of them.
fn bookmark_commands() -> Vec<Command> {
    vec![
        command!("Bookmarks: Toggle Bookmark", ToggleBookmark),
        command!("Bookmarks: Name Bookmark…", EditBookmarkLabel),
        command!("Bookmarks: Next Bookmark", NextBookmark),
        command!("Bookmarks: Previous Bookmark", PreviousBookmark),
        command!("Bookmarks: Go to Bookmark…", GoToBookmark),
        command!("Bookmarks: Show Bookmarks and Things To Do", ShowBookmarks),
        command!("Bookmarks: Clear Bookmarks in File", ClearFileBookmarks),
        command!("Bookmarks: Clear All Bookmarks", ClearAllBookmarks),
    ]
}

/// Snippets of the user.
fn snippet_commands() -> Vec<Command> {
    vec![
        command!("Snippets: Configure User Snippets", ConfigureSnippets),
        command!("Snippets: Insert Snippet", InsertSnippet),
    ]
}

/// Editor groups and editing commands.
fn editor_commands() -> Vec<Command> {
    vec![
        command!("View: Split Editor Right", SplitRight),
        command!("View: Split Editor Down", SplitDown),
        command!("View: Focus Next Editor Group", FocusNextGroup),
        command!("View: Focus Previous Editor Group", FocusPreviousGroup),
        command!("View: Focus First Editor Group", FocusGroup1),
        command!("View: Focus Second Editor Group", FocusGroup2),
        command!("View: Focus Third Editor Group", FocusGroup3),
        command!("View: Move Editor into Next Group", MoveEditorToNextGroup),
        command!(
            "View: Move Editor into Previous Group",
            MoveEditorToPreviousGroup
        ),
        command!("View: Close Editor Group", CloseGroup),
        command!("View: Join All Editor Groups", JoinAllGroups),
        command!("Editor: Change Language Mode…", SelectLanguage),
        command!("Editor: Change Indentation…", SelectIndentation),
        command!("Editor: Change Line Endings…", SelectLineEnding),
        command!("Editor: Toggle Line Comment", editor::ToggleComment),
        command!("Editor: Toggle Block Comment", editor::ToggleBlockComment),
        command!("Editor: Expand Selection", editor::ExpandSelection),
        command!("Editor: Shrink Selection", editor::ShrinkSelection),
        command!("Editor: Join Lines", editor::JoinLines),
        command!("Editor: Sort Lines Ascending", editor::SortLinesAscending),
        command!("Editor: Sort Lines Descending", editor::SortLinesDescending),
        command!(
            "Editor: Transform to Uppercase",
            editor::TransformToUppercase
        ),
        command!(
            "Editor: Transform to Lowercase",
            editor::TransformToLowercase
        ),
        command!(
            "Editor: Transform to Title Case",
            editor::TransformToTitleCase
        ),
        command!(
            "Editor: Trim Trailing Whitespace",
            editor::TrimTrailingWhitespace
        ),
        command!("Editor: Trigger Suggestions", editor::ShowCompletions),
        command!(
            "Editor: Show Inline Suggestion",
            editor::ShowInlineSuggestion
        ),
        command!("Editor: Show Hover", editor::ShowHover),
        command!("Editor: Select All", editor::SelectAll),
        command!("Editor: Show Context Menu", vireo_ui::menu::ShowContextMenu),
        command!(
            "Editor: Select Next Occurrence",
            editor::SelectNextOccurrence
        ),
        command!("Editor: Add Cursor Above", editor::AddCursorAbove),
        command!("Editor: Add Cursor Below", editor::AddCursorBelow),
        command!("Editor: Box Select Up", editor::ColumnSelectUp),
        command!("Editor: Box Select Down", editor::ColumnSelectDown),
        command!("Editor: Box Select Left", editor::ColumnSelectLeft),
        command!("Editor: Box Select Right", editor::ColumnSelectRight),
        command!("Editor: Duplicate Lines", editor::DuplicateLines),
        command!("Editor: Delete Lines", editor::DeleteLines),
        command!("Editor: Move Lines Up", editor::MoveLinesUp),
        command!("Editor: Move Lines Down", editor::MoveLinesDown),
        command!("Editor: Undo", editor::Undo),
        command!("Editor: Redo", editor::Redo),
    ]
}

impl Workspace {
    /// Opens the go-to picker asking for commands, as the palette did.
    pub(super) fn command_palette(
        &mut self,
        _: &CommandPalette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.show_go_to(">".to_owned(), window, cx);
    }

    /// The commands the picker lists, with their keys and how often and how
    /// lately each was run, as `habits` have it at `now`.
    pub(super) fn command_entries(habits: &Habits, now: u64, cx: &App) -> Vec<CommandEntry> {
        let mut entries: Vec<CommandEntry> = commands()
            .into_iter()
            .map(|command| CommandEntry {
                id: CommandId::Builtin(command.label),
                label: command.label.into(),
                keys: shortcut(&*(command.action)(), cx).map(Into::into),
                frecency: habits.score(Kind::Command, command.label, now),
                suggested: SUGGESTED_COMMANDS.contains(&command.label),
                aliases: command.aliases,
            })
            .collect();
        if let Some(extensions) = cx.try_global::<crate::extensions::Extensions>() {
            entries.extend(extensions.commands.iter().map(|(title, id)| {
                CommandEntry {
                    id: CommandId::Extension(id.clone()),
                    label: title.clone().into(),
                    keys: shortcut(
                        &RunExtensionCommand {
                            id: id.clone(),
                            path: None,
                        },
                        cx,
                    )
                    .map(Into::into),
                    frecency: habits.score(Kind::Extension, id, now),
                    suggested: false,
                    aliases: &[],
                }
            }));
            entries.extend(extensions.views.iter().map(|view| CommandEntry {
                id: CommandId::Extension(view.id.as_str().to_owned()),
                label: format!("View: Show {}", view.title).into(),
                keys: None,
                frecency: habits.score(Kind::Extension, view.id.as_str(), now),
                suggested: false,
                aliases: &[],
            }));
        }
        entries
    }

    /// Runs the command `id` names.
    pub(super) fn run_command(
        &mut self,
        id: &CommandId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // The picker's input had focus; actions go to the editor or the
        // workspace, so focus returns there first.
        self.focus_active(window, cx);
        match id {
            CommandId::Extension(id) => self.run_extension_command(id, window, cx),
            CommandId::Builtin(label) => {
                let Some(command) = commands()
                    .into_iter()
                    .find(|command| command.label == *label)
                else {
                    return;
                };
                let action = (command.action)();
                window.defer(cx, move |window, cx| window.dispatch_action(action, cx));
            }
        }
    }

    /// Runs the command a script names: the id of one of an extension's, the id of one of
    /// Vireo's, or the palette label of one of Vireo's. False when there is none.
    pub(super) fn run_command_named(
        &mut self,
        name: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let extension = cx
            .try_global::<crate::extensions::Extensions>()
            .is_some_and(|extensions| extensions.commands.iter().any(|(_, id)| id == name));
        let id = if extension {
            CommandId::Extension(name.to_owned())
        } else if let Some(builtin) = vireo_extensions::builtin_command(name) {
            CommandId::Builtin(builtin.title)
        } else {
            match commands().into_iter().find(|command| command.label == name) {
                Some(command) => CommandId::Builtin(command.label),
                None => return false,
            }
        };
        self.run_command(&id, window, cx);
        true
    }

    /// Opens the go-to picker asking for a line of the active file.
    pub(super) fn go_to_line(&mut self, _: &GoToLine, window: &mut Window, cx: &mut Context<Self>) {
        self.show_go_to(":".to_owned(), window, cx);
    }

    pub(super) fn select_language(
        &mut self,
        _: &SelectLanguage,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(editor) = self.active_editor().cloned() else {
            return;
        };
        let registry = languages(cx);
        let current = editor
            .read(cx)
            .language()
            .map(|language| language.name().to_owned());
        let mut names = registry.names();
        names.sort_by_key(|name| name.to_lowercase());
        names.insert(0, "Plain Text".to_owned());
        let (items, highlighted) = items_with_current(names.iter().map(|name| {
            (
                name.clone().into(),
                current.as_deref().unwrap_or("Plain Text") == name,
            )
        }));
        let options = QuickInputOptions {
            placeholder: "Select a language mode".into(),
            items,
            highlighted,
            ..QuickInputOptions::default()
        };
        self.show_quick_input(options, window, cx, move |this, _, item, _, window, cx| {
            let Some(name) = item.and_then(|index| names.get(index)) else {
                return;
            };
            let language = registry.by_name(name);
            editor.update(cx, |view, cx| view.pick_language(language, cx));
            // Each language can have settings of its own.
            this.apply_language_settings(&editor, window, cx);
            this.focus_active(window, cx);
            cx.notify();
        });
    }

    pub(super) fn select_indentation(
        &mut self,
        _: &SelectIndentation,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(editor) = self.active_editor().cloned() else {
            return;
        };
        let choices: [(&str, bool, usize); 5] = [
            ("Indent Using Spaces: 2", true, 2),
            ("Indent Using Spaces: 4", true, 4),
            ("Indent Using Spaces: 8", true, 8),
            ("Indent Using Tabs: 4", false, 4),
            ("Indent Using Tabs: 8", false, 8),
        ];
        let settings = editor.read(cx).editor().settings().clone();
        let (items, highlighted) =
            items_with_current(choices.iter().map(|(label, spaces, width)| {
                (
                    (*label).into(),
                    settings.insert_spaces == *spaces && settings.tab_width == *width,
                )
            }));
        let options = QuickInputOptions {
            placeholder: "Select indentation".into(),
            items,
            highlighted,
            ..QuickInputOptions::default()
        };
        self.show_quick_input(options, window, cx, move |this, _, item, _, window, cx| {
            let Some(&(_, spaces, width)) = item.and_then(|index| choices.get(index)) else {
                return;
            };
            // The indentation belongs to the document, whichever of its views is typed in.
            let peers = editor.read(cx).peers();
            for view in std::iter::once(&editor).chain(&peers) {
                view.update(cx, |view, cx| {
                    let settings = view.editor_mut(cx).settings_mut();
                    settings.insert_spaces = spaces;
                    settings.tab_width = width;
                });
            }
            this.focus_active(window, cx);
            cx.notify();
        });
    }

    pub(super) fn select_line_ending(
        &mut self,
        _: &SelectLineEnding,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(editor) = self.active_editor().cloned() else {
            return;
        };
        let current = editor.read(cx).editor().buffer().line_ending();
        let choices = [("LF", LineEnding::Lf), ("CRLF", LineEnding::CrLf)];
        let (items, highlighted) = items_with_current(
            choices
                .iter()
                .map(|(label, ending)| ((*label).into(), *ending == current)),
        );
        let options = QuickInputOptions {
            placeholder: "Select the line ending used when saving".into(),
            items,
            highlighted,
            ..QuickInputOptions::default()
        };
        self.show_quick_input(options, window, cx, move |this, _, item, _, window, cx| {
            let Some(&(_, ending)) = item.and_then(|index| choices.get(index)) else {
                return;
            };
            editor.update(cx, |view, cx| {
                view.editor_mut(cx).set_line_ending(ending);
                cx.emit(vireo_editor_view::EditorEvent::Changed);
            });
            this.focus_active(window, cx);
            cx.notify();
        });
    }

    /// Lists the installed themes, previewing each as it is highlighted;
    /// Escape goes back to the theme from before.
    pub(super) fn select_theme(
        &mut self,
        _: &SelectTheme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let themes = vireo_ui::theme_names(cx);
        let original = vireo_ui::active_theme_name(cx);
        let items = themes
            .iter()
            .map(|(name, appearance)| QuickItem {
                label: name.clone().into(),
                detail: match appearance {
                    vireo_theme::Appearance::Dark => "dark".into(),
                    vireo_theme::Appearance::Light => "light".into(),
                },
                ..QuickItem::default()
            })
            .collect();
        let highlighted = original
            .as_ref()
            .and_then(|current| themes.iter().position(|(name, _)| name == current));
        let options = QuickInputOptions {
            placeholder: "Select a color theme".into(),
            items,
            highlighted,
            empty_text: Some("No matching themes".into()),
            ..QuickInputOptions::default()
        };
        let preview_names: Vec<String> = themes.iter().map(|(name, _)| name.clone()).collect();
        let chosen_names = preview_names.clone();
        self.show_quick_input_full(
            options,
            window,
            cx,
            move |this, _, item, _, window, cx| {
                let Some(name) = item.and_then(|index| chosen_names.get(index)) else {
                    return;
                };
                vireo_ui::select_theme(name, cx);
                if let Some(dir) = vireo_platform::config_dir()
                    && let Err(err) = vireo_ui::save_theme(&dir, name)
                {
                    tracing::debug!("cannot save the theme choice: {err}");
                }
                this.focus_active(window, cx);
                cx.notify();
            },
            QuickInputHooks {
                dismissed: Some(Box::new(move |_, _, cx| {
                    if let Some(name) = &original {
                        vireo_ui::select_theme(name, cx);
                    }
                    cx.refresh_windows();
                })),
                highlighted: Some(Box::new(move |_, index, window, cx| {
                    if let Some(name) = preview_names.get(index) {
                        vireo_ui::select_theme(name, cx);
                        window.refresh();
                    }
                })),
                ..QuickInputHooks::default()
            },
        );
    }

    /// Lists the installed icon themes, previewing each as it is
    /// highlighted; Escape goes back to the theme from before. Themes added
    /// or edited in the user's folder since startup are read first.
    pub(super) fn select_icon_theme(
        &mut self,
        _: &SelectIconTheme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        file_icons::reload_user_themes(cx);
        let names = vireo_ui::icon_theme_names(cx);
        let original = vireo_ui::active_icon_theme_name(cx);
        let items = names
            .iter()
            .map(|name| QuickItem {
                label: name.clone().into(),
                // What a source file looks like in the theme.
                file_icon: vireo_ui::icon_theme_samples(name, cx).into_iter().nth(1),
                ..QuickItem::default()
            })
            .collect();
        let highlighted = original
            .as_ref()
            .and_then(|current| names.iter().position(|name| name == current));
        let options = QuickInputOptions {
            placeholder: "Select a file icon theme".into(),
            items,
            highlighted,
            empty_text: Some("No matching icon themes".into()),
            ..QuickInputOptions::default()
        };
        let chosen_names = names.clone();
        self.show_quick_input_full(
            options,
            window,
            cx,
            move |this, _, item, _, window, cx| {
                let Some(name) = item.and_then(|index| chosen_names.get(index)) else {
                    return;
                };
                this.apply_setting(
                    "workbench.icon_theme",
                    &json!(name),
                    |settings| settings.workbench.icon_theme.clone_from(name),
                    window,
                    cx,
                );
                file_icons::choose_theme(name, cx);
                this.focus_active(window, cx);
                cx.notify();
            },
            QuickInputHooks {
                dismissed: Some(Box::new(move |_, _, cx| {
                    if let Some(name) = &original {
                        file_icons::choose_theme(name, cx);
                    }
                })),
                highlighted: Some(Box::new(move |_, index, window, cx| {
                    if let Some(name) = names.get(index) {
                        file_icons::choose_theme(name, cx);
                        window.refresh();
                    }
                })),
                ..QuickInputHooks::default()
            },
        );
    }

    // --- Closing tabs in bulk -------------------------------------------

    pub(super) fn close_other_tabs(
        &mut self,
        _: &CloseOtherTabs,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(keep) = self.active_editor().cloned() {
            self.close_others(&keep, window, cx);
        }
    }

    pub(super) fn close_tabs_to_right(
        &mut self,
        _: &CloseTabsToRight,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(from) = self.active_editor().cloned() {
            self.close_to_right(&from, window, cx);
        }
    }

    pub(super) fn close_all_tabs(
        &mut self,
        _: &CloseAllTabs,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.close_all_keeping(Keeping::Pinned, Box::new(|_, _, _| {}), window, cx);
    }

    /// Closes every tab that is not locked, asking once about all that hold unsaved changes,
    /// and then runs `then`. Nothing is closed, and nothing runs, after an answer of Cancel.
    pub(super) fn close_all_then(
        &mut self,
        then: Then,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.close_all_keeping(Keeping::Locked, then, window, cx);
    }

    /// Whether closing every tab leaves `key` open, as `keeping` says.
    fn is_kept(&self, key: &TabKey, keeping: Keeping) -> bool {
        self.area.groups.is_locked(key)
            || (keeping == Keeping::Pinned && self.area.groups.is_pinned(key))
    }

    /// As [`Self::close_all_then`], leaving open the tabs that `keeping` says.
    fn close_all_keeping(
        &mut self,
        keeping: Keeping,
        then: Then,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let unlocked = |key: &TabKey| !self.is_kept(key, keeping);
        let requests: Vec<TabKey> = self
            .request_tab_keys()
            .into_iter()
            .chain(self.surface_keys())
            .filter(unlocked)
            .collect();
        let editors = self.without_kept_by(keeping, self.tabs().cloned().collect());
        let items = self.dirty_of(&editors, &requests, cx);
        self.resolve_unsaved(
            items,
            window,
            cx,
            Box::new(move |this, window, cx| {
                let batch = this.area.closed.begin();
                if !this.is_kept(&TabKey::Settings, keeping) {
                    this.close_settings_in(batch, window, cx);
                }
                if !this.is_kept(&TabKey::Commits, keeping) {
                    this.close_commit_graph_in(batch, window, cx);
                }
                if !this.is_kept(&TabKey::Shortcuts, keeping) {
                    this.close_shortcuts_in(batch, window, cx);
                }
                let scratch: Vec<TabKey> = this
                    .scratch_tab_keys()
                    .into_iter()
                    .filter(|key| !this.is_kept(key, keeping))
                    .collect();
                this.close_scratch_tabs(batch, &scratch, window, cx);
                this.close_request_tabs(batch, &requests, window, cx);
                this.close_surfaces(batch, &requests, window, cx);
                let pages: Vec<TabKey> = this
                    .extension_page_keys()
                    .into_iter()
                    .filter(|key| !this.is_kept(key, keeping))
                    .collect();
                this.close_extension_pages(batch, &pages, window, cx);
                let browsers: Vec<_> = this
                    .browsers
                    .iter()
                    .map(|tab| TabKey::Browser(tab.view.entity_id()))
                    .filter(|key| !this.is_kept(key, keeping))
                    .collect();
                this.close_browsers_in(batch, &browsers, window, cx);
                this.close_editors_in(batch, &editors, window, cx);
                then(this, window, cx);
            }),
        );
    }

    pub(crate) fn close_others(
        &mut self,
        keep: &Entity<EditorView>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let group = self.group_of(keep).unwrap_or_else(|| self.focused_group());
        let others = self
            .group_editors(group)
            .into_iter()
            .filter(|tab| tab != keep)
            .collect();
        let others = self.without_kept(others);
        self.close_many(others, window, cx);
    }

    pub(crate) fn close_to_right(
        &mut self,
        from: &Entity<EditorView>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let group = self.group_of(from).unwrap_or_else(|| self.focused_group());
        let right = self
            .group_editors(group)
            .into_iter()
            .skip_while(|tab| tab != from)
            .skip(1)
            .collect();
        let right = self.without_kept(right);
        self.close_many(right, window, cx);
    }

    pub(crate) fn close_saved(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let saved = self
            .group_editors(self.focused_group())
            .into_iter()
            .filter(|tab| !tab.read(cx).editor().is_dirty())
            .collect();
        let saved = self.without_kept(saved);
        self.close_many(saved, window, cx);
    }

    /// Closes the tabs, asking once about the ones with unsaved changes; cancelling the
    /// question closes none. Closing them can be undone in one step.
    pub(crate) fn close_many(
        &mut self,
        editors: Vec<Entity<EditorView>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let batch = self.area.closed.begin();
        self.close_many_then(batch, editors, Box::new(|_, _, _| {}), window, cx);
    }

    /// As [`Self::close_many`], as part of the closing step `batch`, and `then` runs once they
    /// are closed.
    pub(super) fn close_many_then(
        &mut self,
        batch: Batch,
        editors: Vec<Entity<EditorView>>,
        then: Then,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let items = self.dirty_of(&editors, &[], cx);
        self.resolve_unsaved(
            items,
            window,
            cx,
            Box::new(move |this, window, cx| {
                this.close_editors_in(batch, &editors, window, cx);
                then(this, window, cx);
            }),
        );
    }

    /// Closes the tabs as part of the closing step `batch`, without asking: what they hold was
    /// saved or given up.
    pub(super) fn close_editors_in(
        &mut self,
        batch: Batch,
        editors: &[Entity<EditorView>],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        for editor in editors {
            self.close_remembering(batch, editor, window, cx);
        }
    }
}

impl Workspace {
    /// Every command that can be bound to keys: those of the palette under
    /// their labels, the other editor and workspace actions under their names
    /// read as words, and the commands of the extensions.
    pub(super) fn shortcut_commands(cx: &App) -> Vec<ShortcutCommand> {
        let palette: Vec<(&'static str, &'static str)> = commands()
            .iter()
            .map(|command| (command.label, (command.action)().name()))
            .collect();
        let known: HashSet<&str> = palette.iter().map(|(_, name)| *name).collect();
        let mut others: Vec<&'static str> = cx
            .all_action_names()
            .iter()
            .copied()
            .filter(|name| {
                matches!(name.split_once("::"), Some(("workspace" | "editor", _)))
                    && !known.contains(name)
            })
            .collect();
        others.sort_unstable();
        others.dedup();
        let named = palette
            .into_iter()
            .map(|(label, name)| (name, label.to_owned()))
            .chain(
                others
                    .into_iter()
                    .map(|name| (name, shortcuts::humanize(name))),
            );
        let mut found: Vec<ShortcutCommand> = named
            .filter(|(name, _)| cx.build_action(name, None).is_ok())
            .map(|(name, label)| ShortcutCommand {
                name: name.to_owned(),
                label,
                extension: false,
            })
            .collect();
        if let Some(extensions) = cx.try_global::<crate::extensions::Extensions>() {
            found.extend(
                extensions
                    .commands
                    .iter()
                    .map(|(title, id)| ShortcutCommand {
                        name: id.clone(),
                        label: title.clone(),
                        extension: true,
                    }),
            );
        }
        found
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_suggested_commands_exist() {
        let labels: Vec<_> = commands().iter().map(|command| command.label).collect();
        for suggested in SUGGESTED_COMMANDS {
            assert!(labels.contains(&suggested), "{suggested}");
        }
    }

    #[test]
    fn every_command_extensions_may_use_is_one_of_the_palette() {
        for builtin in vireo_extensions::BUILTIN_COMMANDS {
            assert!(builtin_action(builtin.id).is_some(), "{}", builtin.id);
        }
        assert!(builtin_action("vireo.file.explode").is_none());
    }

    #[test]
    fn the_terminal_command_is_offered_where_applications_are_bundles() {
        let labels: Vec<_> = shell_commands()
            .iter()
            .map(|command| command.label)
            .collect();
        if cfg!(target_os = "macos") {
            assert_eq!(
                labels,
                [
                    "Shell Command: Install 'vireo' in PATH",
                    "Shell Command: Uninstall 'vireo' from PATH"
                ]
            );
        } else {
            assert_eq!(labels, Vec::<&str>::new());
        }
    }

    #[test]
    fn every_command_has_a_distinct_label() {
        let commands = commands();
        let mut labels: Vec<_> = commands.iter().map(|command| command.label).collect();
        labels.sort_unstable();
        labels.dedup();
        assert_eq!(labels.len(), commands.len());
    }
}
