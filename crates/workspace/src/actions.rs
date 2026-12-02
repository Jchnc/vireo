// The derive inside `actions!` expands to `gpui::...` paths.
use vireo_ui::gpui;
use vireo_ui::gpui::{App, KeyBinding, actions};
use vireo_ui::{chord, secondary};

pub(crate) const KEY_CONTEXT: &str = "Workspace";

actions!(
    workspace,
    [
        NewFile,
        NewWindow,
        CloseWindow,
        SwitchWindow,
        ChooseAccent,
        RandomAccent,
        AutoAccent,
        ResetAccent,
        Open,
        OpenFolder,
        OpenFolderInNewWindow,
        AddFolderToWorkspace,
        TrustFolder,
        KeepRestricted,
        ManageTrust,
        ShowRestrictions,
        RemoveFolderFromWorkspace,
        SaveWorkspaceAs,
        OpenWorkspaceFile,
        Save,
        SaveAs,
        SaveAll,
        ToggleAutoSave,
        Exit,
        HideApp,
        HideOtherApps,
        ShowAllApps,
        MinimizeWindow,
        ZoomWindow,
        BringAllToFront,
        ShowAbout,
        CheckForUpdates,
        RestartToUpdate,
        ShowUpdate,
        InstallShellCommand,
        UninstallShellCommand,
        CloseTab,
        NextTab,
        PreviousTab,
        ToggleSidebar,
        ShowExplorer,
        CollapseAllFolders,
        RefreshExplorer,
        RevealActiveFile,
        ShowSearch,
        ShowReplace,
        GoToFile,
        CompareActiveFileWith,
        NavigateBack,
        NavigateForward,
        ConnectToHost,
        ShowRemote,
        ShowExtensions,
        ShowRunningExtensions,
        InstallExtensionFromFile,
        InstallExtensionFromFolder,
        NewExtension,
        DevelopExtension,
        NewRemoteConnection,
        ImportRemoteConnections,
        ExportRemoteConnections,
        RemoteDisconnect,
        RemoteReconnect,
        RemoteOpenFolder,
        CloneRepository,
        CancelClone,
        ShowOnboarding,
        TogglePreview,
        CommandPalette,
        GoToLine,
        GoToSymbolInFile,
        GoToSymbolInWorkspace,
        SelectLanguage,
        SelectIndentation,
        SelectLineEnding,
        CloseOtherTabs,
        CloseTabsToRight,
        CloseAllTabs,
        CloseFolder,
        ToggleTerminal,
        SelectTheme,
        SelectIconTheme,
        OpenExtensionsFolder,
        ReloadExtensions,
        OpenSettings,
        OpenSettingsJson,
        OpenFolderSettingsJson,
        OpenKeybindingsFile,
        ShowKeybindings,
        NewBrowserTab,
        NewRequestTab,
        ShowRequests,
        SendRequest,
        CopyRequestAsCurl,
        KeepSelectionInKeychain,
        ImportRequestFromCurl,
        OpenInBrowser,
        OpenWith,
        UndoDocument,
        RedoDocument,
        OpenWebPanelDevTools,
        ExportSettings,
        ImportSettings,
        ResetSettings,
        ClearCommandHistory,
        ResetDismissedNotices,
        ToggleProblems,
        CloseBottomPanel,
        ToggleMaximizedPanel,
        FocusActiveEditor,
        FocusTerminal,
        FocusProblems,
        FocusNextPart,
        FocusPreviousPart,
        ShowSourceControl,
        OpenChanges,
        CheckoutBranch,
        GitFetch,
        GitPull,
        GitPush,
        GitPublish,
        GitSync,
        ViewFileHistory,
        ShowCommitGraph,
        GitStash,
        GitStashIncludeUntracked,
        GitStashKeepIndex,
        GitStashStaged,
        GitStashApply,
        GitStashPop,
        GitStashDrop,
        GitStashBranch,
        GitStashShowChanges,
        ShowLocalHistory,
        NewTerminal,
        ToggleWordWrap,
        ToggleMinimap,
        ToggleStickyScroll,
        ToggleBreadcrumbs,
        FocusBreadcrumbs,
        ToggleInlayHints,
        ToggleEnvValues,
        RestartLanguageServers,
        RunTask,
        RunBuildTask,
        RunTestTask,
        TerminateTask,
        RestartTask,
        ConfigureTasks,
        ShowTaskOutput,
        ShowTesting,
        RunAllTests,
        RunFailedTests,
        StopTests,
        ToggleTestWatch,
        RefreshTests,
        ShowDebug,
        ShowScratchpad,
        CaptureIdea,
        NewScratchNote,
        NewScratchTodoList,
        NewScratchDrawing,
        AddScratchHere,
        StartDebugging,
        StopDebugging,
        RestartDebugging,
        PauseDebugging,
        StepOver,
        StepInto,
        StepOut,
        ToggleBreakpoint,
        RemoveAllBreakpoints,
        ToggleBookmark,
        EditBookmarkLabel,
        NextBookmark,
        PreviousBookmark,
        GoToBookmark,
        ShowBookmarks,
        ClearFileBookmarks,
        ClearAllBookmarks,
        ToggleDebugConsole,
        ConfigureLaunch,
        AddLaunchConfiguration,
        SelectLaunchConfiguration,
        AddWatchExpression,
        ConfigureSnippets,
        InsertSnippet,
        TogglePerformanceOverlay,
        ExplainError,
        CloseExplain,
        NextProblem,
        PreviousProblem,
        ZoomIn,
        ZoomOut,
        ResetZoom
    ]
);

actions!(
    breadcrumbs,
    [
        BreadcrumbPrevious,
        BreadcrumbNext,
        BreadcrumbOpen,
        BreadcrumbExit
    ]
);

/// The key context of the breadcrumbs while they have the focus.
pub(crate) const BREADCRUMBS_CONTEXT: &str = "Breadcrumbs";

pub(crate) fn init(cx: &mut App) {
    let context = Some(KEY_CONTEXT);
    cx.bind_keys([
        KeyBinding::new(secondary!("n"), NewFile, context),
        KeyBinding::new(secondary!("shift-n"), NewWindow, context),
        KeyBinding::new(secondary!("shift-w"), CloseWindow, context),
        KeyBinding::new(secondary!("o"), Open, context),
        KeyBinding::new(secondary!("s"), Save, context),
        KeyBinding::new(secondary!("shift-s"), SaveAs, context),
        KeyBinding::new(secondary!("w"), CloseTab, context),
        KeyBinding::new("ctrl-tab", NextTab, context),
        KeyBinding::new("ctrl-shift-tab", PreviousTab, context),
        KeyBinding::new(secondary!("pagedown"), NextTab, context),
        KeyBinding::new(secondary!("pageup"), PreviousTab, context),
        KeyBinding::new(secondary!("b"), ToggleSidebar, context),
        KeyBinding::new(secondary!("shift-e"), ShowExplorer, context),
        KeyBinding::new(secondary!("shift-f"), ShowSearch, context),
        KeyBinding::new(secondary!("shift-h"), ShowReplace, context),
        KeyBinding::new(secondary!("shift-g"), ShowSourceControl, context),
        KeyBinding::new(secondary!("p"), GoToFile, context),
        KeyBinding::new(secondary!("shift-v"), TogglePreview, context),
        KeyBinding::new(secondary!("shift-p"), CommandPalette, context),
        KeyBinding::new("f1", CommandPalette, context),
        KeyBinding::new("ctrl-g", GoToLine, context),
        KeyBinding::new(secondary!("shift-o"), GoToSymbolInFile, context),
        KeyBinding::new(secondary!("t"), GoToSymbolInWorkspace, context),
        KeyBinding::new(secondary!(","), OpenSettings, context),
        KeyBinding::new("ctrl-`", ToggleTerminal, context),
        KeyBinding::new("ctrl-shift-`", NewTerminal, context),
        // Shift turns the backtick into a tilde on most layouts.
        KeyBinding::new("ctrl-~", NewTerminal, context),
        KeyBinding::new("ctrl-shift-~", NewTerminal, context),
        KeyBinding::new(secondary!("shift-m"), ToggleProblems, context),
        KeyBinding::new(secondary!("shift-b"), RunBuildTask, context),
        KeyBinding::new("f8", NextProblem, context),
        KeyBinding::new("shift-f8", PreviousProblem, context),
        KeyBinding::new("f6", FocusNextPart, context),
        KeyBinding::new("shift-f6", FocusPreviousPart, context),
        KeyBinding::new("alt-z", ToggleWordWrap, context),
        KeyBinding::new(secondary!("shift-."), FocusBreadcrumbs, context),
    ]);

    bind_chords(cx, context);
    bind_breadcrumbs(cx);
    if cfg!(target_os = "macos") {
        bind_application(cx);
    } else {
        cx.bind_keys([KeyBinding::new("ctrl-f4", CloseTab, context)]);
    }
    bind_navigation(cx, context);
    bind_debugging(cx, context);
    bind_zoom(cx, context);
}

/// The keys that are `ctrl-k`, or `cmd-k` on macOS, and then another chord.
fn bind_chords(cx: &mut App, context: Option<&str>) {
    cx.bind_keys([
        KeyBinding::new(chord!("o"), OpenFolder, context),
        KeyBinding::new(chord!("r"), ConnectToHost, context),
        KeyBinding::new(chord!("t"), SelectTheme, context),
        KeyBinding::new(chord!("s"), ShowKeybindings, context),
        KeyBinding::new(chord!("w"), CloseAllTabs, context),
        KeyBinding::new(
            if cfg!(target_os = "macos") {
                "cmd-k v"
            } else {
                "ctrl-k v"
            },
            TogglePreview,
            context,
        ),
    ]);
}

/// The keys every Mac application has for quitting, hiding and minimizing, from anywhere in the
/// window. Hiding the other applications has none: Cmd+Alt+H is taken by a new request.
fn bind_application(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("cmd-q", Exit, None),
        KeyBinding::new("cmd-h", HideApp, None),
        KeyBinding::new("cmd-m", MinimizeWindow, None),
    ]);
}

/// Starting and stopping the debugger, stepping, the breakpoint and console commands, and the
/// Alt keys that show a view.
fn bind_debugging(cx: &mut App, context: Option<&str>) {
    cx.bind_keys([
        KeyBinding::new("f5", StartDebugging, context),
        KeyBinding::new("shift-f5", StopDebugging, context),
        KeyBinding::new(secondary!("shift-f5"), RestartDebugging, context),
        KeyBinding::new("f10", StepOver, context),
        KeyBinding::new("f11", StepInto, context),
        KeyBinding::new("shift-f11", StepOut, context),
        KeyBinding::new("f9", ToggleBreakpoint, context),
        KeyBinding::new(secondary!("alt-d"), ShowDebug, context),
        KeyBinding::new(secondary!("alt-x"), ShowExtensions, context),
        KeyBinding::new(secondary!("alt-s"), ShowScratchpad, context),
        KeyBinding::new(secondary!("alt-q"), ShowRequests, context),
        KeyBinding::new(secondary!("alt-h"), NewRequestTab, context),
        KeyBinding::new(secondary!("alt-n"), CaptureIdea, context),
        KeyBinding::new(secondary!("shift-y"), ToggleDebugConsole, context),
    ]);
}

/// Marking lines and walking from one marked line to the next.
fn bind_bookmarks(cx: &mut App, context: Option<&str>) {
    cx.bind_keys([
        KeyBinding::new(secondary!("alt-k"), ToggleBookmark, context),
        KeyBinding::new(secondary!("shift-alt-k"), EditBookmarkLabel, context),
        KeyBinding::new(secondary!("alt-l"), NextBookmark, context),
        KeyBinding::new(secondary!("alt-j"), PreviousBookmark, context),
    ]);
}

/// The keys of the breadcrumbs while they have the focus.
fn bind_breadcrumbs(cx: &mut App) {
    let crumbs = Some(BREADCRUMBS_CONTEXT);
    cx.bind_keys([
        KeyBinding::new("left", BreadcrumbPrevious, crumbs),
        KeyBinding::new("right", BreadcrumbNext, crumbs),
        KeyBinding::new("enter", BreadcrumbOpen, crumbs),
        KeyBinding::new("down", BreadcrumbOpen, crumbs),
        KeyBinding::new("escape", BreadcrumbExit, crumbs),
    ]);
}

/// Back and Forward: Alt+Left and Alt+Right where those are not moving by words, and Ctrl+-
/// and Ctrl+Shift+- on macOS, where zooming is on Cmd. The bookmarks go with them.
fn bind_navigation(cx: &mut App, context: Option<&str>) {
    if cfg!(target_os = "macos") {
        cx.bind_keys([
            KeyBinding::new("ctrl--", NavigateBack, context),
            KeyBinding::new("ctrl-shift--", NavigateForward, context),
        ]);
    } else {
        cx.bind_keys([
            KeyBinding::new("alt-left", NavigateBack, context),
            KeyBinding::new("alt-right", NavigateForward, context),
        ]);
    }
    bind_bookmarks(cx, context);
}

/// Zoom In, Zoom Out and Reset Zoom. Plus is Shift and the equals key on most layouts, so both
/// spellings zoom in.
fn bind_zoom(cx: &mut App, context: Option<&str>) {
    cx.bind_keys([
        KeyBinding::new(secondary!("="), ZoomIn, context),
        KeyBinding::new(secondary!("+"), ZoomIn, context),
        KeyBinding::new(secondary!("shift-="), ZoomIn, context),
        KeyBinding::new(secondary!("-"), ZoomOut, context),
        KeyBinding::new(secondary!("shift--"), ZoomOut, context),
        KeyBinding::new(secondary!("0"), ResetZoom, context),
    ]);
}
