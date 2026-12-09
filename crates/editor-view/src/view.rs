//! The editor entity: state, commands, mouse and scroll handling.

use std::ops::Range;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use vireo_editor_core::{
    BoxCorner, Buffer, ClipboardText, DiskFacts, DiskLook, Editor, LoadError, Motion,
    Point as BufferPoint, SaveError, SelectionHistory, Selections,
};
use vireo_language::{CommentSyntax, HighlightSpan, Runnable};
use vireo_ui::gpui::component::ActiveTheme as _;
use vireo_ui::gpui::{
    AnyElement, App, Bounds, ClipboardItem, Context, Div, EntityId, EventEmitter, FocusHandle,
    Focusable, Font, HitboxId, InteractiveElement as _, IntoElement, MouseButton, MouseDownEvent,
    MouseMoveEvent, ParentElement as _, Pixels, Point, Render, ScrollDelta, ScrollEvent,
    SharedString, Stateful, Styled as _, Subscription, Task, Window, div, font, point, px, size,
};
use vireo_ui::menu::ContextMenuExt as _;

use crate::accents::{self, AccentTag};
use crate::actions::{
    AddCursorAbove, AddCursorBelow, BalanceInward, BalanceOutward, CodeActions, CollapseSelections,
    ColumnSelectDown, ColumnSelectLeft, ColumnSelectRight, ColumnSelectUp, Copy, Cut, DeleteLines,
    DeleteWordLeft, DeleteWordRight, DuplicateLines, End, ExpandAbbreviation, Find, FindReferences,
    FindReplace, FormatDocument, FormatSelection, GoToDefinition, GoToMatchingPair, Home,
    JumpToBracket, MoveDown, MoveLeft, MoveLinesDown, MoveLinesUp, MoveRight, MoveToEnd,
    MoveToStart, MoveUp, MoveWordLeft, MoveWordRight, Newline, Outdent, PageDown, PageUp, Paste,
    PastePlain, Redo, RemoveTag, RenameSymbol, SelectAll, SelectDown, SelectEnd, SelectHome,
    SelectLeft, SelectNextOccurrence, SelectPageDown, SelectPageUp, SelectRight, SelectToEnd,
    SelectToStart, SelectUp, SelectWordLeft, SelectWordRight, ShowCompletions,
    ShowInlineSuggestion, Tab, Undo, WrapWithAbbreviation,
};
use crate::appearance::Appearance;
use crate::blame::{BlameCommit, InlineBlame, blame_keys};
use crate::bookmarks::BookmarkGutter;
use crate::censor::Censor;
use crate::changes::{Changes, change_keys};
use crate::chips::{ChipMenu, CopyFilter};
use crate::conflicts::{ConflictState, conflict_keys};
use crate::debug::{BreakpointChange, DebugGutter};
use crate::element::{EditorElement, StickyUi};
use crate::features::{Diagnostic, Features};
use crate::folding::{FoldUi, fold_keys};
use crate::folds::Folds;
use crate::geometry::{
    Granularity, clamp_scroll, count_f32, drag_scroll_speed, floor_index, max_scroll_left,
    max_scroll_top, scroll_for_thumb, thumb,
};
use crate::hover::{hover_keys, hover_pointer};
use crate::inlays::{InlayHint, Inlays};
use crate::inline::InlineState;
use crate::lightbulb::Lightbulb;
use crate::lines::{LineCache, RowSource, ShapedRow, TextStyle, Want};
use crate::menu::{MenuExtra, MenuSource, editor_menu, keyboard_menu_anchor};
use crate::minimap::MinimapState;
use crate::peers::Peers;
use crate::rows::RowMap;
use crate::runs::{RunAction, Runs};
use crate::syntax::{SyntaxState, colored_end};
use crate::wrap::{Rows, move_visually};

const BLINK_INTERVAL: Duration = Duration::from_millis(530);
const DRAG_TICK: Duration = Duration::from_millis(16);
/// Thickness of the scrollbar hit area.
pub(crate) const BAR_THICKNESS: f32 = 10.0;
/// Gap between the scrollbar thumb and the edge of its hit area.
pub(crate) const BAR_INSET: f32 = 2.0;
/// Rows the completion selection jumps on Page Up and Page Down.
const MENU_PAGE: isize = 8;

/// Marks clipboard text that was copied as whole lines.
const LINE_MODE: &str = "vireo-line-mode";
/// Starts the metadata of clipboard text copied from the middle of a line, which goes on with
/// the indentation of that line in columns.
const MID_LINE: &str = "vireo-mid-line:";

/// Changes of an [`EditorView`] that the surrounding UI may want to show.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EditorEvent {
    /// The text changed. A [`EditorEvent::SelectionsChanged`] follows.
    Changed,
    /// The cursors or selections moved.
    SelectionsChanged,
    /// The text was written to its file.
    Saved,
    /// The focus moved from the editor to something else in the window, such as another tab,
    /// a panel or the sidebar.
    FocusLost,
    /// The note about the rest of a large file, which could not be read, was asked to try again.
    RetryLoading,
    /// Completions are wanted at `offset`, after `trigger` was typed or on
    /// request; answer with [`EditorView::show_completions`].
    CompletionRequested {
        /// Byte offset of the cursor.
        offset: usize,
        /// The character just typed, when that prompted the request.
        trigger: Option<char>,
    },
    /// The completion item that asked with `key` is selected and the server
    /// should fill in more of it; answer with [`EditorView::resolve_completion`].
    /// With `immediate` the item was accepted and is waiting for the answer.
    CompletionResolveRequested {
        /// The key the item carries.
        key: u64,
        /// Whether an answer is wanted at once instead of when the selection
        /// has rested.
        immediate: bool,
    },
    /// The wheel was turned with Ctrl held, asking for the text to be made larger when `inward`
    /// and smaller otherwise.
    FontZoomRequested {
        /// Whether to zoom in.
        inward: bool,
    },
    /// The panel beside the completion list was shown or hidden from the
    /// keyboard; the setting should follow.
    CompletionDocsToggled {
        /// Whether the panel is shown now.
        visible: bool,
    },
    /// Information about the symbol at `offset` is wanted; answer with
    /// [`EditorView::show_hover`].
    HoverRequested {
        /// Byte offset of the start of the hovered word.
        offset: usize,
    },
    /// A chip in the text was clicked: `words` are the bytes of text it stands for. `alternate`
    /// is for a click that asks for it to be opened beside the rest, with the middle button
    /// or with the command key held.
    ChipClicked {
        /// The text the chip stands for.
        words: Range<usize>,
        /// Whether to open it to the side.
        alternate: bool,
    },
    /// A link in the hover popup was clicked. Web pages are for the browser;
    /// file URIs and relative paths are for the workspace to open.
    LinkClicked {
        /// The link target as written.
        target: String,
    },
    /// The pointer rests on text that reads as a file path with Ctrl held; answer whether the
    /// file is there with [`EditorView::set_path_link`], which makes it a link.
    PathLinkProbe {
        /// The path as written, with the position after it.
        link: vireo_links::PathLink,
    },
    /// A path in the text that is a link was Ctrl+clicked: the file is to be opened at its
    /// position.
    PathLinkClicked {
        /// The path as written, with the position after it.
        link: vireo_links::PathLink,
    },
    /// The user asked what `diagnostic` means. Its range is in the current text.
    ExplainRequested {
        /// The diagnostic to explain.
        diagnostic: Diagnostic,
    },
    /// The user asked to go to the definition of the symbol at `offset`.
    DefinitionRequested {
        /// Byte offset in the text.
        offset: usize,
    },
    /// The source of the definition of the symbol at `offset` is wanted for the hover popup,
    /// as Ctrl is held; answer with [`EditorView::show_peek`].
    DefinitionPeekRequested {
        /// Byte offset of the start of the hovered word.
        offset: usize,
    },
    /// The user asked to rename the symbol at `offset`.
    RenameRequested {
        /// Byte offset in the text.
        offset: usize,
    },
    /// The user asked where the symbol at `offset` is used.
    ReferencesRequested {
        /// Byte offset in the text.
        offset: usize,
    },
    /// The user asked for a suggestion of text to write at the cursor, with a key; answer with
    /// [`EditorView::set_inline_suggestion`].
    InlineSuggestionRequested,
    /// A piece of a block with an action was clicked: the block `block` of the rows `owner` gave
    /// with [`EditorView::set_blocks`], and the action of the piece.
    BlockClicked {
        /// Who gave the rows.
        owner: SharedString,
        /// The `id` of the block.
        block: usize,
        /// The action of the piece.
        action: usize,
    },
    /// A code lens was clicked: the `item`th title of the `entry`th lens of the last
    /// [`EditorView::set_code_lenses`].
    CodeLensClicked {
        /// Which lens, as the window gave them.
        entry: usize,
        /// Which of the titles on it.
        item: usize,
    },
    /// The user asked to format the document.
    FormatRequested,
    /// The user asked to format the lines `start..end` of the text touches.
    FormatSelectionRequested {
        /// Byte offset of the start of the selection.
        start: usize,
        /// Byte offset of the end of the selection.
        end: usize,
    },
    /// Text was pasted, other than as copied, at the one cursor there was: `range` is where it
    /// ended up in the text at buffer `version`. The surrounding UI may format it, with
    /// [`EditorView::apply_edits_joined`].
    Pasted {
        /// Where the pasted text is.
        range: Range<usize>,
        /// Buffer version the range belongs to.
        version: u64,
    },
    /// The view scrolled vertically, by the user or to follow the cursor.
    Scrolled,
    /// A range was selected to take the user there, as by Go to Line; the
    /// editor must be on show.
    Revealed,
    /// Lines were folded or unfolded.
    FoldsChanged,
    /// The user asked to compare the two sides of a merge conflict: the whole text with the
    /// conflict settled each way.
    ConflictCompareRequested {
        /// Names the current side, as `Current (HEAD)`.
        current_label: String,
        /// The text with the conflict settled as the current side has it.
        current_text: String,
        /// Names the incoming side.
        incoming_label: String,
        /// The text with the conflict settled as the incoming side has it.
        incoming_text: String,
    },
    /// A run button was clicked, or chosen in its menu: `action` is wanted for
    /// `runnable`; answer how it goes with [`EditorView::set_run_states`].
    RunRequested {
        /// The program or test the button belongs to.
        runnable: Runnable,
        /// What to do with it.
        action: RunAction,
    },
    /// The user asked to change the breakpoint on `line`, counted from zero, by clicking its
    /// slot in the gutter or choosing from the menu there; answer with
    /// [`EditorView::set_breakpoints`].
    BreakpointRequested {
        /// The line.
        line: usize,
        /// What to do.
        change: BreakpointChange,
    },
    /// The user clicked the bookmark on `line`, counted from zero, to take it away; answer with
    /// [`EditorView::set_bookmarks`].
    BookmarkRequested {
        /// The line.
        line: usize,
    },
    /// Fixes and refactorings for the selection are wanted; answer with
    /// [`EditorView::show_code_actions`].
    CodeActionsRequested {
        /// Byte offset where the selection starts.
        start: usize,
        /// Byte offset where it ends.
        end: usize,
    },
    /// The user asked to wrap `range`, the selection or the element or line the cursor is in,
    /// in an abbreviation; the window asks which, and answers with
    /// [`EditorView::wrap_with_abbreviation`].
    EmmetWrapRequested {
        /// The text to wrap, as byte offsets.
        range: Range<usize>,
    },
    /// The entry `index` of the list of [`EditorView::show_code_actions`] was chosen.
    CodeActionChosen {
        /// Place of the entry in the list shown.
        index: usize,
    },
    /// The parameters of the call around `offset` are wanted; answer with
    /// [`EditorView::show_signature`].
    SignatureHelpRequested {
        /// Byte offset of the cursor.
        offset: usize,
    },
    /// Who last changed each line is wanted; answer with [`EditorView::set_blame`].
    BlameRequested,
    /// The full message of commit `id` is wanted for the blame card; answer with
    /// [`EditorView::set_commit_details`].
    CommitDetailsRequested {
        /// Full object id of the commit.
        id: String,
    },
    /// The user asked to see what `commit` changed in this file.
    CommitChangesRequested {
        /// The commit, as the blame knows it.
        commit: BlameCommit,
    },
    /// The user asked to compare the file with the last commit.
    ChangesRequested,
    /// The user asked for the commits that changed the file.
    HistoryRequested,
    /// The user asked to keep a todo or an idea about the line of the cursor, which the
    /// workspace asks about and keeps in the scratchpad.
    ScratchRequested,
    /// The user asked to stage the changes in `rows` of the text at buffer `version`; the
    /// workspace stages them in the index and tells nothing back unless it fails.
    StageHunks {
        /// Buffer version the rows belong to.
        version: u64,
        /// Changed rows of the text, one range for each hunk.
        rows: Vec<Range<u32>>,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Axis {
    Vertical,
    Horizontal,
}

/// Geometry of the last painted frame, used to interpret input.
#[derive(Clone, Copy)]
pub(crate) struct Layout {
    pub bounds: Bounds<Pixels>,
    pub line_height: f32,
    pub gutter: f32,
    /// Width of the fold column inside the gutter.
    pub folds: f32,
    /// Where the minimap is, beside `bounds`, when it shows.
    pub minimap: Option<Bounds<Pixels>>,
}

impl Layout {
    pub(crate) fn text_width(&self) -> f32 {
        (self.bounds.size.width.as_f32() - self.gutter).max(0.0)
    }

    pub(crate) fn height(&self) -> f32 {
        self.bounds.size.height.as_f32()
    }
}

#[derive(Clone)]
pub(crate) struct Bar {
    pub axis: Axis,
    pub track: Bounds<Pixels>,
    pub thumb: Bounds<Pixels>,
}

pub(crate) struct SelectionDrag {
    pub shape: DragShape,
    /// The mouse button held down, which ends the drag when released.
    pub button: MouseButton,
    pub position: Point<Pixels>,
}

/// What a selection drag selects.
#[derive(Clone)]
pub(crate) enum DragShape {
    /// Text from an anchor, by characters, words or lines.
    Text {
        granularity: Granularity,
        anchor: Range<usize>,
    },
    /// The box of cells between a corner and the pointer.
    Box { anchor: BoxCorner },
}

pub(crate) enum Drag {
    Selection(SelectionDrag),
    Thumb {
        axis: Axis,
        grab: f32,
    },
    /// The slider of the minimap, held `grab` pixels from its top.
    Minimap {
        grab: f32,
    },
}

/// A code editor view over an [`Editor`].
pub struct EditorView {
    pub(crate) editor: Editor,
    pub(crate) id: EntityId,
    /// The views of the same document, this one among them.
    pub(crate) peers: Peers,
    pub(crate) path: Option<PathBuf>,
    pub(crate) focus_handle: FocusHandle,
    pub(crate) lines: LineCache,
    /// Values of a dotenv file drawn as bullets.
    pub(crate) censor: Censor,
    pub(crate) style: Option<TextStyle>,
    pub(crate) layout: Option<Layout>,
    pub(crate) scroll_top: f32,
    pub(crate) scroll_left: f32,
    /// Vertical scroll last announced with [`EditorEvent::Scrolled`].
    pub(crate) reported_scroll: f32,
    /// Widest line shaped so far; the horizontal scroll extent. It only
    /// grows until the font changes, since measuring every line of a large
    /// file on each edit would cost more than the accuracy is worth.
    pub(crate) max_line_width: f32,
    pub(crate) reveal_pending: bool,
    /// The line shown by [`EditorView::peek_line`], which is tinted.
    pub(crate) peeked: Option<usize>,
    pub(crate) marked: Option<Range<usize>>,
    pub(crate) cursor_visible: bool,
    pub(crate) hover_bar: Option<Axis>,
    pub(crate) dragging_bar: Option<Axis>,
    pub(crate) minimap: MinimapState,
    pub(crate) syntax: SyntaxState,
    /// The selections from before the selection last grew, to shrink back to.
    pub(crate) selection_history: SelectionHistory,
    /// Whether long lines wrap at the edge of the view.
    pub(crate) soft_wrap: bool,
    /// Cursor, gutter and whitespace choices.
    pub(crate) appearance: Appearance,
    pub(crate) rows: RowMap,
    /// What can fold, and what is folded.
    pub(crate) folds: Folds,
    /// What the view keeps of folding besides the folds themselves.
    pub(crate) fold_ui: FoldUi,
    /// Where the diagnostics written after lines were drawn.
    pub(crate) inline: InlineState,
    /// The play buttons in the gutter.
    pub(crate) runs: Runs,
    /// The dots of breakpoints and the line the program is stopped on.
    pub(crate) debug: DebugGutter,
    /// The bookmarks in the gutter.
    pub(crate) bookmarks: BookmarkGutter,
    /// The note about the rest of a large file, which is being read.
    pub(crate) loading_ui: crate::loading::LoadingUi,
    /// The lightbulb of the line of the cursor.
    pub(crate) lightbulb: Lightbulb,
    /// The headers pinned over the top of the text.
    pub(crate) sticky: StickyUi,
    pub(crate) features: Features,
    /// How the text differs from the last commit.
    pub(crate) changes: Changes,
    /// The merge conflicts in the text.
    pub(crate) conflicts: ConflictState,
    /// Who last changed the line at the cursor.
    pub(crate) blame: InlineBlame,
    /// Inlay hints shown inside the text.
    pub(crate) inlays: Inlays,
    /// Where the chips in view are, and the words each stands for, as of the last frame.
    pub(crate) chip_hits: Vec<(Bounds<Pixels>, Range<usize>)>,
    /// The chip under the pointer, by its place in `chip_hits`.
    pub(crate) chip_hover: Option<usize>,
    /// Links in the text, found while Ctrl is held.
    pub(crate) links: crate::links::Links,
    /// How copied text is rewritten before it is put on the clipboard.
    pub(crate) copy_filter: Option<CopyFilter>,
    /// The menu a right click on a chip opens.
    pub(crate) chip_menu: Option<ChipMenu>,
    /// Where the right-click menu asks what the window around the view knows.
    pub(crate) menu_source: Option<MenuSource>,
    pub(crate) menu_extra: Option<MenuExtra>,
    /// Marks other parts of the program draw on lines.
    pub(crate) adorned: crate::adornments::Adorned,
    /// Rows between lines that hold something other than text, such as code lenses.
    pub(crate) blocks: crate::blocks::Blocks,
    /// The pointer over the pieces of those rows.
    pub(crate) block_ui: crate::block_view::BlockUi,
    /// Where the keyboard is opening the menu, for the build that follows.
    pub(crate) menu_origin: Option<Point<Pixels>>,
    pub(crate) find: Option<crate::find::FindBar>,
    /// Highlights of the rows painted this frame, as `(byte range, spans)`,
    /// so shaping them does not query the tree once per row.
    pub(crate) frame_highlights: Vec<(Range<usize>, Vec<HighlightSpan>)>,
    /// The tags whose comments are tinted; none while the accents are off.
    pub(crate) comment_accents: Arc<[AccentTag]>,
    pub(crate) drag: Option<Drag>,
    /// Where files dragged over the text would be dropped.
    pub(crate) drop_caret: Option<crate::drop_caret::DropCaret>,
    blink: Task<()>,
    pub(crate) drag_ticks: Task<()>,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<EditorEvent> for EditorView {}

impl Focusable for EditorView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl EditorView {
    /// The font the text of this editor is drawn in, which the popups over it share: the font of
    /// the window it is in, as of the last time it was drawn, with its ligatures.
    pub(crate) fn code_font(&self, cx: &App) -> Font {
        self.style.as_ref().map_or_else(
            || font(cx.theme().mono_font_family.clone()),
            |style| style.font.clone(),
        )
    }

    /// Creates a view that edits `editor`.
    pub fn new(editor: Editor, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus_handle = cx.focus_handle();
        let subscriptions = vec![
            cx.on_focus(&focus_handle, window, |this, window, cx| {
                this.restart_blink(window, cx);
            }),
            cx.on_blur(&focus_handle, window, |this, _, cx| this.stop_blink(cx)),
            // Whatever takes the focus away, a picker or a dialog, is over the popups: they would
            // stay over it. Focus that goes into a popup, to select its text, stays inside.
            cx.on_focus_out(&focus_handle, window, |this, _, _, cx| {
                this.dismiss_popups(cx);
                cx.emit(EditorEvent::FocusLost);
            }),
            cx.observe_window_activation(window, |this, window, cx| {
                if window.is_window_active() {
                    this.restart_blink(window, cx);
                } else {
                    this.stop_blink(cx);
                }
            }),
        ];
        Self {
            editor,
            id: cx.entity_id(),
            peers: Peers::of(cx.weak_entity()),
            path: None,
            focus_handle,
            lines: LineCache::default(),
            censor: Censor::default(),
            chip_hits: Vec::new(),
            chip_hover: None,
            links: crate::links::Links::default(),
            copy_filter: None,
            chip_menu: None,
            style: None,
            layout: None,
            scroll_top: 0.0,
            scroll_left: 0.0,
            reported_scroll: 0.0,
            max_line_width: 0.0,
            reveal_pending: false,
            peeked: None,
            marked: None,
            cursor_visible: true,
            hover_bar: None,
            dragging_bar: None,
            minimap: MinimapState::default(),
            syntax: SyntaxState::default(),
            selection_history: SelectionHistory::default(),
            soft_wrap: false,
            appearance: Appearance::default(),
            rows: RowMap::default(),
            folds: Folds::default(),
            fold_ui: FoldUi::default(),
            inline: InlineState::default(),
            runs: Runs::default(),
            debug: DebugGutter::default(),
            bookmarks: BookmarkGutter::default(),
            loading_ui: crate::loading::LoadingUi::default(),
            lightbulb: Lightbulb::default(),
            sticky: StickyUi::default(),
            features: Features::default(),
            changes: Changes::default(),
            conflicts: ConflictState::default(),
            blame: InlineBlame::default(),
            inlays: Inlays::default(),
            menu_source: None,
            menu_extra: None,
            adorned: crate::adornments::Adorned::default(),
            blocks: crate::blocks::Blocks::default(),
            block_ui: crate::block_view::BlockUi::default(),
            menu_origin: None,
            find: None,
            frame_highlights: Vec::new(),
            comment_accents: Arc::from([]),
            drag: None,
            drop_caret: None,
            blink: Task::ready(()),
            drag_ticks: Task::ready(()),
            _subscriptions: subscriptions,
        }
    }

    /// The line at the top of the view, with the fraction of it scrolled
    /// past; 0 before the first layout, unless a line was asked for with
    /// [`EditorView::restore_scroll`].
    pub fn top_line(&self) -> f32 {
        if let Some(line) = self.fold_ui.anchor {
            return line;
        }
        let Some(layout) = self.layout else {
            return 0.0;
        };
        let rows = self.scroll_top / layout.line_height;
        let (line, row) = self.rows.locate_slot(floor_index(rows));
        let span = self.rows.slot_rows(line).max(1);
        count_f32(line) + (count_f32(row) + rows.fract()) / count_f32(span)
    }

    /// Scrolls so that `line`, which may be fractional, is at the top.
    pub fn scroll_to_line(&mut self, line: f32, cx: &mut Context<Self>) {
        if self.layout.is_none() {
            return;
        }
        if self.set_scroll(self.scroll_for_line(line), self.scroll_left) {
            // Asked for, so not announced back.
            self.reported_scroll = self.scroll_top;
            cx.notify();
        }
    }

    /// The vertical scroll that puts `line`, which may be fractional, at
    /// the top.
    pub(crate) fn scroll_for_line(&self, line: f32) -> f32 {
        let Some(layout) = self.layout else {
            return 0.0;
        };
        let index = floor_index(line);
        let fraction = line - count_f32(index);
        let row = count_f32(self.rows.slot_start(index))
            + fraction * count_f32(self.rows.slot_rows(index));
        row * layout.line_height
    }

    /// Measures the rows of lines changed since the last frame and leaves
    /// out the lines that are folded.
    pub(crate) fn update_rows(&mut self, columns: Option<usize>, tab_width: usize) {
        self.rows.update(
            &self.editor.buffer(),
            columns,
            tab_width,
            &self.inlays,
            self.folds.hidden(),
            &self.blocks,
        );
    }

    /// Whether long lines wrap at the edge of the view.
    pub fn soft_wrap(&self) -> bool {
        self.soft_wrap
    }

    /// Wraps long lines at the edge of the view instead of scrolling
    /// sideways, or stops.
    pub fn set_soft_wrap(&mut self, wrap: bool, cx: &mut Context<Self>) {
        if self.soft_wrap != wrap {
            self.soft_wrap = wrap;
            self.scroll_left = 0.0;
            cx.notify();
        }
    }

    /// Tints the comments that start with one of `tags`, such as `TODO` or
    /// `!`, in the tag's color; none shows comments as they are.
    pub fn set_comment_accents(&mut self, tags: &Arc<[AccentTag]>, cx: &mut Context<Self>) {
        if self.comment_accents != *tags {
            self.comment_accents = Arc::clone(tags);
            cx.notify();
        }
    }

    /// How the view looks now.
    pub fn appearance(&self) -> Appearance {
        self.appearance
    }

    /// Changes the cursor, the line numbers, the whitespace marks and the
    /// highlights of the view.
    pub fn set_appearance(
        &mut self,
        appearance: Appearance,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        if self.appearance == appearance {
            return;
        }
        let blink_changed = self.appearance.cursor_blinking != appearance.cursor_blinking;
        let folding_changed = self.appearance.folding != appearance.folding
            || self.appearance.sticky_scroll != appearance.sticky_scroll;
        let runs_changed = self.appearance.run_buttons != appearance.run_buttons;
        self.appearance = appearance;
        if runs_changed {
            self.refresh_runnables();
        }
        if blink_changed {
            self.restart_blink(window, cx);
        }
        if folding_changed {
            self.folding_changed(cx);
        }
        cx.notify();
    }

    /// Replaces the inlay hints: text such as inferred types shown inside
    /// the code without being part of it. Offsets refer to the text at
    /// buffer `version`; later edits move them along, and hints in text an
    /// edit replaced are dropped.
    pub fn set_inlay_hints(&mut self, version: u64, hints: Vec<InlayHint>, cx: &mut Context<Self>) {
        self.tell_peers(cx, {
            let hints = hints.clone();
            move |peer, cx| peer.take_inlay_hints(version, hints.clone(), cx)
        });
        self.take_inlay_hints(version, hints, cx);
    }

    fn take_inlay_hints(&mut self, version: u64, hints: Vec<InlayHint>, cx: &mut Context<Self>) {
        if self.inlays.set(&self.editor.buffer(), version, hints) {
            cx.notify();
        }
    }

    /// Moves the inlay hints along the edits made since the last frame.
    pub(crate) fn sync_inlays(&mut self) {
        self.inlays.sync(&self.editor.buffer());
    }

    /// Whether the document is a list of `KEY=value` pairs whose values can
    /// be hidden, such as a `.env` file.
    pub fn holds_secrets(&self) -> bool {
        self.language()
            .is_some_and(|language| language.holds_secrets())
    }

    /// Whether the values of a dotenv file are hidden, apart from the one a
    /// cursor is in.
    pub fn hides_values(&self) -> bool {
        self.censor.enabled()
    }

    /// Hides the values of a dotenv file, or shows them. The text is the
    /// same either way: only how lines are drawn changes.
    pub fn set_hides_values(&mut self, hide: bool, cx: &mut Context<Self>) {
        if self.censor.set_enabled(hide) {
            cx.notify();
        }
    }

    /// Brings the hidden values up to date with the text and the cursors.
    pub(crate) fn sync_censor(&mut self) {
        let applies = self.holds_secrets();
        self.censor
            .sync(applies, &self.editor.buffer(), self.editor.selections());
    }

    /// The edited document.
    pub fn editor(&self) -> &Editor {
        &self.editor
    }

    /// Mutable access to the document for commands the view does not
    /// bind itself. Marks the view for repaint but emits no events.
    pub fn editor_mut(&mut self, cx: &mut Context<Self>) -> &mut Editor {
        self.reveal_pending = true;
        cx.notify();
        &mut self.editor
    }

    /// The file this document is saved to, if it has one.
    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    /// Sets the file this document is saved to, and picks the language
    /// for it when the file type changes. The other views of the document
    /// take the path and the language too.
    pub fn set_path(&mut self, path: Option<PathBuf>, cx: &mut Context<Self>) {
        let extension = |path: Option<&Path>| path.and_then(Path::extension).map(ToOwned::to_owned);
        let file_type_changed = self.language().is_none()
            || extension(self.path.as_deref()) != extension(path.as_deref());
        // Only this view picks the language, and tells the others: one that did it on being told
        // would tell this view back while it is still being updated.
        self.tell_peers(cx, {
            let path = path.clone();
            move |peer, _| peer.path.clone_from(&path)
        });
        self.path = path;
        if file_type_changed {
            let path = self.path.clone();
            self.detect_language(path.as_deref(), cx);
        }
    }

    /// Writes the document to its path and emits [`EditorEvent::Saved`].
    ///
    /// Returns `None` when no path is set.
    pub fn save(&mut self, cx: &mut Context<Self>) -> Option<Result<(), SaveError>> {
        let path = self.path.clone()?;
        let result = self.editor.save(&path);
        if result.is_ok() {
            cx.emit(EditorEvent::Saved);
            cx.notify();
        }
        Some(result)
    }

    /// Whether another program changed the file since the document read or
    /// wrote it, so that saving would replace its changes; see
    /// [`Editor::changed_on_disk`].
    pub fn changed_on_disk(&mut self) -> bool {
        let Some(path) = self.path.clone() else {
            return false;
        };
        self.editor.changed_on_disk(&path)
    }

    /// What the file system said of the document's file, for telling whether
    /// another program changed it since; see [`Editor::disk_look`]. For a file
    /// that is not on this machine's disk, where the caller asks the file
    /// system itself.
    pub fn disk_look(&self, facts: Option<DiskFacts>) -> DiskLook {
        self.path.as_deref().map_or(DiskLook::Unchanged, |path| {
            self.editor.disk_look(path, facts)
        })
    }

    /// Whether the document's file, which was read as `bytes`, was changed by
    /// another program; see [`Editor::disk_judge`].
    pub fn disk_judge(&mut self, facts: DiskFacts, bytes: &[u8]) -> bool {
        let Some(path) = self.path.clone() else {
            return false;
        };
        self.editor.disk_judge(&path, facts, bytes)
    }

    /// Notes what the file system says of the document's file now that it holds
    /// the text as it is, as after writing it elsewhere than on this machine.
    pub fn note_disk(&mut self, facts: Option<DiskFacts>) {
        if let Some(path) = self.path.clone() {
            self.editor.note_disk(&path, facts);
        }
    }

    /// Moves the document to the file it was renamed to, which is the same
    /// file with the same content: what other programs change in it still
    /// counts. Not for Save As, which writes another file.
    pub fn rename_to(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        self.editor.follow_rename(&path);
        self.set_path(Some(path), cx);
    }

    /// Reloads the document from its file after an outside change.
    ///
    /// Returns whether the text changed; `Ok(false)` also when no path is
    /// set or the file matches the buffer, as after the editor's own save.
    pub fn reload(&mut self, window: &Window, cx: &mut Context<Self>) -> Result<bool, LoadError> {
        let Some(path) = self.path.clone() else {
            return Ok(false);
        };
        // The file may now hold conflicts a merge just wrote; every view of the document looks
        // again, as the reload leaves no edits to follow.
        self.run(false, window, cx, |editor| editor.reload(&path))
    }

    /// Like [`reload`](Self::reload) for a file that was read elsewhere,
    /// such as over the network; `bytes` is its new content and `disk` what the
    /// file system said of it before it was read.
    pub fn reload_from_bytes(
        &mut self,
        bytes: &[u8],
        disk: Option<DiskFacts>,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Result<bool, LoadError> {
        let Some(path) = self.path.clone() else {
            return Ok(false);
        };
        self.run(false, window, cx, |editor| {
            editor.reload_from_bytes(bytes, &path, disk)
        })
    }

    /// Puts the whole file, `loaded`, in the place of the start of it that the view was made
    /// from, as [`Editor::finish_loading`] does; what is on screen stays where it is. Returns
    /// whether the text changed.
    pub fn finish_loading(
        &mut self,
        loaded: Buffer,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> bool {
        self.loading_ended();
        self.run(false, window, cx, |editor| editor.finish_loading(loaded))
    }

    /// Whether the view shows only the start of a file that is still being read, and so cannot
    /// be edited or saved yet.
    pub fn is_loading(&self) -> bool {
        self.editor.buffer().is_partial()
    }

    /// Whether the rest of the file is being read right now: [`Self::is_loading`], but not once
    /// the read has failed, when nothing is going on any more.
    pub fn is_reading(&self) -> bool {
        self.editor
            .buffer()
            .progress()
            .is_some_and(|progress| progress.failure().is_none())
    }

    /// Selects `range` (byte offsets, clamped to the text) and scrolls it
    /// into view.
    pub fn select_range(&mut self, range: Range<usize>, window: &Window, cx: &mut Context<Self>) {
        self.apply(window, cx, |editor| {
            let len = editor.buffer().len();
            editor.set_cursor(range.start.min(len), false);
            editor.set_cursor(range.end.min(len), true);
        });
        cx.emit(EditorEvent::Revealed);
    }

    // Edits close the hover popup and narrow, or close, the completion
    // menu; plain cursor moves out of the word close it too.
    fn features_after_edit(&mut self, changed: bool, cx: &mut Context<Self>) {
        self.clear_hover();
        self.follow_signature();
        if self.features.menu_open() {
            if changed && self.features.choosing() {
                self.features.close_menu();
            } else if changed && self.features.token_menu_open() {
                // The items of a path menu are for what was typed: the window asks again.
                let offset = self.editor.selections().newest().head;
                cx.emit(EditorEvent::CompletionRequested {
                    offset,
                    trigger: None,
                });
            } else if changed {
                self.refilter();
                self.request_resolve(false, cx);
            } else {
                self.close_menu_if_left();
            }
        }
    }

    /// Marks the text as saved, for saves the caller performs itself, such
    /// as over the network, and emits [`EditorEvent::Saved`].
    pub fn mark_saved(&mut self, cx: &mut Context<Self>) {
        self.editor.mark_saved();
        cx.emit(EditorEvent::Saved);
        cx.notify();
    }

    /// Forgets the saved state after a save started with
    /// [`EditorView::mark_saved`] failed, so the text reads as modified.
    pub fn mark_unsaved(&mut self, cx: &mut Context<Self>) {
        self.editor.mark_unsaved();
        cx.emit(EditorEvent::Changed);
        cx.notify();
    }

    /// Tidies the text before it is written, as the user's settings ask:
    /// trailing whitespace removed, a final line break added.
    pub fn prepare_for_save(
        &mut self,
        trim_trailing_whitespace: bool,
        final_newline: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        if trim_trailing_whitespace || final_newline {
            self.apply(window, cx, |editor| {
                editor.prepare_for_save(trim_trailing_whitespace, final_newline);
            });
        }
    }

    /// Applies edits from elsewhere, such as a rename or formatting, as one
    /// undo step. Returns false when they do not fit the current text.
    pub fn apply_edits(
        &mut self,
        edits: Vec<vireo_editor_core::Edit>,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> bool {
        self.apply(window, cx, |editor| editor.apply_edits(edits))
    }

    /// Applies edits that belong with the last change, such as formatting what was just pasted,
    /// as part of its undo step. Returns false, changing nothing, when the text has moved on
    /// from buffer `version` or the edits do not fit it.
    pub fn apply_edits_joined(
        &mut self,
        edits: Vec<vireo_editor_core::Edit>,
        version: u64,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> bool {
        self.editor.buffer().version() == version
            && self.apply(window, cx, |editor| editor.apply_edits_joined(edits))
    }

    /// Types `text` at every cursor, replacing selections, as one edit.
    pub fn insert_text(&mut self, text: &str, window: &Window, cx: &mut Context<Self>) {
        self.apply(window, cx, |editor| editor.insert(text));
    }

    // ---- change tracking ----

    pub(crate) fn apply<R>(
        &mut self,
        window: &Window,
        cx: &mut Context<Self>,
        edit: impl FnOnce(&mut Editor) -> R,
    ) -> R {
        self.run(true, window, cx, edit)
    }

    /// Runs `edit` and reports what it changed. Drags pass `reveal = false`
    /// so the pointer, not the cursor margin, drives scrolling.
    pub(crate) fn run<R>(
        &mut self,
        reveal: bool,
        window: &Window,
        cx: &mut Context<Self>,
        edit: impl FnOnce(&mut Editor) -> R,
    ) -> R {
        let version = self.editor.buffer().version();
        let before: Selections = self.editor.selections().clone();
        let result = edit(&mut self.editor);
        if self.editor.take_refused() {
            self.note_refused(cx);
        }
        let changed = self.editor.buffer().version() != version;
        self.keep_off_chips((!changed).then_some(&before));
        let moved = *self.editor.selections() != before;
        if changed || moved {
            self.drop_suggestion();
            self.sync_folds();
            self.reveal_cursors();
            if changed {
                self.schedule_fold_ranges(cx);
            }
            if changed && self.find.is_some() {
                self.refresh_find(false, false, window, cx);
            }
            self.features_after_edit(changed, cx);
            if changed {
                self.update_mirrors(window, cx);
            }
            self.blame_moved(cx);
            self.marked = None;
            self.reveal_pending |= reveal;
            self.restart_blink(window, cx);
            if changed {
                window.notify_text_input_changed(&self.focus_handle);
                self.text_changed(window, cx);
                cx.emit(EditorEvent::Changed);
            }
            window.notify_text_selection_changed(&self.focus_handle);
            cx.emit(EditorEvent::SelectionsChanged);
            cx.notify();
        }
        result
    }

    // ---- cursor blink ----

    fn restart_blink(&mut self, window: &Window, cx: &mut Context<Self>) {
        self.cursor_visible = true;
        if !self.appearance.cursor_blinking || !self.focus_handle.is_focused(window) {
            // Replacing the task cancels the timer; a steady cursor has none.
            self.blink = Task::ready(());
            cx.notify();
            return;
        }
        // Replacing the task cancels the previous timer, so every edit or
        // move restarts the visible phase.
        self.blink = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(BLINK_INTERVAL).await;
                let toggled = this.update(cx, |this, cx| {
                    this.cursor_visible = !this.cursor_visible;
                    cx.notify();
                });
                if toggled.is_err() {
                    break;
                }
            }
        });
        cx.notify();
    }

    fn stop_blink(&mut self, cx: &mut Context<Self>) {
        self.blink = Task::ready(());
        self.cursor_visible = true;
        cx.notify();
    }

    // ---- scrolling ----

    pub(crate) fn scroll_limits(&self) -> Option<(f32, f32)> {
        let layout = self.layout?;
        let content = self.max_line_width + self.style.as_ref()?.digit_width;
        let max_left = if self.rows.columns().is_some() {
            0.0
        } else {
            max_scroll_left(content, layout.text_width())
        };
        Some((
            max_scroll_top(self.rows.total(), layout.line_height),
            max_left,
        ))
    }

    /// Scrolls to the given offsets, clamped; returns whether anything moved.
    pub(crate) fn set_scroll(&mut self, top: f32, left: f32) -> bool {
        let Some((max_top, max_left)) = self.scroll_limits() else {
            return false;
        };
        let top = clamp_scroll(top, max_top);
        let left = clamp_scroll(left, max_left);
        let moved = (top - self.scroll_top).abs() > 0.01 || (left - self.scroll_left).abs() > 0.01;
        self.scroll_top = top;
        self.scroll_left = left;
        if moved {
            self.clear_hover();
            self.dismiss_blame_card();
        }
        moved
    }

    /// Scrolls by the wheel, and whether the editor took the turn: it did when text moved, or
    /// when the turn zoomed the font. At the end of the text it did not, and what holds the editor
    /// is to have the turn.
    pub(crate) fn scroll_wheel(&mut self, event: &ScrollEvent, cx: &mut Context<Self>) -> bool {
        let Some(layout) = self.layout else {
            return false;
        };
        let mut delta = event.delta.pixel_delta(px(layout.line_height));
        if vireo_ui::primary_held(&event.modifiers) && self.appearance.mouse_wheel_zoom {
            if delta.y != px(0.0) {
                cx.emit(EditorEvent::FontZoomRequested {
                    inward: delta.y > px(0.0),
                });
            }
            return true;
        }
        if matches!(event.delta, ScrollDelta::Pixels(_)) {
            // Touchpads rarely scroll along one axis exactly; locking to the
            // dominant axis stops text from drifting sideways.
            if delta.y.abs() >= delta.x.abs() {
                delta.x = px(0.0);
            } else {
                delta.y = px(0.0);
            }
        }
        if event.modifiers.shift && delta.x == px(0.0) {
            delta = point(delta.y, px(0.0));
        }
        let moved = self.set_scroll(
            self.scroll_top - delta.y.as_f32(),
            self.scroll_left - delta.x.as_f32(),
        );
        if moved {
            cx.notify();
        }
        moved
    }

    pub(crate) fn bar(&self, axis: Axis) -> Option<Bar> {
        let layout = self.layout?;
        let (max_top, max_left) = self.scroll_limits()?;
        let origin = layout.bounds.origin;
        let width = layout.bounds.size.width.as_f32();
        let inset = BAR_INSET;
        let (track, thumb_bounds) = match axis {
            Axis::Vertical => {
                let height = layout.height();
                let (start, length) = thumb(self.scroll_top, max_top, height, height)?;
                let x = origin.x + px(width - BAR_THICKNESS);
                (
                    Bounds::new(point(x, origin.y), size(px(BAR_THICKNESS), px(height))),
                    Bounds::new(
                        point(x + px(inset), origin.y + px(start)),
                        size(px(BAR_THICKNESS - 2.0 * inset), px(length)),
                    ),
                )
            }
            Axis::Horizontal => {
                let text_width = layout.text_width();
                let (start, length) = thumb(self.scroll_left, max_left, text_width, text_width)?;
                let x = origin.x + px(layout.gutter);
                let y = origin.y + px(layout.height() - BAR_THICKNESS);
                (
                    Bounds::new(point(x, y), size(px(text_width), px(BAR_THICKNESS))),
                    Bounds::new(
                        point(x + px(start), y + px(inset)),
                        size(px(length), px(BAR_THICKNESS - 2.0 * inset)),
                    ),
                )
            }
        };
        Some(Bar {
            axis,
            track,
            thumb: thumb_bounds,
        })
    }

    pub(crate) fn bar_at(&self, position: Point<Pixels>) -> Option<Bar> {
        [Axis::Vertical, Axis::Horizontal]
            .into_iter()
            .filter_map(|axis| self.bar(axis))
            .find(|bar| bar.track.contains(&position))
    }

    fn drag_thumb(
        &mut self,
        axis: Axis,
        grab: f32,
        position: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        let Some(bar) = self.bar(axis) else { return };
        let Some((max_top, max_left)) = self.scroll_limits() else {
            return;
        };
        let (cursor, track_start, track_length, thumb_length, max) = match axis {
            Axis::Vertical => (
                position.y,
                bar.track.top(),
                bar.track.size.height,
                bar.thumb.size.height,
                max_top,
            ),
            Axis::Horizontal => (
                position.x,
                bar.track.left(),
                bar.track.size.width,
                bar.thumb.size.width,
                max_left,
            ),
        };
        let scroll = scroll_for_thumb(
            (cursor - track_start).as_f32() - grab,
            thumb_length.as_f32(),
            track_length.as_f32(),
            max,
        );
        let moved = match axis {
            Axis::Vertical => self.set_scroll(scroll, self.scroll_left),
            Axis::Horizontal => self.set_scroll(self.scroll_top, scroll),
        };
        if moved {
            cx.notify();
        }
    }

    // ---- hit testing ----

    pub(crate) fn shaped_row(&mut self, row: usize, window: &Window) -> Option<Rc<ShapedRow>> {
        let style = self.style.as_ref()?;
        let buffer = self.editor.buffer();
        self.inlays.sync(&buffer);
        let marked = marked_columns(&buffer, self.marked.as_ref(), row);
        let (syntax, inlays) = (&self.syntax, &self.inlays);
        let frame = self.frame_highlights.as_slice();
        let censor = &self.censor;
        let tags = &self.comment_accents;
        let source = |columns: Option<&Range<usize>>| {
            let highlights = row_highlights(&buffer, syntax, frame, row, columns);
            RowSource {
                // The comments of a very long line are not looked for.
                accents: if columns.is_some() {
                    Vec::new()
                } else {
                    row_accents(&buffer, row, &highlights, syntax, tags)
                },
                highlights,
                hints: inlays.line(buffer.rope(), row),
                hidden: censor.hidden_on(row),
            }
        };
        // A very long line is shaped where the view is.
        let view = self.layout.map_or((px(0.0), px(0.0)), |layout| {
            (
                px(self.scroll_left),
                px(self.scroll_left + layout.text_width()),
            )
        });
        let want = Want { marked, view };
        Some(self.lines.row(&buffer, row, style, want, source, window))
    }

    pub(crate) fn offset_for_position(
        &mut self,
        position: Point<Pixels>,
        window: &Window,
    ) -> Option<usize> {
        let layout = self.layout?;
        let (row, sub_row) = self.line_at(position, layout);
        let x = self.text_x(position, layout);
        let shaped = self.shaped_row(row, window)?;
        let column = shaped.column_at(sub_row, px(x.max(0.0)));
        Some(
            self.editor
                .buffer()
                .point_to_offset(BufferPoint { row, column }),
        )
    }

    /// The line under `position` and the wrapped row of it; a position above
    /// or below the text counts as the first or last row.
    pub(crate) fn line_at(&self, position: Point<Pixels>, layout: Layout) -> (usize, usize) {
        let y = (position.y - layout.bounds.top())
            .as_f32()
            .clamp(0.0, (layout.height() - 1.0).max(0.0));
        let last_line = self.editor.buffer().line_count().saturating_sub(1);
        let last_row = self.rows.total().saturating_sub(1);
        let display = floor_index((y + self.scroll_top) / layout.line_height).min(last_row);
        let (row, sub_row) = self.rows.locate(display);
        (row.min(last_line), sub_row)
    }

    /// Horizontal distance of `position` from the start of the text, scroll
    /// included; negative over the gutter.
    pub(crate) fn text_x(&self, position: Point<Pixels>, layout: Layout) -> f32 {
        (position.x - layout.bounds.left()).as_f32() - layout.gutter + self.scroll_left
    }

    /// Top-left corner in window coordinates of the character at `offset`.
    pub(crate) fn position_of(&mut self, offset: usize, window: &Window) -> Option<Point<Pixels>> {
        let layout = self.layout?;
        let at = self.editor.buffer().offset_to_point(offset);
        let shaped = self.shaped_row(at.row, window)?;
        let (row, x) = shaped.place(at.column);
        let x = layout.bounds.left() + px(layout.gutter) + x - px(self.scroll_left);
        let row = self.rows.start_of(at.row) + row;
        let y = layout.bounds.top() + px(count_f32(row) * layout.line_height - self.scroll_top);
        Some(point(x, y))
    }

    // ---- mouse ----

    pub(crate) fn mouse_down(
        &mut self,
        event: &MouseDownEvent,
        hitbox: HitboxId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !matches!(event.button, MouseButton::Left | MouseButton::Middle) {
            return;
        }
        window.focus(&self.focus_handle, cx);
        if self.click_chip(event, cx) {
            return;
        }
        let Some(layout) = self.layout else { return };
        if event.button == MouseButton::Middle {
            self.start_box_drag(event, hitbox, window, cx);
            return;
        }

        if self.over_minimap(event.position) {
            self.minimap_press(event, hitbox, window, cx);
            return;
        }
        if let Some(bar) = self.bar_at(event.position) {
            let (cursor, thumb_start, thumb_length) = match bar.axis {
                Axis::Vertical => (event.position.y, bar.thumb.top(), bar.thumb.size.height),
                Axis::Horizontal => (event.position.x, bar.thumb.left(), bar.thumb.size.width),
            };
            let grab = if bar.thumb.contains(&event.position) {
                (cursor - thumb_start).as_f32()
            } else {
                thumb_length.as_f32() / 2.0
            };
            self.drag = Some(Drag::Thumb {
                axis: bar.axis,
                grab,
            });
            self.dragging_bar = Some(bar.axis);
            window.capture_pointer(hitbox);
            self.drag_thumb(bar.axis, grab, event.position, cx);
            return;
        }

        if self.click_gutter_mark(event.position, cx) {
            return;
        }
        if let Some((index, action)) = self.conflict_hit(event.position) {
            self.run_conflict_link(index, action, window, cx);
            return;
        }
        if let Some(hit) = self.block_hit(event.position) {
            self.click_block(hit, cx);
            return;
        }
        if let Some(index) = self.change_hit(event.position) {
            self.dismiss_popups(cx);
            self.toggle_peek(index, cx);
            return;
        }
        if let Some(line) = self.fold_hit(event.position) {
            self.dismiss_popups(cx);
            self.toggle_fold_at(line, window, cx);
            return;
        }
        let in_gutter = (event.position.x - layout.bounds.left()).as_f32() < layout.gutter;
        if !in_gutter && event.modifiers.alt && event.modifiers.shift {
            self.start_box_drag(event, hitbox, window, cx);
            return;
        }
        let granularity = if in_gutter {
            Granularity::Line
        } else {
            Granularity::from_click_count(event.click_count)
        };
        let Some(offset) = self.offset_for_position(event.position, window) else {
            return;
        };
        let row = self.editor.buffer().offset_to_point(offset).row;
        self.dismiss_popups(cx);

        let secondary = if cfg!(target_os = "macos") {
            event.modifiers.platform
        } else {
            event.modifiers.control
        };
        let single = granularity == Granularity::Character;
        if self.press_secondary(event, (offset, secondary, single), window, cx) {
            return;
        }

        match granularity {
            Granularity::Character if event.modifiers.alt => {
                self.apply(window, cx, |editor| editor.add_cursor(offset));
                return;
            }
            Granularity::Character => {
                let extend = event.modifiers.shift;
                self.apply(window, cx, |editor| editor.set_cursor(offset, extend));
            }
            Granularity::Word => self.apply(window, cx, |editor| editor.select_word_at(offset)),
            Granularity::Line => self.apply(window, cx, |editor| editor.select_line(row)),
        }
        let anchor = self.editor.selections().newest().range();
        let shape = DragShape::Text {
            granularity,
            anchor,
        };
        self.start_selection_drag(shape, event, hitbox, window, cx);
    }

    /// Captures the pointer for a drag that selects `shape`, and keeps
    /// scrolling while the pointer is held beyond an edge.
    pub(crate) fn start_selection_drag(
        &mut self,
        shape: DragShape,
        event: &MouseDownEvent,
        hitbox: HitboxId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.drag = Some(Drag::Selection(SelectionDrag {
            shape,
            button: event.button,
            position: event.position,
        }));
        window.capture_pointer(hitbox);
        self.drag_ticks = cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor().timer(DRAG_TICK).await;
                let keep_going = this
                    .update_in(cx, |this, window, cx| this.drag_tick(window, cx))
                    .unwrap_or(false);
                if !keep_going {
                    break;
                }
            }
        });
    }

    /// Forgets what the pointer was over, for it has left the editor: the dot that previews a
    /// breakpoint, the chevrons of the folds, the bulb and the buttons that light, and the rest
    /// would otherwise stay as they were left until the pointer came back.
    pub(crate) fn pointer_left(&mut self, cx: &mut Context<Self>) {
        let idle = !self.minimap.hover
            && !self.fold_ui.hovered
            && !self.lightbulb.hovered
            && self.changes.hovered.is_none()
            && self.runs.hovered.is_none()
            && self.debug.hovered.is_none()
            && self.conflicts.hovered.is_none()
            && self.hover_bar.is_none()
            && self.chip_hover.is_none();
        if idle {
            return;
        }
        self.minimap.hover = false;
        self.fold_ui.hovered = false;
        self.lightbulb.hovered = false;
        self.changes.hovered = None;
        self.runs.hovered = None;
        self.debug.hovered = None;
        self.conflicts.hovered = None;
        self.hover_bar = None;
        self.chip_hover = None;
        cx.notify();
    }

    pub(crate) fn mouse_move(
        &mut self,
        event: &MouseMoveEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let held = match &self.drag {
            Some(Drag::Selection(drag)) => drag.button,
            _ => MouseButton::Left,
        };
        if self.drag.is_some() && event.pressed_button != Some(held) {
            self.end_drag(cx);
        }
        match &mut self.drag {
            Some(Drag::Selection(drag)) => {
                drag.position = event.position;
                self.drag_selection(window, cx);
            }
            Some(Drag::Thumb { axis, grab }) => {
                let (axis, grab) = (*axis, *grab);
                self.drag_thumb(axis, grab, event.position, cx);
            }
            Some(Drag::Minimap { grab }) => {
                let grab = *grab;
                self.drag_minimap(grab, event.position, cx);
            }
            None => {
                let over = self.over_minimap(event.position);
                if over != self.minimap.hover {
                    self.minimap.hover = over;
                    cx.notify();
                }
                let hover = self.bar_at(event.position).map(|bar| bar.axis);
                if hover != self.hover_bar {
                    self.hover_bar = hover;
                    cx.notify();
                }
                self.track_link(
                    Some(event.position),
                    event.modifiers.secondary(cx),
                    window,
                    cx,
                );
                let chip = self.chip_hit(event.position);
                if chip != self.chip_hover {
                    self.chip_hover = chip;
                    cx.notify();
                }
                self.track_gutter_hover(event.position, cx);
                self.track_change_hover(Some(event.position), cx);
                self.track_run_hover(event.position, cx);
                self.track_lightbulb_hover(event.position, cx);
                self.track_breakpoint_hover(event.position, cx);
                self.track_conflict_hover(event.position, cx);
                self.track_block_hover(event.position, cx);
                self.blame_pointer(event.position, window, cx);
                if hover.is_none() && !over && event.pressed_button.is_none() {
                    self.hover_moved(event.position, window, cx);
                }
            }
        }
    }

    /// Asks for the fixes and refactorings at the selection, to be listed under its line.
    pub(crate) fn request_code_actions(&mut self, cx: &mut Context<Self>) {
        let range = self.editor().selections().newest().range();
        self.dismiss_popups(cx);
        cx.emit(EditorEvent::CodeActionsRequested {
            start: range.start,
            end: range.end,
        });
    }

    /// Does what a click on a mark of the gutter does, a run button, a bookmark or the slot of a
    /// breakpoint; whether `position` was on one.
    fn click_gutter_mark(&mut self, position: Point<Pixels>, cx: &mut Context<Self>) -> bool {
        if self.lightbulb_hit(position) {
            self.request_code_actions(cx);
        } else if let Some(index) = self.run_hit(position) {
            self.run_item(index, RunAction::Run, cx);
        } else if let Some(line) = self.bookmark_hit(position) {
            self.request_bookmark_removal(line, cx);
        } else if let Some(line) = self.breakpoint_hit(position) {
            self.change_breakpoint(line, BreakpointChange::Toggle, cx);
        } else {
            return false;
        }
        true
    }

    pub(crate) fn end_drag(&mut self, cx: &mut Context<Self>) {
        if self.drag.take().is_some() {
            self.drag_ticks = Task::ready(());
            self.dragging_bar = None;
            cx.notify();
        }
    }

    fn drag_selection(&mut self, window: &Window, cx: &mut Context<Self>) {
        let Some(Drag::Selection(drag)) = &self.drag else {
            return;
        };
        let (position, shape) = (drag.position, drag.shape.clone());
        let (granularity, anchor) = match shape {
            DragShape::Text {
                granularity,
                anchor,
            } => (granularity, anchor),
            DragShape::Box { anchor } => {
                self.drag_box(anchor, position, window, cx);
                return;
            }
        };
        let Some(offset) = self.offset_for_position(position, window) else {
            return;
        };
        let row = self.editor.buffer().offset_to_point(offset).row;
        self.run(false, window, cx, |editor| match granularity {
            Granularity::Character => editor.set_cursor(offset, true),
            Granularity::Word | Granularity::Line => {
                // The editor already knows word and line boundaries; select
                // the unit under the pointer and join it with the first one.
                if granularity == Granularity::Word {
                    editor.select_word_at(offset);
                } else {
                    editor.select_line(row);
                }
                let unit = editor.selections().newest().range();
                let (fixed, moving) = if unit.start < anchor.start {
                    (anchor.end, unit.start)
                } else {
                    (anchor.start, unit.end.max(anchor.end))
                };
                editor.set_cursor(fixed, false);
                editor.set_cursor(moving, true);
            }
        });
    }

    /// Scrolls while the pointer is held beyond an edge, even if it stops
    /// moving. Returns whether the drag is still active.
    fn drag_tick(&mut self, window: &Window, cx: &mut Context<Self>) -> bool {
        let Some(Drag::Selection(drag)) = &self.drag else {
            return false;
        };
        let position = drag.position;
        let Some(layout) = self.layout else {
            return false;
        };
        let beyond = |value: Pixels, low: Pixels, high: Pixels| {
            if value < low {
                (value - low).as_f32()
            } else if value > high {
                (value - high).as_f32()
            } else {
                0.0
            }
        };
        let text_left = layout.bounds.left() + px(layout.gutter);
        let dy = beyond(position.y, layout.bounds.top(), layout.bounds.bottom());
        let dx = beyond(position.x, text_left, layout.bounds.right());
        let step = |distance: f32| {
            if distance == 0.0 {
                0.0
            } else {
                drag_scroll_speed(distance, layout.line_height)
            }
        };
        if self.set_scroll(self.scroll_top + step(dy), self.scroll_left + step(dx)) {
            self.drag_selection(window, cx);
            cx.notify();
        }
        true
    }

    // ---- commands ----

    fn page(&mut self, down: bool, extend: bool, window: &Window, cx: &mut Context<Self>) {
        let (rows, line_height) = self.layout.map_or((30, 20.0), |layout| {
            (
                floor_index(layout.height() / layout.line_height)
                    .saturating_sub(1)
                    .max(1),
                layout.line_height,
            )
        });
        let distance = count_f32(rows) * line_height;
        let top = if down {
            self.scroll_top + distance
        } else {
            self.scroll_top - distance
        };
        self.set_scroll(top, self.scroll_left);
        self.move_rows(!down, extend, rows, window, cx);
    }

    /// Moves the cursors `count` rows up or down: through wrapped rows when
    /// wrapping, by lines otherwise.
    fn move_rows(
        &mut self,
        up: bool,
        extend: bool,
        count: usize,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        self.sync_folds();
        let columns = self.rows.columns();
        let hidden = self.folds.hidden().clone();
        let tab_width = self.editor.settings().tab_width;
        let inlays = self.inlays.clone();
        self.apply(window, cx, |editor| {
            for _ in 0..count {
                if columns.is_none() && hidden.is_empty() {
                    editor.move_cursors(if up { Motion::Up } else { Motion::Down }, extend);
                    continue;
                }
                let rows = Rows {
                    tab_width,
                    columns,
                    inlays: &inlays,
                    hidden: &hidden,
                };
                editor.move_cursors_with(extend, |rope, head, goal| {
                    move_visually(rope, head, goal, up, &rows)
                });
            }
        });
    }

    fn copy(&mut self, _: &Copy, _: &mut Window, cx: &mut Context<Self>) {
        let mut clipboard = self.editor.copy();
        clipboard.text = self.filtered_copy(clipboard.text);
        write_clipboard(clipboard, cx);
    }

    fn cut(&mut self, _: &Cut, window: &mut Window, cx: &mut Context<Self>) {
        let mut clipboard = self.apply(window, cx, Editor::cut);
        clipboard.text = self.filtered_copy(clipboard.text);
        write_clipboard(clipboard, cx);
    }

    fn paste(&mut self, _: &Paste, window: &mut Window, cx: &mut Context<Self>) {
        self.paste_clipboard(self.editor.settings().smart_paste, window, cx);
    }

    /// Pastes as copied, whatever the setting for moving pasted code says.
    fn paste_plain(&mut self, _: &PastePlain, window: &mut Window, cx: &mut Context<Self>) {
        self.paste_clipboard(false, window, cx);
    }

    fn paste_clipboard(&mut self, smart: bool, window: &Window, cx: &mut Context<Self>) {
        let Some(item) = cx.read_from_clipboard() else {
            return;
        };
        let Some(text) = item.text() else { return };
        let clipboard = clipboard_from(text, item.metadata().map(String::as_str));
        let at = self.editor.selections().newest().range().start;
        let single = self.editor.selections().len() == 1;
        let version = self.editor.buffer().version();
        self.apply(window, cx, |editor| {
            if smart {
                editor.paste_indented(&clipboard);
            } else {
                editor.paste(&clipboard);
            }
        });
        let after = self.editor.buffer().version();
        if smart && single && after != version {
            let range = at..self.editor.selections().newest().head;
            cx.emit(EditorEvent::Pasted {
                range,
                version: after,
            });
        }
    }

    // ---- text input (see input.rs) ----

    pub(crate) fn replace_selection_or_marked(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        match range.or_else(|| self.marked.clone()) {
            Some(range) => {
                let end = range.start + text.len();
                self.apply(window, cx, |editor| {
                    editor.replace_range(range, text);
                    editor.set_cursor(end, false);
                });
            }
            None => self.apply(window, cx, |editor| editor.insert(text)),
        }
    }
}

fn write_clipboard(clipboard: ClipboardText, cx: &mut App) {
    if clipboard.text.is_empty() {
        return;
    }
    let item = match clipboard_metadata(&clipboard) {
        Some(metadata) => ClipboardItem::new_string_with_metadata(clipboard.text, metadata),
        None => ClipboardItem::new_string(clipboard.text),
    };
    cx.write_to_clipboard(item);
}

/// What travels with copied text besides the text: that it is whole lines, or the indentation of
/// the line its first line came out of.
fn clipboard_metadata(clipboard: &ClipboardText) -> Option<String> {
    if clipboard.line_mode {
        return Some(LINE_MODE.to_owned());
    }
    clipboard
        .first_line_indent
        .map(|indent| format!("{MID_LINE}{indent}"))
}

/// The clipboard text for `text` and the `metadata` it came with, if any.
fn clipboard_from(text: String, metadata: Option<&str>) -> ClipboardText {
    ClipboardText {
        line_mode: metadata == Some(LINE_MODE),
        first_line_indent: metadata
            .and_then(|metadata| metadata.strip_prefix(MID_LINE))
            .and_then(|indent| indent.parse().ok()),
        text,
    }
}

/// The part of the composing range that lies on `row`, in byte columns.
pub(crate) fn marked_columns(
    buffer: &Buffer,
    marked: Option<&Range<usize>>,
    row: usize,
) -> Option<Range<usize>> {
    let marked = marked?;
    let start = buffer.offset_to_point(marked.start);
    let end = buffer.offset_to_point(marked.end);
    if row < start.row || row > end.row {
        return None;
    }
    let from = if row == start.row { start.column } else { 0 };
    let to = if row == end.row {
        end.column
    } else {
        buffer.line_len(row)
    };
    Some(from..to)
}

/// Registers handlers that edit through a closure over the [`Editor`].
macro_rules! edit_actions {
    ($root:expr, $cx:expr, { $($action:ident => |$editor:ident| $body:expr,)* }) => {{
        let root = $root;
        $(
            let root = root.on_action($cx.listener(|this, _: &$action, window, cx| {
                this.apply(window, cx, |$editor| {
                    $body;
                });
            }));
        )*
        root
    }};
}

pub(crate) use edit_actions;

impl EditorView {
    /// What is drawn over the text: the peek over a hunk, the card of a
    /// line's blame and the caret of a drop.
    fn render_over_text(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let peek = self.render_peek(cx);
        let blame_card = self.render_blame_card(window, cx);
        let drop_caret = self.render_drop_caret(window, cx);
        [peek, blame_card, drop_caret]
            .into_iter()
            .flatten()
            .collect()
    }
}

impl Render for EditorView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let popups = self.render_popups(window, cx);
        let find_bar = self.render_find(cx);
        let loading = self.render_loading(cx);
        let over_text = self.render_over_text(window, cx);
        let menu_view = cx.weak_entity();
        let key_context = self.key_context();
        let root = hover_pointer(feature_keys(div().id("editor"), cx), cx)
            .size_full()
            .key_context(key_context)
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(|this, _: &ShowCompletions, _, cx| {
                this.complete_or_toggle_docs(cx);
            }))
            .on_action(cx.listener(Self::backspace))
            .on_action(cx.listener(Self::delete_forward))
            .on_action(cx.listener(Self::newline));
        let root = edit_actions!(root, cx, {
            MoveLeft => |e| e.move_cursors(Motion::Left, false),
            MoveRight => |e| e.move_cursors(Motion::Right, false),
            SelectLeft => |e| e.move_cursors(Motion::Left, true),
            SelectRight => |e| e.move_cursors(Motion::Right, true),
            MoveWordLeft => |e| e.move_cursors(Motion::WordLeft, false),
            MoveWordRight => |e| e.move_cursors(Motion::WordRight, false),
            SelectWordLeft => |e| e.move_cursors(Motion::WordLeft, true),
            SelectWordRight => |e| e.move_cursors(Motion::WordRight, true),
            Home => |e| e.move_cursors(Motion::SmartHome, false),
            End => |e| e.move_cursors(Motion::LineEnd, false),
            SelectHome => |e| e.move_cursors(Motion::SmartHome, true),
            SelectEnd => |e| e.move_cursors(Motion::LineEnd, true),
            MoveToStart => |e| e.move_cursors(Motion::DocumentStart, false),
            MoveToEnd => |e| e.move_cursors(Motion::DocumentEnd, false),
            SelectToStart => |e| e.move_cursors(Motion::DocumentStart, true),
            SelectToEnd => |e| e.move_cursors(Motion::DocumentEnd, true),
            DeleteWordLeft => |e| e.delete_word_left(),
            DeleteWordRight => |e| e.delete_word_right(),
            Tab => |e| e.tab(),
            Outdent => |e| e.outdent(),
            SelectAll => |e| e.select_all(),
            Undo => |e| e.undo(),
            Redo => |e| e.redo(),
            SelectNextOccurrence => |e| e.select_next_occurrence(),
            AddCursorAbove => |e| e.add_cursor_above(),
            AddCursorBelow => |e| e.add_cursor_below(),
            ColumnSelectLeft => |e| e.extend_box(0, -1),
            ColumnSelectRight => |e| e.extend_box(0, 1),
            ColumnSelectUp => |e| e.extend_box(-1, 0),
            ColumnSelectDown => |e| e.extend_box(1, 0),
            MoveLinesUp => |e| e.move_lines_up(),
            MoveLinesDown => |e| e.move_lines_down(),
            DuplicateLines => |e| e.duplicate_lines(),
            DeleteLines => |e| e.delete_lines(),
            CollapseSelections => |e| {
                let head = e.selections().newest().head;
                e.set_cursor(head, false);
            },
        });
        let root = Self::command_actions(root, cx)
            .on_action(cx.listener(Self::toggle_comment))
            .on_action(cx.listener(|this, _: &MoveUp, window, cx| {
                this.move_rows(true, false, 1, window, cx);
            }))
            .on_action(cx.listener(|this, _: &MoveDown, window, cx| {
                this.move_rows(false, false, 1, window, cx);
            }))
            .on_action(cx.listener(|this, _: &SelectUp, window, cx| {
                this.move_rows(true, true, 1, window, cx);
            }))
            .on_action(cx.listener(|this, _: &SelectDown, window, cx| {
                this.move_rows(false, true, 1, window, cx);
            }))
            .on_action(
                cx.listener(|this, _: &PageUp, window, cx| this.page(false, false, window, cx)),
            )
            .on_action(
                cx.listener(|this, _: &PageDown, window, cx| this.page(true, false, window, cx)),
            )
            .on_action(cx.listener(|this, _: &SelectPageUp, window, cx| {
                this.page(false, true, window, cx);
            }))
            .on_action(cx.listener(|this, _: &SelectPageDown, window, cx| {
                this.page(true, true, window, cx);
            }))
            .on_action(cx.listener(Self::copy))
            .on_action(cx.listener(Self::cut))
            .on_action(cx.listener(Self::paste))
            .on_action(cx.listener(Self::paste_plain))
            .child(EditorElement::new(cx.entity()))
            .children(popups)
            .context_menu({
                let view = menu_view.clone();
                move |window, cx| editor_menu(&view, window, cx)
            })
            .keyboard_anchor(move |window, cx| keyboard_menu_anchor(&menu_view, window, cx));
        // The find bar sits beside the editor's key context, so editing
        // shortcuts do not act on the text while typing a search.
        div()
            .relative()
            .size_full()
            .child(root)
            .children(over_text)
            .children(find_bar)
            .children(loading)
    }
}

/// The comments of `row` that start with one of `tags`, as the language of
/// the document opens them.
fn row_accents(
    buffer: &Buffer,
    row: usize,
    highlights: &[HighlightSpan],
    syntax: &SyntaxState,
    tags: &[AccentTag],
) -> Vec<accents::RowAccent> {
    if tags.is_empty() || highlights.is_empty() {
        return Vec::new();
    }
    let delimiters = syntax
        .language()
        .map_or_else(CommentSyntax::generic, |language| {
            CommentSyntax::of(language)
        });
    accents::of_row(buffer, row, highlights, &delimiters, tags)
}

/// Highlights of `row` in byte columns of that row, taken from the frame's
/// batch when it covers the row and from the tree otherwise. For the part of a
/// very long line that is `columns`, only those in it, counted from its start.
fn row_highlights(
    buffer: &Buffer,
    syntax: &SyntaxState,
    frame: &[(Range<usize>, Vec<HighlightSpan>)],
    row: usize,
    columns: Option<&Range<usize>>,
) -> Vec<HighlightSpan> {
    let line = buffer.rope().line_to_byte(row);
    let (start, end) = match columns {
        Some(columns) => (line + columns.start, line + columns.end),
        None => (
            line,
            colored_end(buffer.rope(), line, line + buffer.line_len(row)),
        ),
    };
    let batch = frame
        .iter()
        .find(|(range, _)| range.start <= start && end <= range.end)
        .filter(|_| columns.is_none());
    let spans = match batch {
        Some((_, spans)) => {
            // Spans are sorted, so the row's ones form one contiguous run.
            let first = spans.partition_point(|span| span.range.end <= start);
            spans[first..]
                .iter()
                .take_while(|span| span.range.start < end)
                .cloned()
                .collect()
        }
        None => syntax.highlights(buffer, start..end),
    };
    spans
        .into_iter()
        .filter_map(|span| {
            let range = span.range.start.max(start) - start..span.range.end.min(end) - start;
            (!range.is_empty()).then_some(HighlightSpan { range, ..span })
        })
        .collect()
}

/// The commands of the features drawn over the text: completion, hover, find, folding, changes
/// and merge conflicts.
fn feature_keys(root: Stateful<Div>, cx: &mut Context<EditorView>) -> Stateful<Div> {
    blame_keys(
        conflict_keys(
            change_keys(
                fold_keys(find_keys(hover_keys(completion_keys(root, cx), cx), cx), cx),
                cx,
            ),
            cx,
        ),
        cx,
    )
}

/// While the completion menu is open, navigation and confirmation keys
/// drive it instead of the text; captured so they never reach the editor.
fn completion_keys(root: Stateful<Div>, cx: &mut Context<EditorView>) -> Stateful<Div> {
    root.capture_action(cx.listener(|this, _: &MoveUp, _, cx| {
        if this.features.menu_open() {
            this.move_completion(-1, cx);
            cx.stop_propagation();
        }
    }))
    .capture_action(cx.listener(|this, _: &MoveDown, _, cx| {
        if this.features.menu_open() {
            this.move_completion(1, cx);
            cx.stop_propagation();
        }
    }))
    .capture_action(cx.listener(|this, _: &PageUp, _, cx| {
        if this.features.menu_open() {
            this.move_completion(-MENU_PAGE, cx);
            cx.stop_propagation();
        }
    }))
    .capture_action(cx.listener(|this, _: &PageDown, _, cx| {
        if this.features.menu_open() {
            this.move_completion(MENU_PAGE, cx);
            cx.stop_propagation();
        }
    }))
    .capture_action(cx.listener(|this, _: &Newline, window, cx| {
        if this.features.menu_open() {
            this.accept_completion(window, cx);
            cx.stop_propagation();
        }
    }))
    .capture_action(cx.listener(|this, _: &Tab, window, cx| {
        if this.features.menu_open() {
            this.accept_completion(window, cx);
            cx.stop_propagation();
        } else if this.accept_suggestion(window, cx)
            || this.step_snippet(true, window, cx)
            || this.expand_emmet(vireo_emmet::Ask::Tab, window, cx)
            || this.enter_widget(true, window, cx)
        {
            cx.stop_propagation();
        }
    }))
    .capture_action(cx.listener(|this, _: &Outdent, window, cx| {
        if this.step_snippet(false, window, cx) || this.enter_widget(false, window, cx) {
            cx.stop_propagation();
        }
    }))
    .on_action(cx.listener(|_, _: &ShowInlineSuggestion, _, cx| {
        cx.emit(EditorEvent::InlineSuggestionRequested);
    }))
    .capture_action(cx.listener(|this, _: &CollapseSelections, _, cx| {
        if this.features.menu_open() || this.features.signature_open() {
            this.dismiss_popups(cx);
            cx.stop_propagation();
        } else if this.has_inline_suggestion() {
            this.set_inline_suggestion(None, cx);
            cx.stop_propagation();
        } else if this.end_snippet() {
            // The selection stays: Escape only leaves the snippet.
            cx.stop_propagation();
        }
    }))
}

/// Opening find and stepping through matches from the editor itself.
fn find_keys(root: Stateful<Div>, cx: &mut Context<EditorView>) -> Stateful<Div> {
    let head = |this: &EditorView| this.editor().selections().newest().head;
    root.on_action(cx.listener(move |this, _: &GoToDefinition, _, cx| {
        let offset = head(this);
        this.dismiss_popups(cx);
        cx.emit(EditorEvent::DefinitionRequested { offset });
    }))
    .on_action(cx.listener(move |this, _: &RenameSymbol, _, cx| {
        cx.emit(EditorEvent::RenameRequested { offset: head(this) });
    }))
    .on_action(cx.listener(move |this, _: &FindReferences, _, cx| {
        cx.emit(EditorEvent::ReferencesRequested { offset: head(this) });
    }))
    .on_action(cx.listener(|_, _: &FormatDocument, _, cx| {
        cx.emit(EditorEvent::FormatRequested);
    }))
    .on_action(cx.listener(|this, _: &FormatSelection, _, cx| {
        let range = this.editor().selections().newest().range();
        cx.emit(EditorEvent::FormatSelectionRequested {
            start: range.start,
            end: range.end,
        });
    }))
    .on_action(cx.listener(|this, _: &CodeActions, _, cx| this.request_code_actions(cx)))
    .on_action(cx.listener(|this, _: &Find, window, cx| this.open_find(false, window, cx)))
    .on_action(cx.listener(|this, _: &FindReplace, window, cx| this.open_find(true, window, cx)))
    .on_action(cx.listener(EditorView::find_next))
    .on_action(cx.listener(EditorView::find_previous))
    .on_action(cx.listener(|this, _: &JumpToBracket, window, cx| {
        this.apply(window, cx, Editor::jump_to_bracket);
    }))
    .on_action(cx.listener(|this, _: &ExpandAbbreviation, window, cx| {
        this.dismiss_popups(cx);
        this.expand_emmet(vireo_emmet::Ask::Command, window, cx);
    }))
    .on_action(cx.listener(|this, _: &WrapWithAbbreviation, _, cx| this.request_emmet_wrap(cx)))
    .on_action(cx.listener(|this, _: &BalanceOutward, window, cx| {
        this.balance_tags(true, window, cx);
    }))
    .on_action(cx.listener(|this, _: &BalanceInward, window, cx| {
        this.balance_tags(false, window, cx);
    }))
    .on_action(cx.listener(|this, _: &RemoveTag, window, cx| this.remove_tag(window, cx)))
    .on_action(cx.listener(|this, _: &GoToMatchingPair, window, cx| {
        this.go_to_matching_tag(window, cx);
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn clip(text: &str, line_mode: bool, first_line_indent: Option<usize>) -> ClipboardText {
        ClipboardText {
            text: text.to_owned(),
            line_mode,
            first_line_indent,
        }
    }

    #[test]
    fn what_travels_with_copied_text_comes_back_from_the_clipboard() {
        for copied in [
            clip("a\nb", false, None),
            clip("a\nb", false, Some(0)),
            clip("call(\n    x\n)", false, Some(12)),
            clip("a\n", true, None),
        ] {
            let metadata = clipboard_metadata(&copied);
            let back = clipboard_from(copied.text.clone(), metadata.as_deref());
            assert_eq!(back, copied);
        }
    }

    #[test]
    fn text_from_elsewhere_or_with_odd_metadata_is_plain() {
        assert_eq!(clipboard_from("a".into(), None), clip("a", false, None));
        for metadata in ["", "vireo-mid-line:", "vireo-mid-line:x", "other"] {
            assert_eq!(
                clipboard_from("a".into(), Some(metadata)),
                clip("a", false, None),
                "{metadata}"
            );
        }
    }
}
