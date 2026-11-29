//! The menu of the right mouse button in the text: which commands it offers, and which of them
//! can act where it was opened.

use std::ops::Range;
use std::rc::Rc;

use vireo_language::RunnableKind;
use vireo_ui::gpui::assets::IconName as Lucide;
use vireo_ui::gpui::{
    Action, App, ClipboardItem, Context, Entity, Focusable as _, Pixels, Point, WeakEntity, Window,
    point, px,
};
use vireo_ui::menu::{Menu, MenuItem};

use crate::actions::{
    AcceptBoth, AcceptCurrent, AcceptIncoming, CodeActions, CompareConflict, Copy, Cut,
    DuplicateLines, FindReferences, Fold, FoldAll, FoldAllBlockComments, FoldAllExceptCursor,
    FoldLevel1, FoldLevel2, FoldLevel3, FoldLevel4, FoldLevel5, FoldLevel6, FoldLevel7,
    FormatDocument, FormatSelection, GoToDefinition, Paste, RenameSymbol, RevertHunk, SelectAll,
    ShowHunk, StageHunk, ToggleComment, Unfold, UnfoldAll,
};
use crate::changes::hunk_at;
use crate::debug::{BreakpointChange, BreakpointState};
use crate::folding::FoldOptions;
use crate::runs::{RunAction, describe};
use crate::view::{EditorEvent, EditorView};

/// What the editor's menu asks of the window around it, which the editor cannot know itself.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MenuContext {
    /// Whether a language server answers for the document.
    pub language_server: bool,
    /// Whether anything can format the document: a language server, or a formatter of Vireo's.
    pub formatter: bool,
    /// Whether the file is in a repository, so that it can be compared with the last commit.
    pub git: bool,
    /// The path of the file relative to the open folder, with `/` separators.
    pub relative_path: Option<String>,
}

/// Where the menu gets its [`MenuContext`] from, asked each time the menu opens.
pub(crate) type MenuSource = Rc<dyn Fn(&App) -> MenuContext>;

/// What a window adds to the menu of an editor, just under the quick actions, for the commands
/// that only it can carry out: given the menu so far and the editor it opens on. It ends what
/// it adds with a separator.
pub type MenuExtra = Rc<dyn Fn(Menu, &Entity<EditorView>, &App) -> Menu>;

/// What is true where the menu was opened.
#[derive(Clone, Copy, Debug, Default)]
// A flag for each thing the menu looks at.
#[allow(clippy::struct_excessive_bools)]
pub(crate) struct Facts {
    pub language_server: bool,
    pub formatter: bool,
    /// The name at the cursor is defined in this file.
    pub local_definition: bool,
    pub git: bool,
    /// A change is under the cursor.
    pub hunk_here: bool,
    /// The document has changes.
    pub any_hunk: bool,
    /// The cursor is inside a merge conflict.
    pub conflict_here: bool,
    pub selection: bool,
    /// The document has a file.
    pub path: bool,
    /// The clipboard holds text.
    pub clipboard: bool,
    pub folds: FoldOptions,
}

/// Which commands of the menu can act.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
// A flag for each command of the menu.
#[allow(clippy::struct_excessive_bools)]
pub(crate) struct Enabled {
    pub server: bool,
    /// Format Document.
    pub format: bool,
    /// Format Selection.
    pub format_selection: bool,
    /// Go to Definition: a server, or a definition in this file.
    pub definition: bool,
    pub paste: bool,
    pub git: bool,
    pub stage: bool,
    pub revert: bool,
    pub show: bool,
    pub conflict: bool,
    pub history: bool,
    pub fold: bool,
    pub unfold: bool,
    pub fold_all: bool,
    pub unfold_all: bool,
    pub location: bool,
    pub block: bool,
}

impl Enabled {
    pub(crate) fn of(facts: &Facts) -> Self {
        Self {
            server: facts.language_server,
            format: facts.formatter,
            format_selection: facts.formatter && facts.selection,
            definition: facts.language_server || facts.local_definition,
            paste: facts.clipboard,
            git: facts.git,
            stage: facts.git && facts.hunk_here,
            revert: facts.git && facts.hunk_here,
            show: facts.git && facts.any_hunk,
            conflict: facts.conflict_here,
            history: facts.git && facts.path,
            fold: facts.folds.fold,
            unfold: facts.folds.unfold,
            fold_all: facts.folds.fold_all,
            unfold_all: facts.folds.unfold_all,
            location: facts.path,
            block: facts.selection,
        }
    }

    /// Whether the fold commands have anything to offer.
    fn any_fold(&self) -> bool {
        self.fold || self.unfold || self.fold_all || self.unfold_all
    }
}

/// `path:line` of a place in a file, the line counted from 1.
pub(crate) fn location(path: &str, row: usize) -> String {
    format!("{path}:{}", row + 1)
}

/// The tag a Markdown code block gives `language`.
pub(crate) fn fence_tag(language: &str) -> String {
    match language {
        "C++" => "cpp".to_owned(),
        other => other.to_lowercase().replace(' ', ""),
    }
}

/// `text` as a Markdown code block tagged `tag`, fenced with more backticks than the text holds
/// in a row.
pub(crate) fn code_block(tag: &str, text: &str) -> String {
    let longest = text
        .split(|c| c != '`')
        .map(str::len)
        .max()
        .unwrap_or_default();
    let fence = "`".repeat((longest + 1).max(3));
    format!("{fence}{tag}\n{}\n{fence}", text.trim_end_matches('\n'))
}

/// Whether a click at `offset` lands in one of the selected `ranges`, which then keep their
/// selection when the menu opens.
pub(crate) fn click_in_selection(
    mut ranges: impl Iterator<Item = Range<usize>>,
    offset: usize,
) -> bool {
    ranges.any(|range| !range.is_empty() && range.start <= offset && offset <= range.end)
}

impl EditorView {
    /// Tells the view where to ask what the window knows, when its menu opens.
    pub fn set_menu_context(&mut self, source: impl Fn(&App) -> MenuContext + 'static) {
        self.menu_source = Some(Rc::new(source));
    }

    /// Gives the menu commands of the window's own, right below the quick actions.
    pub fn set_menu_extra(&mut self, extra: Option<MenuExtra>) {
        self.menu_extra = extra;
    }

    /// Gets the view ready for a menu opened by a click at `at`: focuses it, and puts the cursor
    /// where the click was unless that is inside the selection. Returns whether the click was in
    /// the text, which is where the menu belongs.
    pub(crate) fn prepare_menu(
        &mut self,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(layout) = self.layout else {
            return false;
        };
        let in_text = layout.bounds.contains(&at)
            && (at.x - layout.bounds.left()).as_f32() >= layout.gutter
            && self.bar_at(at).is_none();
        if !in_text {
            return false;
        }
        let Some(offset) = self.offset_for_position(at, window) else {
            return false;
        };
        let focus = self.focus_handle(cx);
        window.focus(&focus, cx);
        self.dismiss_popups(cx);
        let selected = click_in_selection(
            self.editor
                .selections()
                .iter()
                .map(vireo_editor_core::Selection::range),
            offset,
        );
        if !selected {
            self.apply(window, cx, |editor| editor.set_cursor(offset, false));
        }
        self.sync_folds();
        self.sync_conflicts();
        true
    }

    /// The window position below the newest cursor, kept inside the text.
    fn cursor_menu_position(&mut self, window: &Window) -> Option<Point<Pixels>> {
        let layout = self.layout?;
        let head = self.editor.selections().newest().head;
        let below = self.position_of(head, window)? + point(px(0.0), px(layout.line_height));
        let text_left = layout.bounds.left() + px(layout.gutter);
        Some(point(
            below.x.clamp(text_left, layout.bounds.right()),
            below.y.clamp(layout.bounds.top(), layout.bounds.bottom()),
        ))
    }

    /// Readies the editor for a menu the keyboard opens: the cursor stays where it is.
    fn prepare_keyboard_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let focus = self.focus_handle(cx);
        window.focus(&focus, cx);
        self.dismiss_popups(cx);
        self.sync_folds();
        self.sync_conflicts();
    }

    /// What is true at the cursor.
    fn menu_facts(&self, context: &MenuContext, clipboard: bool) -> Facts {
        let hunks = self.current_hunks();
        let row = self.cursor_row();
        Facts {
            language_server: context.language_server,
            formatter: context.formatter,
            local_definition: self
                .local_definition(self.editor.selections().newest().head)
                .is_some(),
            git: context.git,
            hunk_here: hunks.is_some_and(|hunks| hunk_at(hunks, row).is_some()),
            any_hunk: hunks.is_some_and(|hunks| !hunks.is_empty()),
            conflict_here: self.conflict_at_cursor(),
            selection: self.editor.selections().iter().any(|s| !s.is_empty()),
            path: self.path().is_some(),
            clipboard,
            folds: self.fold_options(),
        }
    }
}

/// Brings `view` to the click that opens its menu, and makes the menu; empty where the click
/// is not in the text.
pub(crate) fn editor_menu(
    view: &WeakEntity<EditorView>,
    window: &mut Window,
    cx: &mut App,
) -> Menu {
    let Some(view) = view.upgrade() else {
        return Menu::new();
    };
    if view.update(cx, |view, _| view.menu_origin.take()).is_some() {
        view.update(cx, |view, cx| view.prepare_keyboard_menu(window, cx));
        return build(&view, cx);
    }
    let at = window.mouse_position();
    if let Some(index) = view.read(cx).run_hit(at) {
        return run_menu(&view, index, cx);
    }
    let chip = view.read(cx).chip_menu_for(at);
    if let Some((build, words)) = chip {
        return build(words, window, cx);
    }
    if let Some(line) = view.read(cx).breakpoint_hit(at) {
        return breakpoint_menu(&view, line, cx);
    }
    if !view.update(cx, |view, cx| view.prepare_menu(at, window, cx)) {
        return Menu::new();
    }
    build(&view, cx)
}

/// Where Shift+F10 and the Menu key open the menu: just below the newest cursor, or at the edge of
/// the text when the cursor is out of view. Nothing while the editor has no frame to place it in.
pub(crate) fn keyboard_menu_anchor(
    view: &WeakEntity<EditorView>,
    window: &mut Window,
    cx: &mut App,
) -> Option<Point<Pixels>> {
    view.update(cx, |view, _| {
        let at = view.cursor_menu_position(window)?;
        view.menu_origin = Some(at);
        Some(at)
    })
    .ok()
    .flatten()
}

/// The menu of a run button: running the item, debugging it, and the command that runs it.
fn run_menu(view: &Entity<EditorView>, index: usize, cx: &App) -> Menu {
    let Some(item) = view.read(cx).runs.item(index) else {
        return Menu::new();
    };
    let title = describe(item, None).0;
    let weak = view.downgrade();
    if item.kind == RunnableKind::Request {
        return Menu::new()
            .header(title)
            .item(MenuItem::new("Send").icon(Lucide::SendHorizontal).on_view(
                &weak,
                move |this, _, cx| {
                    this.run_item(index, RunAction::Run, cx);
                },
            ))
            .item(MenuItem::new("Copy as cURL").icon(Lucide::Copy).on_view(
                &weak,
                move |this, _, cx| {
                    this.run_item(index, RunAction::CopyCommand, cx);
                },
            ));
    }
    Menu::new()
        .header(title)
        .item(
            MenuItem::new("Run")
                .icon(Lucide::Play)
                .on_view(&weak, move |this, _, cx| {
                    this.run_item(index, RunAction::Run, cx);
                }),
        )
        // Only the languages that a debug adapter follows have the command.
        .when(
            view.read(cx)
                .run_language()
                .is_some_and(vireo_language::is_debuggable),
            |menu| {
                menu.item(
                    MenuItem::new("Debug")
                        .icon(Lucide::Bug)
                        .on_view(&weak, move |this, _, cx| {
                            this.run_item(index, RunAction::Debug, cx);
                        }),
                )
            },
        )
        .separator()
        .when_some(view.read(cx).run_item_line(index), |menu, line| {
            menu.item(
                MenuItem::new("Toggle Breakpoint")
                    .icon(Lucide::CircleDot)
                    .on_view(&weak, move |this, _, cx| {
                        this.change_breakpoint(line, BreakpointChange::Toggle, cx);
                    }),
            )
        })
        .item(MenuItem::new("Copy Command").icon(Lucide::Copy).on_view(
            &weak,
            move |this, _, cx| {
                this.run_item(index, RunAction::CopyCommand, cx);
            },
        ))
}

/// The menu of the gutter beside `line`: putting a breakpoint there, or changing the one that is
/// there, in what it waits for and what it does.
fn breakpoint_menu(view: &Entity<EditorView>, line: usize, cx: &App) -> Menu {
    let weak = view.downgrade();
    let mark = view.read(cx).mark_on(line);
    let change = move |label: &'static str, icon: Lucide, change: BreakpointChange| {
        MenuItem::new(label)
            .icon(icon)
            .on_view(&weak, move |this, _, cx| {
                this.change_breakpoint(line, change, cx);
            })
    };
    let header = format!("Line {}", line + 1);
    let Some(mark) = mark else {
        return Menu::new()
            .header(header)
            .item(change(
                "Add Breakpoint",
                Lucide::CircleDot,
                BreakpointChange::Toggle,
            ))
            .item(change(
                "Add Conditional Breakpoint\u{2026}",
                Lucide::Pencil,
                BreakpointChange::EditCondition,
            ))
            .item(change(
                "Add Logpoint\u{2026}",
                Lucide::Diamond,
                BreakpointChange::EditLogMessage,
            ));
    };
    let toggle = if mark.state == BreakpointState::Disabled {
        change(
            "Enable Breakpoint",
            Lucide::Eye,
            BreakpointChange::SetEnabled(true),
        )
    } else {
        change(
            "Disable Breakpoint",
            Lucide::EyeOff,
            BreakpointChange::SetEnabled(false),
        )
    };
    Menu::new()
        .header(header)
        .item(change(
            "Remove Breakpoint",
            Lucide::Trash,
            BreakpointChange::Toggle,
        ))
        .item(toggle)
        .separator()
        .item(change(
            "Edit Condition\u{2026}",
            Lucide::Pencil,
            BreakpointChange::EditCondition,
        ))
        .item(change(
            "Edit Hit Count\u{2026}",
            Lucide::Hash,
            BreakpointChange::EditHitCount,
        ))
        .item(change(
            "Edit Log Message\u{2026}",
            Lucide::Diamond,
            BreakpointChange::EditLogMessage,
        ))
}

/// What the "Copy As" submenu copies, worked out when the menu opens.
struct Copies {
    location: Option<String>,
    relative: Option<String>,
    block: Option<String>,
}

fn build(view: &Entity<EditorView>, cx: &App) -> Menu {
    let editor = view.read(cx);
    let context = editor
        .menu_source
        .as_ref()
        .map(|source| source(cx))
        .unwrap_or_default();
    let clipboard = cx
        .read_from_clipboard()
        .is_some_and(|item| item.text().is_some());
    let enabled = Enabled::of(&editor.menu_facts(&context, clipboard));
    let shown_path = context
        .relative_path
        .clone()
        .or_else(|| editor.path().map(|path| path.display().to_string()));
    let copies = Copies {
        location: shown_path
            .as_deref()
            .map(|path| location(path, editor.cursor_row() as usize)),
        relative: context.relative_path,
        block: enabled.block.then(|| {
            let tag = editor
                .language()
                .map(|language| fence_tag(language.name()))
                .unwrap_or_default();
            code_block(&tag, &editor.editor.copy().text)
        }),
    };
    let weak = view.downgrade();
    let mut menu = Menu::new()
        // Cut and Copy take the line of the cursor when nothing is selected, so they stay on.
        .quick_actions([
            MenuItem::action("Copy", Copy).icon(Lucide::Copy),
            MenuItem::action("Cut", Cut).icon(Lucide::Scissors),
            MenuItem::action("Paste", Paste)
                .icon(Lucide::ClipboardPaste)
                .disabled(!enabled.paste),
            MenuItem::action("Select All", SelectAll).icon(Lucide::ScanText),
            MenuItem::action("Toggle Comment", ToggleComment).icon(Lucide::MessageSquare),
            MenuItem::action("Duplicate Lines", DuplicateLines).icon(Lucide::CopyPlus),
        ]);
    if let Some(extra) = editor.menu_extra.clone() {
        menu = extra(menu, view, cx);
    }
    menu.when(enabled.conflict, |menu| conflict_items(menu).separator())
        .item(
            MenuItem::action("Go to Definition", GoToDefinition)
                .icon(Lucide::LocateFixed)
                .disabled(!enabled.definition),
        )
        .item(
            MenuItem::action("Find References", FindReferences)
                .icon(Lucide::TextSearch)
                .disabled(!enabled.server),
        )
        .item(
            MenuItem::action("Rename Symbol", RenameSymbol)
                .icon(Lucide::PencilLine)
                .disabled(!enabled.server),
        )
        .item(
            MenuItem::action("Quick Fix…", CodeActions)
                .icon(Lucide::Lightbulb)
                .disabled(!enabled.server),
        )
        .item(
            MenuItem::action("Format Document", FormatDocument)
                .icon(Lucide::WandSparkles)
                .disabled(!enabled.format),
        )
        .item(
            MenuItem::action("Format Selection", FormatSelection)
                .icon(Lucide::Wand)
                .disabled(!enabled.format_selection),
        )
        .separator()
        .item(git_menu(&weak, enabled))
        .when(enabled.any_fold(), |menu| menu.item(fold_menu(enabled)))
        .item(copy_as_menu(copies, enabled))
        .separator()
        .item(
            MenuItem::new("Add Todo / Idea Here")
                .icon(Lucide::ListPlus)
                .disabled(!enabled.location)
                .on_view(&weak, |_, _, cx| cx.emit(EditorEvent::ScratchRequested)),
        )
}

/// Settling the merge conflict under the cursor.
fn conflict_items(menu: Menu) -> Menu {
    menu.item(MenuItem::action("Accept Current Change", AcceptCurrent).icon(Lucide::ArrowUp))
        .item(MenuItem::action("Accept Incoming Change", AcceptIncoming).icon(Lucide::ArrowDown))
        .item(MenuItem::action("Accept Both Changes", AcceptBoth).icon(Lucide::Rows2))
        .item(MenuItem::action("Compare the Sides", CompareConflict).icon(Lucide::GitCompare))
}

/// Staging, reverting and looking at the changes of the file.
fn git_menu(view: &WeakEntity<EditorView>, enabled: Enabled) -> MenuItem {
    let view = view.clone();
    MenuItem::submenu("Git", move |menu| {
        menu.item(
            MenuItem::action("Stage Hunk", StageHunk)
                .icon(Lucide::Plus)
                .disabled(!enabled.stage),
        )
        .item(
            MenuItem::action("Revert Hunk", RevertHunk)
                .icon(Lucide::Undo2)
                .disabled(!enabled.revert),
        )
        .item(
            MenuItem::action("Show Hunk", ShowHunk)
                .icon(Lucide::Eye)
                .disabled(!enabled.show),
        )
        .separator()
        .item(
            MenuItem::new("Open Changes")
                .icon(Lucide::GitCompare)
                .disabled(!enabled.git)
                .on_view(&view, |_, _, cx| cx.emit(EditorEvent::ChangesRequested)),
        )
        .item(
            MenuItem::new("View File History")
                .icon(Lucide::Clock)
                .disabled(!enabled.history)
                .on_view(&view, |_, _, cx| cx.emit(EditorEvent::HistoryRequested)),
        )
    })
    .icon(Lucide::GitBranch)
    .disabled(!enabled.git)
}

/// Folding and unfolding at the cursor, or everywhere.
fn fold_menu(enabled: Enabled) -> MenuItem {
    MenuItem::submenu("Fold", move |menu| {
        menu.item(
            MenuItem::action("Fold", Fold)
                .icon(Lucide::FoldVertical)
                .disabled(!enabled.fold),
        )
        .item(
            MenuItem::action("Unfold", Unfold)
                .icon(Lucide::UnfoldVertical)
                .disabled(!enabled.unfold),
        )
        .separator()
        .item(
            MenuItem::action("Fold All", FoldAll)
                .icon(Lucide::ChevronsDownUp)
                .disabled(!enabled.fold_all),
        )
        .item(
            MenuItem::action("Unfold All", UnfoldAll)
                .icon(Lucide::ChevronsUpDown)
                .disabled(!enabled.unfold_all),
        )
        .separator()
        .item(fold_level_menu(enabled))
        .item(
            MenuItem::action("Fold All Block Comments", FoldAllBlockComments)
                .icon(Lucide::MessageSquare)
                .disabled(!enabled.fold_all),
        )
        .item(
            MenuItem::action("Fold All Except Cursor", FoldAllExceptCursor)
                .icon(Lucide::Focus)
                .disabled(!enabled.fold_all),
        )
    })
    .icon(Lucide::FoldVertical)
}

fn level(label: &'static str, action: impl Action, enabled: Enabled) -> MenuItem {
    MenuItem::action(label, action).disabled(!enabled.fold_all)
}

/// Folding every range at one nesting depth.
fn fold_level_menu(enabled: Enabled) -> MenuItem {
    MenuItem::submenu("Fold Level", move |menu| {
        menu.item(level("Level 1", FoldLevel1, enabled))
            .item(level("Level 2", FoldLevel2, enabled))
            .item(level("Level 3", FoldLevel3, enabled))
            .item(level("Level 4", FoldLevel4, enabled))
            .item(level("Level 5", FoldLevel5, enabled))
            .item(level("Level 6", FoldLevel6, enabled))
            .item(level("Level 7", FoldLevel7, enabled))
    })
    .icon(Lucide::Layers)
}

/// Copying where the cursor is, or the selection, in forms made for pasting elsewhere.
fn copy_as_menu(copies: Copies, enabled: Enabled) -> MenuItem {
    let copies = Rc::new(copies);
    MenuItem::submenu("Copy As", move |menu| {
        let item = |label, icon, text: &Option<String>| {
            let text = text.clone();
            MenuItem::new(label)
                .icon(icon)
                .disabled(text.is_none())
                .on_click(move |_, cx| {
                    if let Some(text) = &text {
                        cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
                    }
                })
        };
        menu.item(item("Path:Line", Lucide::Hash, &copies.location))
            .item(item(
                "Relative Path",
                Lucide::ClipboardCopy,
                &copies.relative,
            ))
            .item(item("Markdown Code Block", Lucide::Code, &copies.block))
    })
    .icon(Lucide::ClipboardCopy)
    .disabled(!enabled.location && !enabled.block)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_that_needs_a_server_acts_without_one() {
        let without = Enabled::of(&Facts::default());
        assert!(!without.server);
        let with = Enabled::of(&Facts {
            language_server: true,
            ..Facts::default()
        });
        assert!(with.server);
    }

    #[test]
    fn the_conflict_commands_are_offered_inside_a_conflict_only() {
        assert!(!Enabled::of(&Facts::default()).conflict);
        let inside = Enabled::of(&Facts {
            conflict_here: true,
            ..Facts::default()
        });
        assert!(inside.conflict);
    }

    #[test]
    fn a_definition_in_the_file_is_enough_to_go_to_it() {
        let local = Enabled::of(&Facts {
            local_definition: true,
            ..Facts::default()
        });
        assert!(local.definition && !local.server);
        assert!(!Enabled::of(&Facts::default()).definition);
    }

    #[test]
    fn hunk_commands_need_a_repository_and_a_change_to_act_on() {
        let base = Facts {
            git: true,
            any_hunk: true,
            path: true,
            ..Facts::default()
        };
        let away = Enabled::of(&base);
        assert!(away.show && away.history && away.git);
        assert!(!away.stage && !away.revert, "no change under the cursor");
        let on = Enabled::of(&Facts {
            hunk_here: true,
            ..base
        });
        assert!(on.stage && on.revert);
        let untracked = Enabled::of(&Facts {
            git: false,
            hunk_here: true,
            any_hunk: true,
            path: true,
            ..Facts::default()
        });
        assert!(!untracked.stage && !untracked.show && !untracked.history && !untracked.git);
    }

    #[test]
    fn paste_needs_text_on_the_clipboard_and_the_block_a_selection() {
        let plain = Enabled::of(&Facts::default());
        assert!(!plain.paste && !plain.block && !plain.location);
        let ready = Enabled::of(&Facts {
            clipboard: true,
            selection: true,
            path: true,
            ..Facts::default()
        });
        assert!(ready.paste && ready.block && ready.location);
    }

    #[test]
    fn fold_commands_follow_what_can_fold() {
        assert!(!Enabled::of(&Facts::default()).any_fold());
        let folded = Enabled::of(&Facts {
            folds: FoldOptions {
                unfold: true,
                unfold_all: true,
                ..FoldOptions::default()
            },
            ..Facts::default()
        });
        assert!(folded.any_fold() && folded.unfold && !folded.fold);
    }

    #[test]
    fn locations_count_lines_from_one() {
        assert_eq!(location("src/main.rs", 41), "src/main.rs:42");
        assert_eq!(location("a", 0), "a:1");
    }

    #[test]
    fn code_blocks_are_tagged_and_fenced_beyond_the_text() {
        assert_eq!(
            code_block("rust", "fn main() {}\n"),
            "```rust\nfn main() {}\n```"
        );
        assert_eq!(code_block("", "x"), "```\nx\n```");
        assert_eq!(code_block("md", "a ```b``` c"), "````md\na ```b``` c\n````");
        assert_eq!(code_block("md", "`x`"), "```md\n`x`\n```");
    }

    #[test]
    fn languages_are_tagged_as_code_blocks_name_them() {
        assert_eq!(fence_tag("Rust"), "rust");
        assert_eq!(fence_tag("C++"), "cpp");
        assert_eq!(fence_tag("TSX"), "tsx");
        assert_eq!(fence_tag("Markdown Inline"), "markdowninline");
    }

    #[test]
    fn a_click_inside_the_selection_keeps_it() {
        let ranges = || [3..9, 20..20].into_iter();
        assert!(click_in_selection(ranges(), 3));
        assert!(click_in_selection(ranges(), 6));
        assert!(click_in_selection(ranges(), 9));
        assert!(!click_in_selection(ranges(), 2));
        assert!(!click_in_selection(ranges(), 10));
        // A bare cursor is not a selection to keep.
        assert!(!click_in_selection(ranges(), 20));
    }
}
