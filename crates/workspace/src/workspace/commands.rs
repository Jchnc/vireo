//! Commands reached from the palette, the status bar and tab menus:
//! go to line, language and indentation pickers, closing tabs in bulk and
//! the list of recent folders.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use vireo_editor_core::{LineEnding, Point};
use vireo_editor_view::actions as editor;
use vireo_editor_view::{EditorView, languages};
use vireo_ui::gpui::{Action, App, Context, Entity, Window};

use super::Workspace;
use super::remote::QuickInputHooks;
use crate::actions::{
    CheckoutBranch, CloseAllTabs, CloseBottomPanel, CloseOtherTabs, CloseTab, CloseTabsToRight,
    CommandPalette, ConfigureTasks, ConnectToHost, FocusActiveEditor, FocusNextPart,
    FocusPreviousPart, FocusProblems, FocusTerminal, GitFetch, GitPublish, GitPull, GitPush,
    GitSync, GoToFile, GoToLine, GoToSymbolInFile, GoToSymbolInWorkspace, NewFile, NewTerminal,
    NextTab, Open, OpenChanges, OpenExtensionsFolder, OpenFolder, OpenKeybindingsFile,
    OpenSettings, OpenSettingsJson, PreviousTab, ReloadExtensions, RestartLanguageServers,
    RestartTask, RunBuildTask, RunTask, RunTestTask, Save, SaveAs, SelectIndentation,
    SelectLanguage, SelectLineEnding, SelectTheme, ShowExplorer, ShowKeybindings, ShowReplace,
    ShowSearch, ShowSourceControl, ShowTaskOutput, TerminateTask, ToggleBreadcrumbs,
    ToggleInlayHints, ToggleMaximizedPanel, TogglePreview, ToggleProblems, ToggleSidebar,
    ToggleTerminal, ToggleWordWrap, ViewFileHistory,
};
use crate::group_actions::{
    CloseGroup, FocusGroup1, FocusGroup2, FocusGroup3, FocusNextGroup, FocusPreviousGroup,
    JoinAllGroups, MoveEditorToNextGroup, MoveEditorToPreviousGroup, SplitDown, SplitRight,
};
use crate::keybindings::shortcut;
use crate::quick_input::{QuickInputOptions, QuickItem};

/// Commands remembered as recently used in the palette.
const RECENT_COMMANDS: usize = 5;

/// Folders kept in the recent list.
const RECENT_LIMIT: usize = 10;
const RECENT_FILE: &str = "recent-folders.json";

struct Command {
    label: &'static str,
    action: fn() -> Box<dyn Action>,
}

macro_rules! command {
    ($label:literal, $action:expr) => {
        Command {
            label: $label,
            action: || Box::new($action),
        }
    };
}

fn commands() -> Vec<Command> {
    [
        code_commands(),
        workbench_commands(),
        task_commands(),
        editor_commands(),
    ]
    .into_iter()
    .flatten()
    .collect()
}

/// Files, navigation, folding and language features.
fn code_commands() -> Vec<Command> {
    vec![
        command!("File: New File", NewFile),
        command!("File: Open File…", Open),
        command!("File: Open Folder…", OpenFolder),
        command!("File: Save", Save),
        command!("File: Save As…", SaveAs),
        command!("Go to File…", GoToFile),
        command!("Go to Line…", GoToLine),
        command!("Go to Symbol in Editor…", GoToSymbolInFile),
        command!("Go to Symbol in Workspace…", GoToSymbolInWorkspace),
        command!("Go to Definition", editor::GoToDefinition),
        command!("Go to Matching Bracket", editor::JumpToBracket),
        command!("Fold", editor::Fold),
        command!("Unfold", editor::Unfold),
        command!("Toggle Fold", editor::ToggleFold),
        command!("Fold All", editor::FoldAll),
        command!("Unfold All", editor::UnfoldAll),
        command!("Rename Symbol", editor::RenameSymbol),
        command!("Language Servers: Restart", RestartLanguageServers),
        command!("Find All References", editor::FindReferences),
        command!("Format Document", editor::FormatDocument),
        command!("Quick Fix…", editor::CodeActions),
        command!("Find…", editor::Find),
        command!("Replace…", editor::FindReplace),
    ]
}

/// Views, panels, git, preferences, extensions and tabs.
fn workbench_commands() -> Vec<Command> {
    vec![
        command!("Remote: Connect to Host…", ConnectToHost),
        command!("Markdown: Toggle Preview", TogglePreview),
        command!("View: Toggle Sidebar", ToggleSidebar),
        command!("View: Toggle Word Wrap", ToggleWordWrap),
        command!("View: Toggle Breadcrumbs", ToggleBreadcrumbs),
        command!("View: Toggle Inlay Hints", ToggleInlayHints),
        command!("View: Show Explorer", ShowExplorer),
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
        command!("View: Toggle Terminal", ToggleTerminal),
        command!("View: Toggle Maximized Panel", ToggleMaximizedPanel),
        command!("View: Toggle Problems", ToggleProblems),
        command!("View: Close Panel", CloseBottomPanel),
        command!("View: Focus Active Editor", FocusActiveEditor),
        command!("View: Focus Terminal", FocusTerminal),
        command!("View: Focus Problems", FocusProblems),
        command!("View: Focus Next Part", FocusNextPart),
        command!("View: Focus Previous Part", FocusPreviousPart),
        command!("Terminal: New Terminal", NewTerminal),
        command!("Preferences: Color Theme…", SelectTheme),
        command!("Preferences: Settings", OpenSettings),
        command!("Preferences: Open Settings (JSON)", OpenSettingsJson),
        command!("Preferences: Keyboard Shortcuts", ShowKeybindings),
        command!(
            "Preferences: Open Keyboard Shortcuts File",
            OpenKeybindingsFile
        ),
        command!("Extensions: Open Extensions Folder", OpenExtensionsFolder),
        command!("Extensions: Reload Extensions", ReloadExtensions),
        command!("Tabs: Close Tab", CloseTab),
        command!("Tabs: Close Other Tabs", CloseOtherTabs),
        command!("Tabs: Close Tabs to the Right", CloseTabsToRight),
        command!("Tabs: Close All Tabs", CloseAllTabs),
        command!("Tabs: Next Tab", NextTab),
        command!("Tabs: Previous Tab", PreviousTab),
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
        command!("Editor: Trigger Suggestions", editor::ShowCompletions),
        command!("Editor: Show Hover", editor::ShowHover),
        command!("Editor: Select All", editor::SelectAll),
        command!(
            "Editor: Select Next Occurrence",
            editor::SelectNextOccurrence
        ),
        command!("Editor: Add Cursor Above", editor::AddCursorAbove),
        command!("Editor: Add Cursor Below", editor::AddCursorBelow),
        command!("Editor: Duplicate Lines", editor::DuplicateLines),
        command!("Editor: Delete Lines", editor::DeleteLines),
        command!("Editor: Move Lines Up", editor::MoveLinesUp),
        command!("Editor: Move Lines Down", editor::MoveLinesDown),
        command!("Editor: Undo", editor::Undo),
        command!("Editor: Redo", editor::Redo),
    ]
}

impl Workspace {
    pub(super) fn command_palette(
        &mut self,
        _: &CommandPalette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Recently run commands come first, most recent on top.
        let mut commands = commands();
        let recent = self.recent_commands.clone();
        commands.sort_by_key(|command| {
            recent
                .iter()
                .position(|label| *label == command.label)
                .unwrap_or(usize::MAX)
        });
        let recent_count = commands
            .iter()
            .take_while(|command| recent.contains(&command.label))
            .count();
        let extension_commands: Vec<(String, String)> = cx
            .try_global::<crate::extensions::Extensions>()
            .map(|extensions| extensions.commands.clone())
            .unwrap_or_default();
        let mut items: Vec<QuickItem> = commands
            .iter()
            .enumerate()
            .map(|(index, command)| QuickItem {
                label: command.label.into(),
                detail: if index == 0 && recent_count > 0 {
                    "recently used".into()
                } else {
                    "".into()
                },
                keys: shortcut(&*(command.action)(), cx).map(Into::into),
            })
            .collect();
        items.extend(extension_commands.iter().map(|(title, _)| QuickItem {
            label: title.clone().into(),
            ..QuickItem::default()
        }));
        let options = QuickInputOptions {
            placeholder: "Type a command".into(),
            items,
            empty_text: Some("No matching commands".into()),
            ..QuickInputOptions::default()
        };
        self.show_quick_input(options, window, cx, move |this, _, item, _, window, cx| {
            let Some(index) = item else {
                return;
            };
            if let Some((_, id)) = index
                .checked_sub(commands.len())
                .and_then(|index| extension_commands.get(index))
            {
                this.focus_active(window, cx);
                this.run_extension_command(id, window, cx);
                return;
            }
            let Some(command) = commands.get(index) else {
                return;
            };
            this.recent_commands.retain(|label| *label != command.label);
            this.recent_commands.insert(0, command.label);
            this.recent_commands.truncate(RECENT_COMMANDS);
            let action = (command.action)();
            // The palette's input had focus; actions go to the editor or
            // the workspace, so focus returns there first.
            this.focus_active(window, cx);
            window.defer(cx, move |window, cx| window.dispatch_action(action, cx));
        });
    }

    /// Lists every command with its keys; choosing one starts an entry for
    /// it in the key bindings file.
    pub(super) fn show_keybindings(
        &mut self,
        _: &ShowKeybindings,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (items, names) = shortcut_items(cx);
        let options = QuickInputOptions {
            placeholder: "Search by command or keys, choose one to change its keys".into(),
            items,
            empty_text: Some("No matching commands".into()),
            ..QuickInputOptions::default()
        };
        self.show_quick_input(options, window, cx, move |this, _, item, _, window, cx| {
            if let Some(command) = item.and_then(|index| names.get(index)) {
                this.add_keybinding_entry(command, window, cx);
            }
        });
    }

    pub(super) fn go_to_line(&mut self, _: &GoToLine, window: &mut Window, cx: &mut Context<Self>) {
        let Some(editor) = self.active_editor().cloned() else {
            return;
        };
        let lines = editor.read(cx).editor().buffer().line_count();
        let current = editor.read(cx).editor().cursor_point();
        let options = QuickInputOptions {
            title: Some(format!("Go to line 1 to {lines}, or line:column").into()),
            placeholder: format!("{}", current.row + 1).into(),
            ..QuickInputOptions::default()
        };
        self.show_quick_input(options, window, cx, move |this, text, _, _, window, cx| {
            let Some((row, column)) = parse_line(&text) else {
                return;
            };
            editor.update(cx, |view, cx| {
                let buffer = view.editor().buffer();
                let row = row.min(buffer.line_count().saturating_sub(1));
                let line = buffer.line(row).to_string();
                // Columns count characters, as shown in the status bar.
                let column = line
                    .char_indices()
                    .nth(column)
                    .map_or(line.trim_end_matches('\n').len(), |(byte, _)| byte);
                let offset = buffer.point_to_offset(Point { row, column });
                view.select_range(offset..offset, window, cx);
            });
            this.focus_active(window, cx);
        });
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
        let mut names: Vec<String> = registry.names().map(str::to_owned).collect();
        names.sort_by_key(|name| name.to_lowercase());
        names.insert(0, "Plain Text".to_owned());
        let items = names
            .iter()
            .map(|name| QuickItem {
                keys: None,
                label: name.clone().into(),
                detail: if current.as_deref().unwrap_or("Plain Text") == name {
                    "Current".into()
                } else {
                    "".into()
                },
            })
            .collect();
        let options = QuickInputOptions {
            placeholder: "Select a language mode".into(),
            items,
            ..QuickInputOptions::default()
        };
        self.show_quick_input(options, window, cx, move |this, _, item, _, window, cx| {
            let Some(name) = item.and_then(|index| names.get(index)) else {
                return;
            };
            let language = registry.by_name(name);
            editor.update(cx, |view, cx| view.set_language(language, cx));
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
        let items = choices
            .iter()
            .map(|(label, spaces, width)| QuickItem {
                keys: None,
                label: (*label).into(),
                detail: if settings.insert_spaces == *spaces && settings.tab_width == *width {
                    "Current".into()
                } else {
                    "".into()
                },
            })
            .collect();
        let options = QuickInputOptions {
            placeholder: "Select indentation".into(),
            items,
            ..QuickInputOptions::default()
        };
        self.show_quick_input(options, window, cx, move |this, _, item, _, window, cx| {
            let Some(&(_, spaces, width)) = item.and_then(|index| choices.get(index)) else {
                return;
            };
            editor.update(cx, |view, cx| {
                let settings = view.editor_mut(cx).settings_mut();
                settings.insert_spaces = spaces;
                settings.tab_width = width;
            });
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
        let items = choices
            .iter()
            .map(|(label, ending)| QuickItem {
                keys: None,
                label: (*label).into(),
                detail: if *ending == current {
                    "Current".into()
                } else {
                    "".into()
                },
            })
            .collect();
        let options = QuickInputOptions {
            placeholder: "Select the line ending used when saving".into(),
            items,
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
                keys: None,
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
                typed: None,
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
        self.close_settings(window, cx);
        let all = self.tabs().cloned().collect();
        self.close_many(all, window, cx);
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
        self.close_many(right, window, cx);
    }

    pub(crate) fn close_saved(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let saved = self
            .group_editors(self.focused_group())
            .into_iter()
            .filter(|tab| !tab.read(cx).editor().is_dirty())
            .collect();
        self.close_many(saved, window, cx);
    }

    /// Closes the tabs one after another, asking about each unsaved one;
    /// cancelling a question stops there.
    pub(crate) fn close_many(
        &mut self,
        mut editors: Vec<Entity<EditorView>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if editors.is_empty() {
            return;
        }
        let editor = editors.remove(0);
        let target = editor.clone();
        self.confirm_discard(
            &editor,
            window,
            cx,
            Box::new(move |this, window, cx| {
                this.remove_item(&target, window, cx);
                this.close_many(editors, window, cx);
            }),
        );
    }

    // --- Recent folders -------------------------------------------------

    /// Puts `root` first in the recent folders list on disk.
    pub(super) fn remember_folder(root: &Path) {
        let Some(file) = recent_file() else {
            return;
        };
        let mut recent = recent_folders();
        recent.retain(|folder| folder != root);
        recent.insert(0, root.to_path_buf());
        recent.truncate(RECENT_LIMIT);
        let list: Vec<String> = recent
            .iter()
            .map(|folder| folder.to_string_lossy().into_owned())
            .collect();
        let write = || -> std::io::Result<()> {
            if let Some(dir) = file.parent() {
                std::fs::create_dir_all(dir)?;
            }
            let text = serde_json::to_string_pretty(&list).map_err(std::io::Error::other)?;
            std::fs::write(&file, text)
        };
        if let Err(err) = write() {
            tracing::debug!("cannot save recent folders: {err}");
        }
    }
}

fn recent_file() -> Option<PathBuf> {
    vireo_platform::config_dir().map(|dir| dir.join(RECENT_FILE))
}

/// Recently opened local folders that still exist, newest first.
pub(super) fn recent_folders() -> Vec<PathBuf> {
    let Some(text) = recent_file().and_then(|file| std::fs::read_to_string(file).ok()) else {
        return Vec::new();
    };
    let mut folders: Vec<PathBuf> = Vec::new();
    // Older versions saved some folders with a `\\?\` prefix.
    let saved = serde_json::from_str::<Vec<String>>(&text).unwrap_or_default();
    for folder in saved
        .into_iter()
        .map(|f| super::project::strip_verbatim(PathBuf::from(f)))
    {
        if folder.is_dir() && !folders.contains(&folder) {
            folders.push(folder);
        }
    }
    folders
}

/// Every command that can be bound to keys, with its current keys, and
/// the action names the items stand for. Palette commands come first.
fn shortcut_items(cx: &App) -> (Vec<QuickItem>, Vec<&'static str>) {
    let mut palette: Vec<(&'static str, &'static str)> = commands()
        .iter()
        .map(|command| (command.label, (command.action)().name()))
        .collect();
    palette.sort_unstable();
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
    // Commands outside the palette are listed by their name alone.
    let rows = palette
        .into_iter()
        .map(|(label, name)| (label, name, true))
        .chain(others.into_iter().map(|name| (name, name, false)));
    let mut items = Vec::new();
    let mut ids = Vec::new();
    for (label, name, show_name) in rows {
        let Ok(action) = cx.build_action(name, None) else {
            continue;
        };
        items.push(QuickItem {
            label: label.into(),
            detail: if show_name { name.into() } else { "".into() },
            keys: shortcut(&*action, cx).map(Into::into),
        });
        ids.push(name);
    }
    (items, ids)
}

/// `"12"` or `"12:5"` (1-based) as a 0-based row and character column.
fn parse_line(text: &str) -> Option<(usize, usize)> {
    let mut parts = text.trim().splitn(2, [':', ',']);
    let row = parts.next()?.trim().parse::<usize>().ok()?.checked_sub(1)?;
    let column = match parts.next() {
        Some(column) => column.trim().parse::<usize>().ok()?.saturating_sub(1),
        None => 0,
    };
    Some((row, column))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn line_numbers_parse_one_based() {
        assert_eq!(parse_line("12"), Some((11, 0)));
        assert_eq!(parse_line(" 3:7 "), Some((2, 6)));
        assert_eq!(parse_line("3,1"), Some((2, 0)));
        assert_eq!(parse_line("0"), None);
        assert_eq!(parse_line("x"), None);
        assert_eq!(parse_line(""), None);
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
