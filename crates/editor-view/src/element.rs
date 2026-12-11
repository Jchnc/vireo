//! Custom element that lays out and paints visible lines directly.

use std::borrow::Cow;
use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;

use vireo_editor_core::{Point as BufferPoint, Selection};
use vireo_ui::gpui::{
    AnyElement, App, Bounds, ContentMask, Context, CursorStyle, DispatchPhase, Element, ElementId,
    ElementInputHandler, Entity, Focusable, GlobalElementId, Hitbox, HitboxBehavior, Hsla,
    InspectorElementId, InteractiveElement as _, IntoElement, LayoutId, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, Pixels, Point, ScrollEvent, ShapedLine, SharedString, Style,
    Styled as _, TextAlign, UnderlineStyle, Window, div, fill, point, px, relative, size,
};
use vireo_ui::tip::{self, Tip};
use vireo_ui::zoom::zoomed;
use vireo_ui::{ActiveVireoTheme as _, color};

use crate::accents;
use crate::appearance::{
    CURSOR_WIDTH, CursorShape, LineNumbers, Whitespace, cell_width, cursor_rect, displayed_number,
    mark_rects, whitespace_marks,
};
use crate::features::{LineChangeKind, severity_color};
use crate::find::FindBar;
use crate::geometry::{
    MAX_SHAPED_BYTES, WINDOWED_LINE_BYTES, count_f32, fold_width, gutter_padding_right,
    gutter_width, indent_columns, reveal, visible_rows, wrap_columns,
};
use crate::lines::{Changes, ShapedRow, Stamps, TextStyle};
use crate::occurrences;
use crate::probe;
use crate::rows::Visible;
use crate::syntax::highlight_batches;
use crate::view::{Axis, EditorEvent, EditorView, Layout};

mod adornments;
mod blocks;
mod bookmarks;
mod chips;
mod conflicts;
mod debug;
mod ghost;
mod inline;
mod lightbulb;
mod marks;
mod minimap;
mod run;
mod sticky;
mod strip;

use adornments::AdornmentMarks;
use blocks::BlockMarks;
use bookmarks::BookmarkMarks;
use chips::ChipMarks;
use conflicts::ConflictMarks;
use debug::DebugMarks;
use ghost::Ghost;
use inline::Inline;
use lightbulb::BulbMark;
use marks::FoldMarks;
pub(crate) use minimap::{Grip, Mark, Minimap, Row};
use run::RunButtons;
pub(crate) use sticky::StickyUi;
use sticky::{Headers, Sticky};

const SELECTION_RADIUS: f32 = 2.0;
const BAR_RADIUS: f32 = 3.0;
/// Width of the version control bars and their gap after the numbers.
const MARKER_WIDTH: f32 = 3.0;
const MARKER_GAP: f32 = 6.0;
/// How much wider a bar grows under the pointer, on each side, and how far past it a click still
/// lands.
const HOVER_GROWTH: f32 = 1.0;
const HIT_REACH: f32 = 4.0;
/// Lightness a bar under the pointer gains.
const HOVER_LIGHTNESS: f32 = 0.12;
/// Distance of diagnostic squiggles above the bottom of their row.
const UNDERLINE_INSET: f32 = 3.0;
/// Lines searched above and below a blank line for the indentation its
/// guides continue.
const GUIDE_SEARCH_LINES: usize = 100;
/// Lines kept between the cursor and the viewport edge after autoscroll.
const REVEAL_MARGIN_LINES: f32 = 3.0;
/// Columns kept between the cursor and the side edges after autoscroll.
const REVEAL_MARGIN_COLUMNS: f32 = 3.0;
const IDLE_BAR_OPACITY: f32 = 0.55;
const UNFOCUSED_SELECTION_OPACITY: f32 = 0.5;
/// How much of the selection color tints a line shown by a peek.
const PEEK_OPACITY: f32 = 0.45;
/// How far the background of an inlay hint reaches past its text, and how
/// far it keeps from the top and bottom of its row.
const HINT_PAD: f32 = 2.0;
const HINT_INSET: f32 = 2.0;
const HINT_RADIUS: f32 = 3.0;
const HINT_OPACITY: f32 = 0.14;
const WHITESPACE_OPACITY: f32 = 0.35;

pub(crate) struct EditorElement {
    view: Entity<EditorView>,
}

impl EditorElement {
    pub(crate) fn new(view: Entity<EditorView>) -> Self {
        Self { view }
    }

    /// Lays out the widgets in view and tells the view how many rows they turned out to need.
    fn prepaint_widgets(
        &self,
        frame: &mut Frame,
        mask: ContentMask<Pixels>,
        window: &mut Window,
        cx: &mut App,
    ) {
        let line_height = frame.line_height;
        let measured = window.with_content_mask(Some(mask), |window| {
            frame.blocks.prepaint_widgets(line_height, window, cx)
        });
        if !measured.is_empty() {
            self.view
                .update(cx, |view, cx| view.set_widget_rows(&measured, cx));
        }
    }
}

impl IntoElement for EditorElement {
    type Element = Self;

    fn into_element(self) -> Self::Element {
        self
    }
}

/// Everything computed in prepaint that paint draws.
pub(crate) struct Frame {
    hitbox: Hitbox,
    text_hitbox: Hitbox,
    text_cursor: CursorStyle,
    bounds: Bounds<Pixels>,
    text_bounds: Bounds<Pixels>,
    line_height: Pixels,
    background: Hsla,
    active_line: Hsla,
    selection: Hsla,
    cursor: Hsla,
    active_rows: Vec<Bounds<Pixels>>,
    /// The line a peek shows, with its tint.
    peek: Option<(Bounds<Pixels>, Hsla)>,
    selections: Vec<Bounds<Pixels>>,
    cursors: Vec<Bounds<Pixels>>,
    /// Whether the cursors are only outlined, as in a window not in use.
    hollow_cursors: bool,
    /// The characters under block cursors, drawn over them.
    cursor_glyphs: Vec<(Point<Pixels>, ShapedLine)>,
    lines: Vec<(Point<Pixels>, Rc<ShapedRow>)>,
    /// Diagnostics, version control markers, find matches and brackets.
    annotations: Annotations,
    numbers: Vec<(Point<Pixels>, ShapedLine)>,
    bars: Vec<(Bounds<Pixels>, Hsla)>,
    /// Fold chevrons and the pills of folded lines.
    folds: FoldMarks,
    /// The headers pinned over the top of the text.
    sticky: Option<Sticky>,
    /// The blame after the cursor's line.
    ghost: Option<Ghost>,
    /// Diagnostics written after their lines, and the tints behind them.
    inline: Inline,
    /// Tints, text, icons and underlines other parts of the program ask for.
    adornments: AdornmentMarks,
    /// The play buttons in the gutter.
    run: RunButtons,
    /// The dots of breakpoints and the line the program stopped on.
    debug: DebugMarks,
    /// The bookmarks beside the text.
    bookmarks: BookmarkMarks,
    /// The lightbulb of the line of the cursor.
    bulb: BulbMark,
    /// Merge conflicts: tints, links and scrollbar marks.
    conflicts: ConflictMarks,
    /// Block rows between lines, such as code lenses.
    blocks: BlockMarks,
    /// The overview along the right edge.
    minimap: Option<Minimap>,
    /// Where the pointer changes its shape or a click lands.
    hitboxes: Hitboxes,
    /// Over each shortened inlay hint, what shows its whole label.
    hint_tips: Vec<AnyElement>,
    /// Over each run button, what it does.
    run_tips: Vec<AnyElement>,
}

/// Areas a click lands in, with the index of what it means.
type Hits = Vec<(Bounds<Pixels>, usize)>;

/// The areas of a frame the pointer treats on their own.
struct Hitboxes {
    /// Where a click folds or unfolds.
    folds: Vec<Hitbox>,
    /// Where a click on a version control bar opens its peek.
    changes: Vec<Hitbox>,
    /// Over the diagnostics written after lines, which show an arrow rather
    /// than the text cursor.
    inline: Vec<Hitbox>,
    /// Where a click runs something.
    runs: Vec<Hitbox>,
    /// Where a click sets a breakpoint.
    breakpoints: Vec<Hitbox>,
    /// Where a click takes a bookmark away.
    bookmarks: Vec<Hitbox>,
    /// Where a click opens the code actions.
    bulb: Vec<Hitbox>,
    /// Over the links of merge conflicts.
    conflicts: Vec<Hitbox>,
    /// Over the pieces of block rows that can be clicked.
    blocks: Vec<Hitbox>,
    /// Over the chips in the text, which a click opens.
    chips: Vec<Hitbox>,
}

impl Hitboxes {
    fn new(
        (folds, changes): (&Hits, &Hits),
        (inline, runs, conflicts, breakpoints, (bookmarks, bulb)): (
            &Inline,
            &RunButtons,
            &ConflictMarks,
            &DebugMarks,
            (&BookmarkMarks, &BulbMark),
        ),
        (chips, blocks): (&ChipMarks, &BlockMarks),
        window: &mut Window,
    ) -> Self {
        Self {
            blocks: hitboxes(&blocks.hits, window),
            chips: hitboxes(&chips.hits(), window),
            folds: hitboxes(folds, window),
            changes: hitboxes(changes, window),
            inline: hitboxes(&inline.hits, window),
            runs: hitboxes(&runs.hits, window),
            breakpoints: hitboxes(&breakpoints.hits, window),
            bookmarks: hitboxes(&bookmarks.hits, window),
            bulb: hitboxes(&bulb.hits, window),
            conflicts: hitboxes(&conflicts.hits, window),
        }
    }
}

impl Element for EditorElement {
    type RequestLayoutState = ();
    type PrepaintState = Frame;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let mut style = Style::default();
        style.size.width = relative(1.0).into();
        style.size.height = relative(1.0).into();
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let _timed = probe::Span::start();
        let mut frame = self
            .view
            .update(cx, |view, cx| view.prepare(bounds, window, cx));
        let mask = ContentMask {
            bounds: frame.text_bounds,
        };
        frame.hint_tips = window.with_content_mask(Some(mask), |window| {
            let tips = frame.annotations.hint_tips.iter().enumerate();
            tips.map(|(index, (area, full))| {
                let tip = Tip::new(full.clone()).copyable();
                tip_over("inlay-hint", index, (*area, tip), window, cx)
            })
            .collect()
        });
        let link_tips = window.with_content_mask(Some(mask), |window| {
            let tip = format!("Follow link ({}+click)", vireo_ui::PRIMARY_KEY);
            let tips = frame.annotations.links.iter().enumerate();
            tips.map(|(index, area)| {
                tip_over(
                    "editor-link",
                    index,
                    (*area, Tip::new(tip.clone())),
                    window,
                    cx,
                )
            })
            .collect::<Vec<_>>()
        });
        frame.hint_tips.extend(link_tips);
        window.with_content_mask(Some(mask), |window| {
            frame.annotations.chips.prepaint_tips(window, cx);
        });
        self.prepaint_widgets(&mut frame, mask, window, cx);
        frame.debug.prepaint_tips(window, cx);
        frame.bookmarks.prepaint_tips(window, cx);
        frame.bulb.prepaint_tips(window, cx);
        frame.run_tips = frame
            .run
            .tips
            .iter()
            .enumerate()
            .map(|(index, (area, tip))| {
                tip_over("run-button", index, (*area, tip.clone()), window, cx)
            })
            .collect();
        frame
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        frame: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let _timed = probe::Span::start();
        let focus_handle = self.view.read(cx).focus_handle(cx);
        window.handle_input(
            &focus_handle,
            ElementInputHandler::new(frame.bounds, self.view.clone()),
            cx,
        );
        self.register_mouse_handlers(frame, window);
        if let Some(sticky) = &frame.sticky {
            self.register_sticky_handlers(sticky, window);
        }
        window.set_cursor_style(frame.text_cursor, &frame.text_hitbox);
        let boxes = &frame.hitboxes;
        for hitbox in boxes
            .folds
            .iter()
            .chain(&boxes.changes)
            .chain(&boxes.runs)
            .chain(&boxes.breakpoints)
            .chain(&boxes.bookmarks)
            .chain(&boxes.bulb)
            .chain(&boxes.conflicts)
            .chain(&boxes.blocks)
            .chain(&boxes.chips)
        {
            window.set_cursor_style(CursorStyle::PointingHand, hitbox);
        }
        for hitbox in &boxes.inline {
            window.set_cursor_style(CursorStyle::Arrow, hitbox);
        }

        window.paint_quad(fill(frame.bounds, frame.background));
        for row in &frame.active_rows {
            window.paint_quad(fill(*row, frame.active_line));
        }
        for (band, tint) in &frame.debug.bands {
            window.paint_quad(fill(*band, *tint));
        }
        if let Some((band, tint)) = frame.peek {
            window.paint_quad(fill(band, tint));
        }
        frame.inline.paint_bands(window);
        frame.adornments.paint_bands(window);
        frame.conflicts.paint_bands(window);

        let line_height = frame.line_height;
        window.with_content_mask(
            Some(ContentMask {
                bounds: frame.text_bounds,
            }),
            |window| paint_text_layer(frame, window, cx),
        );
        window.with_content_mask(
            Some(ContentMask {
                bounds: frame.text_bounds,
            }),
            |window| {
                for tip in &mut frame.hint_tips {
                    tip.paint(window, cx);
                }
                frame.annotations.chips.paint_tips(window, cx);
            },
        );
        paint_widgets(frame, window, cx);
        // The row that is scrolled half out at the top has its gutter drawn
        // too; the mask keeps it off what lies above the editor.
        window.with_content_mask(
            Some(ContentMask {
                bounds: frame.bounds,
            }),
            |window| {
                for (bounds, color) in &frame.annotations.markers.bars {
                    window.paint_quad(fill(*bounds, *color).corner_radii(px(1.0)));
                }
                for (origin, number) in &frame.numbers {
                    paint_line(number, *origin, line_height, window, cx);
                }
                frame.folds.paint_chevrons(window, cx);
                frame.run.paint(window, cx);
                frame.debug.paint(window, cx);
                frame.bookmarks.paint(window, cx);
                frame.adornments.paint_icons(window, cx);
                frame.bulb.paint(window, cx);
            },
        );
        for tip in &mut frame.run_tips {
            tip.paint(window, cx);
        }
        frame.debug.paint_tips(window, cx);
        frame.bookmarks.paint_tips(window, cx);
        frame.bulb.paint_tips(window, cx);
        if let Some(sticky) = &frame.sticky {
            sticky.paint(window, cx);
        }
        frame.conflicts.paint_ticks(window);
        for (thumb, color) in &frame.bars {
            window.paint_quad(fill(*thumb, *color).corner_radii(px(BAR_RADIUS)));
        }
        if let Some(minimap) = &frame.minimap {
            minimap.paint(window);
        }
    }
}

/// The widgets between lines, over the text and inside the text area.
fn paint_widgets(frame: &mut Frame, window: &mut Window, cx: &mut App) {
    let mask = ContentMask {
        bounds: frame.text_bounds,
    };
    window.with_content_mask(Some(mask), |window| {
        frame.blocks.paint_widgets(window, cx);
    });
}

/// Everything drawn inside the text area: highlights, text and cursors.
fn paint_text_layer(frame: &Frame, window: &mut Window, cx: &mut App) {
    let line_height = frame.line_height;
    for bounds in &frame.annotations.occurrences {
        window.paint_quad(
            fill(*bounds, frame.annotations.occurrence_color).corner_radii(px(SELECTION_RADIUS)),
        );
    }
    for (bounds, current) in &frame.annotations.matches {
        let quad = fill(*bounds, frame.annotations.match_color).corner_radii(px(2.0));
        window.paint_quad(if *current {
            quad.border_widths(px(1.0)).border_color(frame.cursor)
        } else {
            quad
        });
    }
    for guide in &frame.annotations.guides {
        window.paint_quad(fill(*guide, frame.annotations.guide_color));
    }
    for mark in &frame.annotations.whitespace {
        window.paint_quad(fill(*mark, frame.annotations.whitespace_color));
    }
    let placeholder = frame.annotations.placeholder_color;
    for bounds in &frame.annotations.placeholders {
        window.paint_quad(
            fill(*bounds, placeholder.opacity(0.10))
                .border_widths(px(1.0))
                .border_color(placeholder.opacity(0.45))
                .corner_radii(px(2.0)),
        );
    }
    for bounds in &frame.annotations.brackets {
        window.paint_quad(
            fill(*bounds, Hsla::transparent_black())
                .border_widths(px(1.0))
                .border_color(frame.annotations.bracket_color)
                .corner_radii(px(2.0)),
        );
    }
    for selection in &frame.selections {
        window.paint_quad(fill(*selection, frame.selection).corner_radii(px(SELECTION_RADIUS)));
    }
    for bounds in &frame.annotations.hints {
        window
            .paint_quad(fill(*bounds, frame.annotations.hint_color).corner_radii(px(HINT_RADIUS)));
    }
    frame.annotations.chips.paint_backgrounds(window);
    for (origin, row) in &frame.lines {
        let mut origin = *origin;
        origin.x += row.lead();
        for piece in row.pieces() {
            // The tint of a comment tag lies behind its text.
            if let Err(error) =
                piece
                    .line
                    .paint_background(origin, line_height, TextAlign::Left, None, window, cx)
            {
                tracing::warn!(%error, "failed to paint the background of a text line");
            }
            paint_line(&piece.line, origin, line_height, window, cx);
            origin.y += line_height;
        }
    }
    frame.annotations.chips.paint_icons(window, cx);
    for (origin, width, color) in &frame.annotations.underlines {
        window.paint_underline(
            *origin,
            *width,
            &UnderlineStyle {
                color: Some(*color),
                thickness: px(1.0),
                wavy: true,
            },
        );
    }
    paint_links(&frame.annotations, window);
    frame.folds.paint_pills(line_height, window, cx);
    if let Some(ghost) = &frame.ghost {
        paint_line(&ghost.line, ghost.origin, line_height, window, cx);
    }
    frame.inline.paint(line_height, window, cx);
    frame.adornments.paint_texts(line_height, window, cx);
    frame.conflicts.paint_links(line_height, window, cx);
    frame.blocks.paint(line_height, window, cx);
    for cursor in &frame.cursors {
        window.paint_quad(if frame.hollow_cursors {
            fill(*cursor, Hsla::transparent_black())
                .border_widths(px(1.0))
                .border_color(frame.cursor)
        } else {
            fill(*cursor, frame.cursor)
        });
    }
    for (origin, glyph) in &frame.cursor_glyphs {
        paint_line(glyph, *origin, line_height, window, cx);
    }
}

/// The straight line under the link the pointer is on.
fn paint_links(annotations: &Annotations, window: &mut Window) {
    for bounds in &annotations.links {
        window.paint_underline(
            point(bounds.left(), bounds.bottom() - px(UNDERLINE_INSET - 1.0)),
            bounds.size.width,
            &UnderlineStyle {
                color: Some(annotations.link_color),
                thickness: px(1.0),
                wavy: false,
            },
        );
    }
}

fn paint_line(
    line: &ShapedLine,
    origin: Point<Pixels>,
    line_height: Pixels,
    window: &mut Window,
    cx: &mut App,
) {
    if line.len() == 0 {
        return;
    }
    if let Err(error) = line.paint(origin, line_height, TextAlign::Left, None, window, cx) {
        tracing::warn!(%error, "failed to paint a text line");
    }
}

impl EditorElement {
    fn register_mouse_handlers(&self, frame: &Frame, window: &mut Window) {
        let view = self.view.clone();
        let hitbox = frame.hitbox.clone();
        window.on_mouse_event(move |event: &MouseDownEvent, phase, window, cx| {
            if phase == DispatchPhase::Bubble && hitbox.is_hovered(window) {
                view.update(cx, |view, cx| view.mouse_down(event, window, cx));
            }
        });

        let view = self.view.clone();
        let hitbox = frame.hitbox.clone();
        window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
            // A drag follows the pointer wherever it goes: over the tabs above, over another
            // view, outside the window. It is the view that knows it is dragging; the hit test
            // only sees what is under the pointer, and the pointer capture of the window does not
            // outlast the frame it was made in, for hitboxes get new ids with every frame. The
            // drag is handled before the views painted on top of this one get to stop the event.
            let dragging = view.read(cx).dragging();
            match phase {
                DispatchPhase::Capture if dragging => {
                    view.update(cx, |view, cx| view.mouse_move(event, window, cx));
                }
                DispatchPhase::Bubble if !dragging => {
                    if hitbox.is_hovered(window) {
                        view.update(cx, |view, cx| view.mouse_move(event, window, cx));
                    } else {
                        view.update(cx, EditorView::pointer_left);
                    }
                }
                _ => {}
            }
        });

        let view = self.view.clone();
        window.on_mouse_event(move |_: &MouseUpEvent, phase, _, cx| {
            // Whatever is under the pointer when the button is let go, the drag is over.
            if phase == DispatchPhase::Capture {
                view.update(cx, EditorView::end_drag);
            }
        });

        let view = self.view.clone();
        let hitbox = frame.hitbox.clone();
        window.on_mouse_event(move |event: &ScrollEvent, phase, window, cx| {
            // Overlays such as the pinned headers let the wheel through.
            if phase == DispatchPhase::Bubble && hitbox.should_handle_scroll(window) {
                // What the editor scrolled is not scrolled again by what holds it, such as the
                // request of a tab that scrolls; at the end of the text the turn goes on to it.
                if view.update(cx, |view, cx| view.scroll_wheel(event, cx)) {
                    cx.stop_propagation();
                }
            }
        });
    }
}

/// Frame-relative positions of lines and of their wrapped rows.
struct Grid {
    bounds: Bounds<Pixels>,
    origin_x: Pixels,
    line_height: f32,
    scroll_top: f32,
    newline_width: Pixels,
    /// Width of the gutter and of the fold column in it.
    gutter: f32,
    folds: f32,
    /// The lines with rows in the frame.
    lines: Visible,
    /// The row the text of each of those lines starts on, and the one after the last.
    starts: Vec<usize>,
    /// The row after the text of each of those lines; empty while no line has block rows, when
    /// it is the start of the next.
    ends: Vec<usize>,
}

impl Grid {
    /// Top of the first row of line `line`. A line that does not show has
    /// no height and sits where the next one that does begins.
    fn row_top(&self, line: usize) -> Pixels {
        let index = self.lines.lower_bound(line).min(self.starts.len() - 1);
        self.bounds.top() + px(count_f32(self.starts[index]) * self.line_height - self.scroll_top)
    }

    /// Bottom of the text of the line that is `index`th of those with rows in the frame.
    fn text_bottom(&self, index: usize) -> Pixels {
        let end = self.ends.get(index).unwrap_or(&self.starts[index + 1]);
        self.bounds.top() + px(count_f32(*end) * self.line_height - self.scroll_top)
    }

    /// Full-width band behind every row of the text of a line, which a line that does not show
    /// has none of.
    fn band(&self, line: usize) -> Bounds<Pixels> {
        let top = self.row_top(line);
        let height = self
            .lines
            .index_of(line)
            .map_or(px(0.0), |index| self.text_bottom(index) - top);
        Bounds::new(
            point(self.bounds.left(), top),
            size(self.bounds.size.width, height),
        )
    }

    /// Box on row `row` of line `line` between two horizontal positions.
    fn line_box(&self, line: usize, row: usize, from: Pixels, to: Pixels) -> Bounds<Pixels> {
        Bounds::new(
            point(
                self.origin_x + from,
                self.row_top(line) + px(count_f32(row) * self.line_height),
            ),
            size(to - from, px(self.line_height)),
        )
    }

    /// Boxes of byte columns `columns` of a line, one per row they cover.
    fn span_boxes(
        &self,
        line: usize,
        shaped: &ShapedRow,
        columns: Range<usize>,
    ) -> impl Iterator<Item = Bounds<Pixels>> {
        shaped
            .spans(columns)
            .into_iter()
            .map(move |(row, from, to)| self.line_box(line, row, from, to))
    }
}

#[derive(Default)]
struct Decorations {
    active_rows: Vec<Bounds<Pixels>>,
    selections: Vec<Bounds<Pixels>>,
    cursors: Vec<Bounds<Pixels>>,
    /// Where the characters under block cursors start.
    glyphs: Vec<(Point<Pixels>, char)>,
    /// Rows holding a cursor head, ascending.
    cursor_rows: Vec<usize>,
}

impl EditorView {
    /// Lays out the visible part of the document for one frame.
    fn prepare(
        &mut self,
        bounds: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Frame {
        let theme = Arc::clone(cx.vireo_theme());
        let colors = &theme.colors;
        let (style, layout) = self.lay_out(bounds, window, cx);
        let (line_height, gutter) = (layout.line_height, layout.gutter);
        // The minimap sits beside the text, which gets what is left.
        let (full, bounds) = (bounds, layout.bounds);

        if self.reveal_pending {
            self.reveal_pending = false;
            self.reveal_newest_cursor(window);
        }
        self.set_scroll(self.scroll_top, self.scroll_left);

        let rows = self.visible_lines(layout);
        self.batch_highlights(&rows);
        let shaped = self.shape_rows(&rows, window, cx);

        let focused = self.focus_handle(cx).is_focused(window) && window.is_window_active();
        let to_hsla = |value| Hsla::from(color(value));

        let text_left = bounds.left() + px(gutter);
        let text_bounds =
            Bounds::from_corners(point(text_left, bounds.top()), bounds.bottom_right());
        let grid = self.grid(layout, &style, &rows);
        let cursor_mode = self.cursor_mode(focused, style.digit_width);
        let decorations = self.decorations(&rows, &shaped, &grid, cursor_mode);
        let mut annotations =
            self.annotations(&rows, &shaped, &grid, layout, style.digit_width, cx);
        let marks = self.fold_marks(&rows, &shaped, &grid, &style, window, cx);
        self.fold_ui.hits.clone_from(&marks.hits);
        let text = (&rows, &shaped[..]);
        let (run, debug, bookmarks, bulb) = self.gutter_marks(text, &grid, &style, cx);
        let inline = self.inline_messages(&rows, &shaped, &grid, (&style, &bulb), (window, cx));
        let mut adornments =
            self.adornment_marks(&rows, &shaped, &grid, &style, (window, cx), |row| {
                inline.has(row)
            });
        annotations.underlines.append(&mut adornments.underlines);
        let blocks = self.block_marks(text, (&grid, &style), (window, cx));
        let ghost = self.blame_ghost(text, &grid, &style, (&inline, &bulb), (window, cx));
        let conflicts = self.conflict_marks(&rows, &shaped, &grid, &style, (window, cx));

        let background = to_hsla(colors.editor_background);
        let glyphs = cursor_glyphs(focused, &decorations.glyphs, background, &style, window);
        let selection_color = to_hsla(colors.selection);
        let (numbers, sticky) = self.numbers_and_headers(
            (&rows, &decorations.cursor_rows),
            (&grid, &style, layout),
            [
                to_hsla(colors.editor_line_number),
                to_hsla(colors.editor_active_line_number),
            ],
            (window, cx),
        );
        let bars = self.thumbs(to_hsla(colors.scrollbar_thumb));
        let minimap = self.minimap_frame(cx);

        Frame {
            hitbox: window.insert_hitbox(full, HitboxBehavior::Normal),
            text_hitbox: window.insert_hitbox(text_bounds, HitboxBehavior::Normal),
            text_cursor: self.text_cursor(),
            bounds: full,
            text_bounds,
            line_height: px(line_height),
            background,
            active_line: to_hsla(colors.editor_active_line_background),
            selection: if focused {
                selection_color
            } else {
                selection_color.opacity(UNFOCUSED_SELECTION_OPACITY)
            },
            cursor: to_hsla(colors.cursor),
            active_rows: decorations.active_rows,
            peek: self.peek_band(&rows, &grid, selection_color),
            selections: decorations.selections,
            cursors: decorations.cursors,
            hollow_cursors: !focused,
            cursor_glyphs: glyphs,
            lines: rows
                .iter()
                .zip(shaped)
                .map(|(row, shaped_row)| (point(grid.origin_x, grid.row_top(row)), shaped_row))
                .collect(),
            numbers,
            bars,
            hitboxes: Hitboxes::new(
                (&marks.hits, &annotations.markers.hits),
                (&inline, &run, &conflicts, &debug, (&bookmarks, &bulb)),
                (&annotations.chips, &blocks),
                window,
            ),
            annotations,
            folds: marks,
            sticky: sticky.map(|headers| headers.into_sticky(window)),
            ghost,
            inline,
            adornments,
            run,
            debug,
            bookmarks,
            bulb,
            conflicts,
            blocks,
            minimap,
            hint_tips: Vec::new(),
            run_tips: Vec::new(),
        }
    }

    /// The line numbers of `rows`, drawn in `colors` (other lines, then those with a cursor), and
    /// the headers pinned over the text, which are set in the style of the numbers.
    fn numbers_and_headers(
        &mut self,
        (rows, cursor_rows): (&Visible, &[usize]),
        (grid, style, layout): (&Grid, &TextStyle, Layout),
        colors: [Hsla; 2],
        (window, cx): (&Window, &Context<Self>),
    ) -> (Vec<(Point<Pixels>, ShapedLine)>, Option<Headers>) {
        let numbers = self.number_style(colors, layout.gutter - layout.folds);
        let headers = self.pin_headers(grid, style, &numbers, window, cx);
        let lines = line_numbers(rows, cursor_rows, &numbers, style, grid, window);
        (lines, headers)
    }

    /// The pointer over the text: an arrow while a scrollbar is hovered.
    fn text_cursor(&self) -> CursorStyle {
        if self.hover_bar.is_some() {
            CursorStyle::Arrow
        } else if self.links.hovered.is_some() {
            CursorStyle::PointingHand
        } else {
            CursorStyle::IBeam
        }
    }

    /// The marks of the gutter: the run buttons, the dots of breakpoints, the bookmarks and the
    /// lightbulb.
    fn gutter_marks(
        &mut self,
        (rows, shaped): (&Visible, &[Rc<ShapedRow>]),
        grid: &Grid,
        style: &TextStyle,
        cx: &Context<Self>,
    ) -> (RunButtons, DebugMarks, BookmarkMarks, BulbMark) {
        // The buttons come first, as they decide whether the left edge is free for the bulb.
        let runs = self.run_buttons(rows, grid, cx);
        let bulb = self.bulb_mark((rows, shaped), grid, style, cx);
        let bookmarks = self.bookmark_marks(rows, grid, bulb.strip_line, cx);
        let breakpoints = self.debug_marks(rows, grid, bulb.edge_line, cx);
        (runs, breakpoints, bookmarks, bulb)
    }

    /// What the line numbers show, in `gutter` pixels of room, in the
    /// `colors` of other lines and of those with a cursor.
    fn number_style(&self, colors: [Hsla; 2], gutter: f32) -> Numbers {
        Numbers {
            mode: self.appearance.line_numbers,
            current: self.newest_row(),
            colors,
            gutter,
        }
    }

    /// Resolves the text style and the frame's geometry, and rewraps the
    /// text when the width changed.
    fn lay_out(
        &mut self,
        bounds: Bounds<Pixels>,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> (TextStyle, Layout) {
        let mut style = TextStyle::resolve(self.editor().settings().tab_width, window, cx);
        style.accents = accents::resolve(&self.comment_accents, cx.vireo_theme());
        let (bounds, minimap) = self.split_minimap(bounds);
        // The numbers keep the width the whole file will need, so the text does not move when it
        // arrives.
        let line_count = self.editor().buffer().expected_line_count();
        let folds = fold_width(self.appearance.folding);
        let layout = Layout {
            bounds,
            line_height: style.line_height.as_f32(),
            gutter: gutter_width(
                line_count,
                style.digit_width,
                self.appearance.line_numbers.shown(),
                folds,
            ),
            folds,
            minimap,
        };
        style.wrap_columns = self
            .soft_wrap
            .then(|| wrap_columns(layout.text_width(), style.digit_width));
        self.reparse(cx);
        self.sync_conflicts();
        self.sync_snippet();
        self.sync_inlays();
        self.sync_blocks();
        self.sync_censor();
        self.sync_folds();
        if self.reveal_pending {
            self.reveal_cursors();
        }
        let stamps = Stamps {
            version: self.editor.buffer().version(),
            syntax: self.syntax.generation(),
            hints: self.inlays.generation(),
            hidden: self.censor.generation(),
        };
        let (editor, syntax) = (&self.editor, &self.syntax);
        if self.lines.validate(stamps, &style, |before| {
            let buffer = editor.buffer();
            Changes {
                edits: buffer.changes_since(before.version),
                colors: syntax.changed_lines(before.syntax, &buffer),
            }
        }) {
            self.max_line_width = 0.0;
        }
        self.style = Some(style.clone());
        // Rewrapping and folding move rows; the line at the top stays there.
        let anchor = self
            .fold_ui
            .anchor
            .take()
            .or_else(|| (style.wrap_columns != self.rows.columns()).then(|| self.top_line()));
        self.update_rows(style.wrap_columns, style.tab_width);
        self.layout = Some(layout);
        if let Some(line) = anchor {
            self.scroll_top = self.scroll_for_line(line);
        }
        (style, layout)
    }

    /// Shapes the rows of lines `rows`, widening the scroll range to fit
    /// them and announcing a vertical scroll.
    fn shape_rows(
        &mut self,
        rows: &Visible,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<Rc<ShapedRow>> {
        let mut shaped = Vec::new();
        for row in rows.iter() {
            if let Some(shaped_row) = self.shaped_row(row, window) {
                self.max_line_width = self.max_line_width.max(shaped_row.width().as_f32());
                shaped.push(shaped_row);
            }
        }
        // Width measured just now can only widen the scroll range, but a
        // stale offset from before a font change must still be pulled in.
        self.set_scroll(self.scroll_top, self.scroll_left);
        if (self.scroll_top - self.reported_scroll).abs() > 0.5 {
            self.reported_scroll = self.scroll_top;
            cx.emit(EditorEvent::Scrolled);
        }
        shaped
    }

    /// Where the lines of `rows` sit in the frame.
    fn grid(&self, layout: Layout, style: &TextStyle, rows: &Visible) -> Grid {
        let end = rows.bounds().map_or(0, |(_, last)| self.rows.end_of(last));
        Grid {
            bounds: layout.bounds,
            origin_x: layout.bounds.left() + px(layout.gutter - self.scroll_left),
            line_height: layout.line_height,
            scroll_top: self.scroll_top,
            newline_width: px(style.digit_width / 2.0),
            gutter: layout.gutter,
            folds: layout.folds,
            lines: rows.clone(),
            starts: rows
                .iter()
                .map(|line| self.rows.start_of(line))
                .chain(std::iter::once(end))
                .collect(),
            ends: if self.blocks.is_empty() {
                Vec::new()
            } else {
                rows.iter()
                    .map(|line| self.rows.start_of(line) + self.rows.rows_of(line))
                    .collect()
            },
        }
    }

    /// How the cursors are drawn while the view has `focused` focus.
    fn cursor_mode(&self, focused: bool, digit_width: f32) -> CursorMode {
        let shape = self.appearance.cursor_shape;
        CursorMode {
            shape,
            // A block stays as an outline while another window has focus.
            show: if focused {
                self.cursor_visible
            } else {
                shape == CursorShape::Block
            },
            digit_width,
        }
    }

    /// The line of the newest cursor.
    pub(crate) fn newest_row(&self) -> usize {
        let head = self.editor().selections().newest().head;
        self.editor.buffer().offset_to_point(head).row
    }

    /// Lines with a row in the viewport as of the last frame, or none
    /// before the first.
    pub fn viewport_lines(&self) -> Range<usize> {
        self.layout.map_or(0..0, |layout| {
            self.visible_lines(layout)
                .bounds()
                .map_or(0..0, |(first, last)| first..last + 1)
        })
    }

    /// Lines with a row in the viewport.
    fn visible_lines(&self, layout: Layout) -> Visible {
        let display = visible_rows(
            self.scroll_top,
            layout.height(),
            layout.line_height,
            self.rows.total(),
        );
        self.rows.lines_in(display)
    }

    /// Queries the highlights of the visible rows that are not shaped yet,
    /// one batch for each stretch of lines they form, for shaping. Frames
    /// that only blink the cursor or scroll a little query next to nothing.
    fn batch_highlights(&mut self, rows: &Visible) {
        let buffer = self.editor.buffer();
        let rope = buffer.rope();
        // The colors of a very long line are asked for with the part of it that is shaped.
        let wraps = self
            .style
            .as_ref()
            .is_none_or(|style| style.wrap_columns.is_some());
        let unshaped = Visible::new(
            rows.iter()
                .filter(|row| !self.lines.contains(*row))
                .filter(|row| wraps || buffer.line_len(*row) <= WINDOWED_LINE_BYTES)
                .collect(),
        );
        self.frame_highlights = unshaped
            .stretches()
            .into_iter()
            .flat_map(|lines| highlight_batches(rope, lines.start..lines.end.min(rope.len_lines())))
            .map(|(_, range)| {
                let spans = self.syntax.highlights(&buffer, range.clone());
                (range, spans)
            })
            .collect();
    }

    /// Everything drawn over or beside the text besides the cursor and the
    /// selections.
    fn annotations(
        &mut self,
        rows: &Visible,
        shaped: &[Rc<ShapedRow>],
        grid: &Grid,
        layout: Layout,
        digit_width: f32,
        cx: &Context<Self>,
    ) -> Annotations {
        let colors = &cx.vireo_theme().colors;
        let hints = hint_boxes(rows, shaped, grid);
        let chips = self.chip_marks(rows, shaped, grid, digit_width, cx);
        self.chip_hits = chips.hits();
        let markers = self.change_markers(rows, grid, layout.gutter, cx);
        self.changes.hits.clone_from(&markers.hits);
        Annotations {
            chips,
            underlines: self.squiggles(rows, shaped, grid, digit_width, cx),
            markers,
            occurrences: self.occurrence_boxes(rows, shaped, grid),
            matches: self.match_boxes(rows, shaped, grid),
            brackets: self.bracket_boxes(rows, shaped, grid),
            guides: if self.appearance.indent_guides {
                self.indent_guides(rows, grid, digit_width)
            } else {
                Vec::new()
            },
            whitespace: self.whitespace_boxes(rows, shaped, grid),
            hints: hints.iter().map(|(area, _)| *area).collect(),
            hint_tips: hints
                .into_iter()
                .filter_map(|(area, full)| Some((area, full?)))
                .collect(),
            placeholders: self
                .snippet_placeholders()
                .into_iter()
                .flat_map(|range| self.range_boxes(range, rows, shaped, grid))
                .collect(),
            links: self
                .links
                .hovered
                .as_ref()
                .map(|link| self.range_boxes(link.range.clone(), rows, shaped, grid))
                .unwrap_or_default(),
            link_color: Hsla::from(color(colors.accent)),
            hint_color: Hsla::from(color(colors.text_muted)).opacity(HINT_OPACITY),
            occurrence_color: Hsla::from(color(colors.text_muted)).opacity(0.18),
            match_color: Hsla::from(color(colors.accent)).opacity(0.22),
            placeholder_color: Hsla::from(color(colors.accent)),
            guide_color: Hsla::from(color(colors.text_muted)).opacity(0.16),
            whitespace_color: Hsla::from(color(colors.text_muted)).opacity(WHITESPACE_OPACITY),
            bracket_color: Hsla::from(color(colors.text_muted)).opacity(0.6),
        }
    }

    /// One line per indentation level of each visible line, left of its
    /// text. Blank lines continue the guides of the lines around them.
    fn indent_guides(&self, rows: &Visible, grid: &Grid, digit_width: f32) -> Vec<Bounds<Pixels>> {
        let buffer = self.editor.buffer();
        let tab_width = self.editor().settings().tab_width.max(1);
        let indent = |row: usize| indent_columns(buffer.line(row).chars(), tab_width);
        let nearest = |mut lines: Box<dyn Iterator<Item = usize> + '_>| {
            lines
                .by_ref()
                .take(GUIDE_SEARCH_LINES)
                .find_map(indent)
                .unwrap_or(0)
        };
        let line_count = buffer.line_count();
        let mut out = Vec::new();
        for row in rows.iter() {
            let columns = indent(row).unwrap_or_else(|| {
                nearest(Box::new((0..row).rev())).min(nearest(Box::new(row + 1..line_count)))
            });
            let band = grid.band(row);
            for level in (0..columns).step_by(tab_width) {
                let x = grid.origin_x + px(count_f32(level) * digit_width);
                // The levels run left to right, and none past the edge of the view shows.
                if x > grid.bounds.right() {
                    break;
                }
                out.push(Bounds::new(
                    point(x, band.top()),
                    size(px(1.0), band.size.height),
                ));
            }
        }
        out
    }

    /// Boxes of byte range `range` on the visible rows, one per row it
    /// covers; an empty range gets a sliver so it still shows.
    fn range_boxes(
        &self,
        range: Range<usize>,
        rows: &Visible,
        shaped: &[Rc<ShapedRow>],
        grid: &Grid,
    ) -> Vec<Bounds<Pixels>> {
        let buffer = self.editor.buffer();
        let from = buffer.offset_to_point(range.start);
        let to = buffer.offset_to_point(range.end);
        let mut out = Vec::new();
        for (index, row) in rows.within(from.row..=to.row) {
            let Some(shaped_row) = shaped.get(index) else {
                continue;
            };
            let start = if row == from.row { from.column } else { 0 };
            let end = if row == to.row {
                to.column
            } else {
                buffer.line_len(row)
            };
            out.extend(
                grid.span_boxes(row, shaped_row, start..end)
                    .map(|mut bounds| {
                        bounds.size.width = bounds.size.width.max(px(2.0));
                        bounds
                    }),
            );
        }
        out
    }

    /// Boxes of the other occurrences on the visible rows of the word at the
    /// cursor, or of the selected text. Find matches take over while
    /// searching.
    fn occurrence_boxes(
        &self,
        rows: &Visible,
        shaped: &[Rc<ShapedRow>],
        grid: &Grid,
    ) -> Vec<Bounds<Pixels>> {
        let editor = self.editor();
        let selections = editor.selections();
        if selections.len() != 1 || self.find.as_ref().is_some_and(FindBar::is_searching) {
            return Vec::new();
        }
        let buffer = editor.buffer();
        let range = selections.newest().range();
        let (from, to) = (
            buffer.offset_to_point(range.start),
            buffer.offset_to_point(range.end),
        );
        if from.row != to.row || buffer.line_len(from.row) > MAX_SHAPED_BYTES {
            return Vec::new();
        }
        let words = &editor.settings().typing.word_chars;
        let Some(target) = occurrences::target(
            &Cow::from(buffer.line(from.row)),
            from.column..to.column,
            words,
        ) else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for (row, shaped_row) in rows.iter().zip(shaped) {
            if buffer.line_len(row) > MAX_SHAPED_BYTES {
                continue;
            }
            let line = Cow::from(buffer.line(row));
            for columns in target.find_in(&line, words) {
                if row != from.row || !target.is_selected(&columns) {
                    out.extend(grid.span_boxes(row, shaped_row, columns));
                }
            }
        }
        out
    }

    /// Boxes of the find matches on the visible rows, with whether each is
    /// the current match.
    fn match_boxes(
        &self,
        rows: &Visible,
        shaped: &[Rc<ShapedRow>],
        grid: &Grid,
    ) -> Vec<(Bounds<Pixels>, bool)> {
        let Some(found) = self.find.as_ref().map(FindBar::found) else {
            return Vec::new();
        };
        let Some((first_line, last_line)) = rows.bounds() else {
            return Vec::new();
        };
        let buffer = self.editor.buffer();
        let first = buffer.rope().line_to_byte(first_line);
        let last = buffer.point_to_offset(BufferPoint {
            row: last_line,
            column: usize::MAX,
        });
        let mut out = Vec::new();
        for (found, is_current) in found.within(first, last) {
            let from = buffer.offset_to_point(found.start);
            let to = buffer.offset_to_point(found.end);
            for (at, row) in rows.within(from.row..=to.row) {
                let start = if row == from.row { from.column } else { 0 };
                let end = if row == to.row {
                    to.column
                } else {
                    buffer.line_len(row)
                };
                out.extend(
                    grid.span_boxes(row, &shaped[at], start..end)
                        .map(|bounds| (bounds, is_current)),
                );
            }
        }
        out
    }

    /// Outlines of the bracket next to the cursor and its partner.
    fn bracket_boxes(
        &self,
        rows: &Visible,
        shaped: &[Rc<ShapedRow>],
        grid: &Grid,
    ) -> Vec<Bounds<Pixels>> {
        let editor = self.editor();
        let selection = editor.selections().newest();
        if !selection.is_empty() {
            return Vec::new();
        }
        let Some((bracket, partner)) = editor.matching_bracket(selection.head) else {
            return Vec::new();
        };
        let buffer = editor.buffer();
        [bracket, partner]
            .into_iter()
            .filter_map(|offset| {
                let at = buffer.offset_to_point(offset);
                let shaped_row = shaped.get(rows.index_of(at.row)?)?;
                // Brackets are one byte wide.
                grid.span_boxes(at.row, shaped_row, at.column..at.column + 1)
                    .next()
            })
            .collect()
    }

    /// Bars beside the line numbers for rows changed since the last commit;
    /// a removal is a small wedge on the line below it. The one under the
    /// pointer is wider and brighter.
    fn change_markers(
        &self,
        rows: &Visible,
        grid: &Grid,
        gutter: f32,
        cx: &Context<Self>,
    ) -> ChangeMarks {
        let mut marks = ChangeMarks::default();
        let Some((shown_first, shown_last)) = rows.bounds() else {
            return marks;
        };
        let colors = &cx.vireo_theme().colors;
        let x = grid.bounds.left() + px(gutter - gutter_padding_right()) + zoomed(MARKER_GAP);
        let hunks = &self.changes.hunks;
        // Hunks are in order, so those above the viewport are skipped unseen.
        let above = hunks.partition_point(|hunk| (hunk.rows.end as usize) < shown_first);
        for (index, hunk) in hunks.iter().enumerate().skip(above) {
            let (start, end) = (hunk.rows.start as usize, hunk.rows.end as usize);
            if start > shown_last + 1 {
                break;
            }
            let hovered = self.changes.hovered == Some(index);
            let base = Hsla::from(color(match hunk.kind {
                LineChangeKind::Added => colors.success,
                LineChangeKind::Modified => colors.accent,
                LineChangeKind::Deleted => colors.error,
            }));
            let tone = if hovered { brightened(base) } else { base };
            let grow = if hovered {
                zoomed(HOVER_GROWTH)
            } else {
                px(0.0)
            };
            let bar = if hunk.kind == LineChangeKind::Deleted {
                if !rows.contains(start) {
                    continue;
                }
                let top = grid.row_top(start) - zoomed(MARKER_WIDTH);
                Bounds::new(
                    point(x - grow, top - grow),
                    size(
                        zoomed(MARKER_WIDTH * 2.0) + grow * 2.0,
                        zoomed(MARKER_WIDTH * 2.0) + grow * 2.0,
                    ),
                )
            } else {
                let first = start.max(shown_first);
                let last = end.min(shown_last + 1);
                if first >= last {
                    continue;
                }
                let top = grid.row_top(first);
                let height = grid.row_top(last) - top;
                if height <= px(0.0) {
                    continue;
                }
                Bounds::new(
                    point(x - grow, top),
                    size(zoomed(MARKER_WIDTH) + grow * 2.0, height),
                )
            };
            marks.bars.push((bar, tone));
            let reach = zoomed(HIT_REACH);
            marks.hits.push((
                Bounds::new(
                    point(bar.left() - reach, bar.top()),
                    size(bar.size.width + reach * 2.0, bar.size.height),
                ),
                index,
            ));
        }
        marks
    }

    /// Diagnostic underlines of the visible rows as origin, width, color.
    fn squiggles(
        &self,
        rows: &Visible,
        shaped: &[Rc<ShapedRow>],
        grid: &Grid,
        min_width: f32,
        cx: &Context<Self>,
    ) -> Vec<(Point<Pixels>, Pixels, Hsla)> {
        self.diagnostic_underlines(rows)
            .into_iter()
            .filter_map(|(row, columns, severity)| {
                let shaped_row = shaped.get(rows.index_of(row)?)?;
                let color = severity_color(severity, cx);
                Some(
                    grid.span_boxes(row, shaped_row, columns)
                        .map(move |bounds| {
                            let width = bounds.size.width.max(px(min_width));
                            let baseline = bounds.bottom() - px(UNDERLINE_INSET);
                            (point(bounds.left(), baseline), width, color)
                        })
                        .collect::<Vec<_>>(),
                )
            })
            .flatten()
            .collect()
    }

    fn thumbs(&self, color: Hsla) -> Vec<(Bounds<Pixels>, Hsla)> {
        [Axis::Vertical, Axis::Horizontal]
            .into_iter()
            .filter_map(|axis| {
                let bar = self.bar(axis)?;
                let active = self.hover_bar == Some(axis) || self.dragging_bar == Some(axis);
                let opacity = if active { 1.0 } else { IDLE_BAR_OPACITY };
                Some((bar.thumb, color.opacity(opacity)))
            })
            .collect()
    }

    /// The selections that touch the visible lines `rows`, which must not
    /// be empty.
    fn visible_selections(&self, rows: &Visible) -> &[Selection] {
        let buffer = self.editor.buffer();
        let (first_line, last_line) = rows.bounds().unwrap_or_default();
        let first = buffer.point_to_offset(BufferPoint {
            row: first_line,
            column: 0,
        });
        let last = buffer.point_to_offset(BufferPoint {
            row: last_line,
            column: usize::MAX,
        });
        // Selections are sorted and disjoint, so the visible ones form a
        // contiguous run; this keeps thousands of off-screen cursors free.
        let all = self.editor().selections().iter().as_slice();
        let start = all.partition_point(|selection| selection.range().end < first);
        let len = all[start..].partition_point(|selection| selection.range().start <= last);
        &all[start..start + len]
    }

    /// The band over the line a peek shows, tinted with `color`, when that
    /// line is on screen.
    fn peek_band(
        &self,
        rows: &Visible,
        grid: &Grid,
        color: Hsla,
    ) -> Option<(Bounds<Pixels>, Hsla)> {
        let line = self.peeked?;
        rows.index_of(line)?;
        Some((grid.band(line), color.opacity(PEEK_OPACITY)))
    }

    /// Active line bands, selection rectangles and cursors of the visible rows.
    fn decorations(
        &self,
        rows: &Visible,
        shaped: &[Rc<ShapedRow>],
        grid: &Grid,
        cursor: CursorMode,
    ) -> Decorations {
        let mut out = Decorations::default();
        if rows.is_empty() {
            return out;
        }
        let buffer = self.editor.buffer();
        for selection in self.visible_selections(rows) {
            let range = selection.range();
            let from = buffer.offset_to_point(range.start);
            let to = buffer.offset_to_point(range.end);
            let head = buffer.offset_to_point(selection.head);

            if let Some(at) = rows.index_of(head.row) {
                if out.cursor_rows.last() != Some(&head.row) {
                    out.cursor_rows.push(head.row);
                    if selection.is_empty() && self.appearance.highlight_active_line {
                        out.active_rows.push(grid.band(head.row));
                    }
                }
                if cursor.show {
                    self.place_cursor(&mut out, head, &shaped[at], grid, cursor);
                }
            }

            if selection.is_empty() {
                continue;
            }
            for (at, row) in rows.within(from.row..=to.row) {
                let start = out.selections.len();
                out.selections.extend(grid.span_boxes(
                    row,
                    &shaped[at],
                    columns_on(buffer.line_len(row), from, to, row),
                ));
                if row < to.row
                    && let Some(last) = out.selections[start..].last_mut()
                {
                    last.size.width += grid.newline_width;
                }
            }
        }
        out
    }

    /// Adds the cursor at `head`, drawn in the shape `cursor` asks for. A
    /// block also records the character under it, to be drawn over it.
    fn place_cursor(
        &self,
        out: &mut Decorations,
        head: BufferPoint,
        shaped: &ShapedRow,
        grid: &Grid,
        cursor: CursorMode,
    ) {
        let (row, x) = shaped.place(head.column);
        let character = (cursor.shape != CursorShape::Line)
            .then(|| self.char_at(head))
            .flatten();
        let measured = character.and_then(|ch| {
            let (at, from, to) = *shaped
                .spans(head.column..head.column + ch.len_utf8())
                .first()?;
            // Hints around the character move its start off the caret.
            (at == row && (from - x).abs() < px(0.5)).then(|| (to - from).as_f32())
        });
        let width = cell_width(measured, cursor.digit_width);
        let [dx, dy, w, h] = cursor_rect(cursor.shape, width, grid.line_height);
        let cell = grid.line_box(head.row, row, x + px(dx), x + px(dx + w));
        out.cursors.push(Bounds::new(
            point(cell.left(), cell.top() + px(dy)),
            size(cell.size.width, px(h)),
        ));
        if cursor.shape == CursorShape::Block
            && let Some(ch) = character.filter(|ch| !ch.is_whitespace() && !ch.is_control())
        {
            out.glyphs.push((cell.origin, ch));
        }
    }

    /// The character at `at`, unless that is the end of its line.
    fn char_at(&self, at: BufferPoint) -> Option<char> {
        let buffer = self.editor.buffer();
        if at.column >= buffer.line_len(at.row) {
            return None;
        }
        let line = buffer.line(at.row);
        line.get_char(line.byte_to_char(at.column))
    }

    /// Dots and arrows over the spaces and tabs the whitespace setting
    /// marks on the visible rows. Hints are never marked.
    fn whitespace_boxes(
        &self,
        rows: &Visible,
        shaped: &[Rc<ShapedRow>],
        grid: &Grid,
    ) -> Vec<Bounds<Pixels>> {
        let mode = self.appearance.render_whitespace;
        let mut out = Vec::new();
        if mode == Whitespace::Off || rows.is_empty() {
            return out;
        }
        let buffer = self.editor.buffer();
        let selected = if mode == Whitespace::Selection {
            self.selected_columns(rows)
        } else {
            Vec::new()
        };
        for (row, shaped_row) in rows.iter().zip(shaped) {
            let own = &selected[selected.partition_point(|(line, _)| *line < row)..];
            let own = &own[..own.partition_point(|(line, _)| *line == row)];
            if mode == Whitespace::Selection && own.is_empty() {
                continue;
            }
            let line = buffer.line(row);
            let text = line
                .slice(..line.len_chars().min(MAX_SHAPED_BYTES))
                .to_string();
            let hidden = self.censor.hidden_on(row);
            let marks = whitespace_marks(&text, mode, |column| {
                own.iter().any(|(_, columns)| columns.contains(&column))
            });
            // The gaps in a hidden value are not given away.
            for mark in marks.into_iter().filter(|mark| {
                !hidden
                    .as_ref()
                    .is_some_and(|hidden| hidden.contains(&mark.column))
            }) {
                for cell in grid.span_boxes(row, shaped_row, mark.column..mark.column + 1) {
                    if cell.right() < grid.bounds.left() || cell.left() > grid.bounds.right() {
                        continue;
                    }
                    let rects = mark_rects(mark.tab, cell.size.width.as_f32(), grid.line_height);
                    out.extend(rects.map(|[x, y, w, h]| {
                        Bounds::new(
                            point(cell.left() + px(x), cell.top() + px(y)),
                            size(px(w), px(h)),
                        )
                    }));
                }
            }
        }
        out
    }

    /// The byte columns of each visible line that are selected, as
    /// `(line, columns)` in order.
    fn selected_columns(&self, rows: &Visible) -> Vec<(usize, Range<usize>)> {
        let buffer = self.editor.buffer();
        let mut out = Vec::new();
        for selection in self.visible_selections(rows) {
            let range = selection.range();
            let from = buffer.offset_to_point(range.start);
            let to = buffer.offset_to_point(range.end);
            if selection.is_empty() {
                continue;
            }
            for (_, row) in rows.within(from.row..=to.row) {
                out.push((row, columns_on(buffer.line_len(row), from, to, row)));
            }
        }
        out
    }

    /// Scrolls the newest cursor into view with a margin around it.
    fn reveal_newest_cursor(&mut self, window: &Window) {
        let Some(layout) = self.layout else { return };
        let Some(digit_width) = self.style.as_ref().map(|style| style.digit_width) else {
            return;
        };
        let head = self.editor().selections().newest().head;
        let at = self.editor.buffer().offset_to_point(head);
        let Some(shaped) = self.shaped_row(at.row, window) else {
            return;
        };
        self.max_line_width = self.max_line_width.max(shaped.width().as_f32());
        let (row, x) = shaped.place(at.column);
        let x = x.as_f32();

        let top = count_f32(self.rows.start_of(at.row) + row) * layout.line_height;
        // The pinned headers cover the top of the view, so the margin is
        // kept under them.
        let pinned = count_f32(self.sticky.lines.len()) * layout.line_height;
        let new_top = reveal(
            self.scroll_top + pinned,
            layout.height() - pinned,
            top,
            top + layout.line_height,
            REVEAL_MARGIN_LINES * layout.line_height,
        ) - pinned;
        let new_left = reveal(
            self.scroll_left,
            layout.text_width(),
            x,
            x + CURSOR_WIDTH,
            REVEAL_MARGIN_COLUMNS * digit_width,
        );
        self.set_scroll(new_top, new_left);
    }
}

/// A hitbox over each of `areas`, which are paired with what a click means.
fn hitboxes<T>(areas: &[(Bounds<Pixels>, T)], window: &mut Window) -> Vec<Hitbox> {
    areas
        .iter()
        .map(|(bounds, _)| window.insert_hitbox(*bounds, HitboxBehavior::Normal))
        .collect()
}

/// Backgrounds of the inlay hints of the visible rows, with the whole
/// label of those that show it shortened.
fn hint_boxes(
    rows: &Visible,
    shaped: &[Rc<ShapedRow>],
    grid: &Grid,
) -> Vec<(Bounds<Pixels>, Option<SharedString>)> {
    rows.iter()
        .zip(shaped)
        .flat_map(|(line, shaped_row)| {
            shaped_row
                .pills()
                .iter()
                .filter(|pill| pill.chip.is_none())
                .map(move |pill| {
                    let band = grid.line_box(
                        line,
                        pill.row,
                        pill.from - px(HINT_PAD),
                        pill.to + px(HINT_PAD),
                    );
                    let bounds = Bounds::new(
                        point(band.left(), band.top() + px(HINT_INSET)),
                        size(band.size.width, band.size.height - px(2.0 * HINT_INSET)),
                    );
                    (bounds, pill.full.clone())
                })
        })
        .collect()
}

/// An invisible element, the `index`th of those named `name`, that gives the
/// `area` it covers a tooltip.
fn tip_over(
    name: &'static str,
    index: usize,
    (area, tip): (Bounds<Pixels>, Tip),
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let index = u64::try_from(index).unwrap_or_default();
    let id = ElementId::NamedInteger(name.into(), index);
    let over = div().id(id.clone()).size_full();
    let mut element = tip::attach(over, &id, tip, window, cx).into_any_element();
    element.prepaint_as_root(area.origin, area.size.into(), window, cx);
    element
}

/// The byte columns of line `row` that the range from `from` to `to` covers;
/// `len` is the length of the line.
fn columns_on(len: usize, from: BufferPoint, to: BufferPoint, row: usize) -> Range<usize> {
    let start = if row == from.row { from.column } else { 0 };
    let end = if row == to.row { to.column } else { len };
    start..end
}

/// How the cursors are drawn in a frame.
#[derive(Clone, Copy)]
struct CursorMode {
    shape: CursorShape,
    /// Whether they are drawn at all, which blinking can turn off.
    show: bool,
    digit_width: f32,
}

/// What the line numbers of a frame show.
struct Numbers {
    mode: LineNumbers,
    /// The line of the newest cursor, which relative numbers count from.
    current: usize,
    /// Colors of other lines and of those with a cursor.
    colors: [Hsla; 2],
    gutter: f32,
}

/// Right-aligned numbers of `rows`; rows in `cursor_rows` use the second color.
fn line_numbers(
    rows: &Visible,
    cursor_rows: &[usize],
    numbers: &Numbers,
    style: &TextStyle,
    grid: &Grid,
    window: &Window,
) -> Vec<(Point<Pixels>, ShapedLine)> {
    if !numbers.mode.shown() {
        return Vec::new();
    }
    let right = grid.bounds.left() + px(numbers.gutter - gutter_padding_right());
    rows.iter()
        .map(|row| {
            let active = cursor_rows.binary_search(&row).is_ok();
            let line = number_line(numbers, row, active, style, window);
            (point(right - line.width(), grid.row_top(row)), line)
        })
        .collect()
}

/// The number of line `row` shaped for the gutter, in the color of lines
/// with a cursor when `active`.
fn number_line(
    numbers: &Numbers,
    row: usize,
    active: bool,
    style: &TextStyle,
    window: &Window,
) -> ShapedLine {
    let [inactive, with_cursor] = numbers.colors;
    let number = displayed_number(numbers.mode, row, numbers.current);
    shape_text(
        number.to_string(),
        if active { with_cursor } else { inactive },
        style,
        window,
    )
}

/// The characters under block cursors, shaped to be drawn in `color`, when `focused`: a view
/// that is not has hollow cursors.
fn cursor_glyphs(
    focused: bool,
    glyphs: &[(Point<Pixels>, char)],
    color: Hsla,
    style: &TextStyle,
    window: &Window,
) -> Vec<(Point<Pixels>, ShapedLine)> {
    if !focused {
        return Vec::new();
    }
    glyphs
        .iter()
        .map(|(origin, ch)| (*origin, shape_text(ch.to_string(), color, style, window)))
        .collect()
}

/// `text` shaped in the editor font and `color`.
fn shape_text(text: String, color: Hsla, style: &TextStyle, window: &Window) -> ShapedLine {
    let text = SharedString::from(text);
    let run = vireo_ui::gpui::TextRun {
        len: text.len(),
        font: style.font.clone(),
        color,
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    window
        .text_system()
        .shape_line(text, style.size, &[run], None)
}

/// The version control bars of a frame, and where each can be clicked.
#[derive(Default)]
struct ChangeMarks {
    /// Bars and wedges with their colors.
    bars: Vec<(Bounds<Pixels>, Hsla)>,
    /// Click areas, with the index of the hunk each opens.
    hits: Vec<(Bounds<Pixels>, usize)>,
}

/// `color` a little lighter, for what the pointer is over.
fn brightened(color: Hsla) -> Hsla {
    Hsla {
        l: (color.l + HOVER_LIGHTNESS).min(1.0),
        ..color
    }
}

/// Drawn over or beside the text, besides the cursors and selections.
struct Annotations {
    /// Diagnostic squiggles as origin, width and color.
    underlines: Vec<(Point<Pixels>, Pixels, Hsla)>,
    /// Version control markers in the gutter.
    markers: ChangeMarks,
    /// Other occurrences of the word at the cursor, drawn under the text.
    occurrences: Vec<Bounds<Pixels>>,
    /// Find matches, drawn under the text; the current one is outlined.
    matches: Vec<(Bounds<Pixels>, bool)>,
    /// The bracket at the cursor and its partner.
    brackets: Vec<Bounds<Pixels>>,
    /// Indentation guides, one pixel wide.
    guides: Vec<Bounds<Pixels>>,
    /// Dots and arrows over spaces and tabs.
    whitespace: Vec<Bounds<Pixels>>,
    /// Snippet placeholders still to fill in.
    placeholders: Vec<Bounds<Pixels>>,
    /// The chips, whose backgrounds go under the text and icons over it.
    chips: ChipMarks,
    /// The link the pointer is on, with Ctrl held, one box for each row it covers.
    links: Vec<Bounds<Pixels>>,
    link_color: Hsla,
    /// Backgrounds of inlay hints, drawn under the text.
    hints: Vec<Bounds<Pixels>>,
    /// The backgrounds of those that show their label shortened, with all of
    /// it.
    hint_tips: Vec<(Bounds<Pixels>, SharedString)>,
    hint_color: Hsla,
    occurrence_color: Hsla,
    match_color: Hsla,
    placeholder_color: Hsla,
    bracket_color: Hsla,
    guide_color: Hsla,
    whitespace_color: Hsla,
}
