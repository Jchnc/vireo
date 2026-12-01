//! Block rows in a frame: the rows between lines that hold code lenses, the lines of a suggestion
//! and what extensions leave under lines. Their text is small and muted, lined up with the code
//! of the line they belong to, and a piece that can be clicked lights up under the pointer.

use std::rc::Rc;

use vireo_ui::gpui::{
    AnyElement, AnyView, App, AvailableSpace, Bounds, ContentMask, Context, EntityId, FontStyle,
    Hsla, InteractiveElement as _, IntoElement as _, ParentElement as _, Pixels, Point, ShapedLine,
    SharedString, Styled as _, TextRun, Window, div, fill, point, px, size,
};
use vireo_ui::{ActiveVireoTheme as _, color};

use super::{Grid, paint_line};
use crate::block_view::Hit;
use crate::blocks::{BlockRow, BlockSide, BlockTone};
use crate::geometry::count_f32;
use crate::lines::{ShapedRow, TextStyle};
use crate::rows::Visible;
use crate::view::EditorView;

/// The size of the text of a block, as a part of the size of code.
const TEXT_SCALE: f32 = 0.9;
/// Space kept free at the view edge.
const EDGE: f32 = 12.0;
/// How much of the muted text color a piece keeps.
const OPACITY: f32 = 0.85;
/// The widest a widget is, and the narrowest it is made when the code is indented far in.
const WIDGET_MAX_WIDTH: f32 = 760.0;
const WIDGET_MIN_WIDTH: f32 = 280.0;
/// How much of the muted text color what stands between pieces keeps.
const FAINT_OPACITY: f32 = 0.45;
/// The thickness of the underline of a piece under the pointer, and how far under the text it
/// sits.
const UNDERLINE: f32 = 1.0;
const UNDERLINE_INSET: f32 = 4.0;

/// A piece of text in a frame, with the underline of a piece under the pointer.
struct Piece {
    origin: Point<Pixels>,
    line: ShapedLine,
    underline: Option<(Bounds<Pixels>, Hsla)>,
}

/// A widget in view: where it goes, and the rows it has.
struct Placed {
    view: AnyView,
    bounds: Bounds<Pixels>,
    rows: usize,
}

/// A widget with its element laid out for the frame.
struct Shown {
    element: AnyElement,
    area: Bounds<Pixels>,
}

/// The block rows of a frame.
#[derive(Default)]
pub(super) struct BlockMarks {
    pieces: Vec<Piece>,
    /// Where each piece with an action can be clicked.
    pub hits: Vec<(Bounds<Pixels>, Hit)>,
    /// The widgets in view.
    widgets: Vec<Placed>,
    /// Their elements, once prepainted.
    shown: Vec<Shown>,
}

impl BlockMarks {
    /// Lays out the widgets in view and measures them: what the views are tall is how many rows
    /// each needs. Returns the rows of those that need other than they have.
    pub(super) fn prepaint_widgets(
        &mut self,
        line_height: Pixels,
        window: &mut Window,
        cx: &mut App,
    ) -> Vec<(EntityId, usize)> {
        let mut changed = Vec::new();
        for placed in std::mem::take(&mut self.widgets) {
            let width = placed.bounds.size.width;
            let mut element = div()
                .w(width)
                .block_mouse_except_scroll()
                .child(placed.view.clone())
                .into_any_element();
            let natural = element.layout_as_root(
                size(AvailableSpace::Definite(width), AvailableSpace::MinContent),
                window,
                cx,
            );
            let needed = (natural.height / line_height).ceil().max(1.0);
            // Rows are counted in whole numbers, a few at most.
            #[expect(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            let needed = needed as usize;
            if needed != placed.rows {
                changed.push((placed.view.entity_id(), needed));
            }
            window.with_content_mask(
                Some(ContentMask {
                    bounds: placed.bounds,
                }),
                |window| element.prepaint_at(placed.bounds.origin, window, cx),
            );
            self.shown.push(Shown {
                element,
                area: placed.bounds,
            });
        }
        changed
    }

    /// Draws the widgets, each cut off at its rows.
    pub(super) fn paint_widgets(&mut self, window: &mut Window, cx: &mut App) {
        for shown in &mut self.shown {
            window.with_content_mask(Some(ContentMask { bounds: shown.area }), |window| {
                shown.element.paint(window, cx);
            });
        }
    }

    pub(super) fn paint(&self, line_height: Pixels, window: &mut Window, cx: &mut App) {
        for piece in &self.pieces {
            paint_line(&piece.line, piece.origin, line_height, window, cx);
            if let Some((bounds, color)) = piece.underline {
                window.paint_quad(fill(bounds, color));
            }
        }
    }
}

/// The colors a block takes from the theme.
struct Palette {
    muted: Hsla,
    accent: Hsla,
    info: Hsla,
    success: Hsla,
    warning: Hsla,
    error: Hsla,
}

impl Palette {
    fn of(cx: &App) -> Self {
        let colors = &cx.vireo_theme().colors;
        Self {
            muted: color(colors.text_muted).into(),
            accent: color(colors.accent).into(),
            info: color(colors.info).into(),
            success: color(colors.success).into(),
            warning: color(colors.warning).into(),
            error: color(colors.error).into(),
        }
    }

    fn of_tone(&self, tone: BlockTone, style: &TextStyle) -> Hsla {
        match tone {
            BlockTone::Muted => self.muted.opacity(OPACITY),
            BlockTone::Faint => self.muted.opacity(FAINT_OPACITY),
            BlockTone::Accent => self.accent,
            BlockTone::Info => self.info,
            BlockTone::Success => self.success,
            BlockTone::Warning => self.warning,
            BlockTone::Error => self.error,
            BlockTone::Suggestion => style.hint_color,
        }
    }
}

/// `text` shaped as the text of a block: small, or at the size of code in italics for a
/// suggestion.
fn shape_piece(
    text: &SharedString,
    tone: BlockTone,
    color: Hsla,
    style: &TextStyle,
    window: &Window,
) -> ShapedLine {
    let suggestion = tone == BlockTone::Suggestion;
    let mut font = style.font.clone();
    if suggestion {
        font.style = FontStyle::Italic;
    }
    let run = TextRun {
        len: text.len(),
        font,
        color,
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    let size = if suggestion {
        style.size
    } else {
        style.size * TEXT_SCALE
    };
    window
        .text_system()
        .shape_line(text.clone(), size, &[run], None)
}

impl EditorView {
    /// The block rows of the lines in view. Remembers where the pieces with an action are, for
    /// the pointer.
    pub(super) fn block_marks(
        &mut self,
        (rows, shaped): (&Visible, &[Rc<ShapedRow>]),
        (grid, style): (&Grid, &TextStyle),
        (window, cx): (&Window, &Context<Self>),
    ) -> BlockMarks {
        let mut out = BlockMarks::default();
        self.block_ui.hits.clear();
        if self.blocks.is_empty() {
            return out;
        }
        let palette = Palette::of(cx);
        let line_height = px(grid.line_height);
        let text_left = grid.bounds.left() + px(grid.gutter);
        let text = Bounds::from_corners(
            point(text_left, grid.bounds.top()),
            grid.bounds.bottom_right(),
        );
        let right = text.right() - px(EDGE);
        for (index, line) in rows.iter().enumerate() {
            let found: Vec<_> = self.blocks.on_line(line).collect();
            if found.is_empty() {
                continue;
            }
            let above: usize = found
                .iter()
                .filter(|(side, _)| *side == BlockSide::Above)
                .map(|(_, found)| self.blocks.rows_of(found.set, found.index))
                .sum();
            let mut above_top = grid.row_top(line) - px(count_f32(above) * grid.line_height);
            let mut below_top = grid.text_bottom(index);
            let indent = shaped
                .get(index)
                .map_or(px(0.0), |shaped_row| self.indent_x(line, shaped_row));
            for (side, found) in found {
                let top = match side {
                    BlockSide::Above => &mut above_top,
                    BlockSide::Below => &mut below_top,
                };
                if let Some(view) = &found.block.widget {
                    let rows = self.blocks.rows_of(found.set, found.index);
                    let height = px(count_f32(rows) * grid.line_height);
                    let left = (grid.origin_x + indent)
                        .min(right - px(WIDGET_MIN_WIDTH))
                        .max(grid.origin_x);
                    let area = Bounds::new(
                        point(left, *top),
                        size((right - left).min(px(WIDGET_MAX_WIDTH)), height),
                    );
                    if area.bottom() > grid.bounds.top() && area.top() < grid.bounds.bottom() {
                        out.widgets.push(Placed {
                            view: view.clone(),
                            bounds: area,
                            rows,
                        });
                    }
                    *top += height;
                    continue;
                }
                for row in &found.block.rows {
                    let shown =
                        *top + line_height > grid.bounds.top() && *top < grid.bounds.bottom();
                    if shown {
                        let origin_x = grid.origin_x + if row.indented { indent } else { px(0.0) };
                        let hit = |action| Hit {
                            set: found.set,
                            block: found.index,
                            action,
                        };
                        self.block_row(
                            row,
                            point(origin_x, *top),
                            (&palette, style, right, window),
                            &hit,
                            (&mut out, &text),
                        );
                    }
                    *top += line_height;
                }
            }
        }
        self.block_ui.hits.clone_from(&out.hits);
        out
    }

    /// Lays out the pieces of `row` from `origin`, as far as there is room.
    fn block_row(
        &self,
        row: &BlockRow,
        origin: Point<Pixels>,
        (palette, style, right, window): (&Palette, &TextStyle, Pixels, &Window),
        hit: &impl Fn(usize) -> Hit,
        (out, text): (&mut BlockMarks, &Bounds<Pixels>),
    ) {
        let mut x = origin.x;
        for segment in &row.segments {
            let lit = segment
                .action
                .is_some_and(|action| self.block_ui.hovered == Some(hit(action)));
            let shade = if lit {
                palette.accent
            } else {
                palette.of_tone(segment.tone, style)
            };
            let line = shape_piece(&segment.text, segment.tone, shade, style, window);
            if x + line.width() > right {
                break;
            }
            let area = Bounds::new(
                point(x, origin.y),
                size(line.width(), px(style.line_height.as_f32())),
            );
            if let Some(action) = segment.action {
                let visible = text.intersect(&area);
                if !visible.is_empty() {
                    out.hits.push((visible, hit(action)));
                }
            }
            let underline = lit.then(|| {
                (
                    Bounds::new(
                        point(
                            x,
                            origin.y + px(style.line_height.as_f32() - UNDERLINE_INSET),
                        ),
                        size(line.width(), px(UNDERLINE)),
                    ),
                    palette.accent,
                )
            });
            x += line.width();
            out.pieces.push(Piece {
                origin: area.origin,
                line,
                underline,
            });
        }
    }

    /// How far the code of `line` is indented, in pixels.
    fn indent_x(&self, line: usize, shaped: &ShapedRow) -> Pixels {
        let buffer = self.editor.buffer();
        let bytes: usize = buffer
            .line(line)
            .chars()
            .take_while(|ch| matches!(ch, ' ' | '\t'))
            .map(char::len_utf8)
            .sum();
        match shaped.place(bytes) {
            (0, x) => x,
            _ => px(0.0),
        }
    }
}
