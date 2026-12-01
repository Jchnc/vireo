//! The minimap as part of the editor view: where it sits, what a press or a drag on it does, and
//! the numbers a frame draws it from.

use std::rc::Rc;
use vireo_ui::gpui::{
    Bounds, Context, HitboxId, Hsla, MouseDownEvent, Pixels, Point, Window, point, size,
};

use vireo_ui::{ActiveVireoTheme as _, color};

use super::{COLUMNS, Input, Metrics, PADDING, PLAIN, Shape, Source, width};
use crate::element::{Grip, Minimap, Row};
use crate::geometry::floor_index;
use crate::view::{Drag, EditorView};

/// How much of a highlight's color the minimap keeps, and of the color of plain text.
const TEXT_OPACITY: f32 = 0.85;
const PLAIN_OPACITY: f32 = 0.55;

/// Columns of text that fit in a minimap `width` pixels wide, with `cell` pixels to a column.
fn columns_shown(width: f32, cell: f32) -> usize {
    floor_index((width - 2.0 * PADDING) / cell).min(COLUMNS)
}

/// How much of the text color tints the background of the minimap.
const TINT_OPACITY: f32 = 0.025;
/// How much of the border color shows as the line before the minimap.
const EDGE_OPACITY: f32 = 0.7;

impl EditorView {
    /// Splits `bounds` into the room for the text and the room for the minimap, when it shows.
    pub(crate) fn split_minimap(
        &self,
        bounds: Bounds<Pixels>,
    ) -> (Bounds<Pixels>, Option<Bounds<Pixels>>) {
        if !self.appearance.minimap {
            return (bounds, None);
        }
        let Some(wide) = width(self.appearance.minimap_scale, bounds.size.width.as_f32()) else {
            return (bounds, None);
        };
        let wide = Pixels::from(wide);
        let text = Bounds::new(
            bounds.origin,
            size(bounds.size.width - wide, bounds.size.height),
        );
        let minimap = Bounds::new(
            point(text.right(), bounds.top()),
            size(wide, bounds.size.height),
        );
        (text, Some(minimap))
    }

    /// Where everything is in the minimap as of the last frame, and the room it has.
    pub(crate) fn minimap_metrics(&self) -> Option<(Metrics, Bounds<Pixels>)> {
        let layout = self.layout?;
        let area = layout.minimap?;
        let (max_scroll, _) = self.scroll_limits()?;
        let metrics = Metrics::new(Input {
            scale: self.appearance.minimap_scale,
            height: area.size.height.as_f32(),
            rows: self.rows.total(),
            line_height: layout.line_height,
            scroll: self.scroll_top,
            max_scroll,
            viewport: layout.height(),
        });
        Some((metrics, area))
    }

    /// What a frame draws of the minimap.
    pub(crate) fn minimap_frame(&mut self, cx: &Context<Self>) -> Option<Minimap> {
        let (metrics, bounds) = self.minimap_metrics()?;
        let rows = self.minimap_rows(&metrics);
        let width = bounds.size.width.as_f32();
        let columns = columns_shown(width, metrics.cell);
        let marks = self.minimap_marks(&metrics, (width, columns), cx);
        let to_hsla = |value| Hsla::from(color(value));
        let colors = &cx.vireo_theme().colors;
        let ink = to_hsla(colors.text);
        let grip = if self.dragging_minimap() {
            Grip::Held
        } else if self.minimap.hover {
            Grip::Hovered
        } else {
            Grip::Idle
        };
        Some(Minimap {
            bounds,
            tint: ink.opacity(TINT_OPACITY),
            edge: to_hsla(colors.border).opacity(EDGE_OPACITY),
            slider: metrics.slider,
            ink,
            grip,
            rows,
            palette: self.minimap_palette(),
            cell: metrics.cell,
            columns,
            under: marks.under,
            over: marks.over,
        })
    }

    /// The lines in view, made when they have not been, with the pixel each one starts at.
    fn minimap_rows(&mut self, metrics: &Metrics) -> Vec<Row> {
        let Some(style) = &self.style else {
            return Vec::new();
        };
        let shape = Shape {
            tab_width: style.tab_width,
            wrap_columns: style.wrap_columns,
            syntax: self.syntax.generation(),
            hints: self.inlays.generation(),
        };
        let guard = self.editor.buffer();
        let buffer = &*guard;
        self.minimap.tiles.validate(buffer, shape);
        let places: Vec<(usize, usize, usize)> = metrics
            .visible()
            .filter_map(|cell_row| {
                // A row of a block is a gap between the lines.
                let (line, sub) = self.rows.text_at(metrics.row_drawn(cell_row))?;
                Some((cell_row, line, sub))
            })
            .collect();
        let mut lines: Vec<usize> = places.iter().map(|(_, line, _)| *line).collect();
        lines.dedup();
        let source = Source {
            buffer,
            syntax: &self.syntax,
            inlays: &self.inlays,
        };
        self.minimap.tiles.fill(&lines, &source);
        places
            .into_iter()
            .filter_map(|(cell_row, line, sub)| {
                Some(Row {
                    y: metrics.y_of(cell_row),
                    piece: u16::try_from(sub).unwrap_or(u16::MAX),
                    blocks: Rc::clone(self.minimap.tiles.get(line)?),
                })
            })
            .collect()
    }

    /// The color of each highlight class, as dim as the minimap keeps text, then of plain text.
    fn minimap_palette(&self) -> [Hsla; PLAIN as usize + 1] {
        let mut palette = [Hsla::transparent_black(); PLAIN as usize + 1];
        let Some(style) = &self.style else {
            return palette;
        };
        for (slot, run) in palette.iter_mut().zip(style.syntax.iter()) {
            *slot = run
                .and_then(|run| run.color)
                .unwrap_or(style.color)
                .opacity(TEXT_OPACITY);
        }
        palette[usize::from(PLAIN)] = style.color.opacity(PLAIN_OPACITY);
        palette
    }

    /// Whether the pointer is over the minimap.
    pub(crate) fn over_minimap(&self, position: Point<Pixels>) -> bool {
        self.layout
            .and_then(|layout| layout.minimap)
            .is_some_and(|area| area.contains(&position))
    }

    /// Whether the minimap is being dragged.
    pub(crate) fn dragging_minimap(&self) -> bool {
        matches!(self.drag, Some(Drag::Minimap { .. }))
    }

    /// A press on the minimap: off the slider it first scrolls to the row pressed, and either way
    /// it holds the slider where it was grabbed until the button is released.
    pub(crate) fn minimap_press(
        &mut self,
        event: &MouseDownEvent,
        hitbox: HitboxId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((metrics, area)) = self.minimap_metrics() else {
            return;
        };
        let y = (event.position.y - area.top()).as_f32();
        if !metrics.on_slider(y) {
            let viewport = self.layout.map_or(0.0, |layout| layout.height());
            self.set_scroll(metrics.scroll_for_click(y, viewport), self.scroll_left);
        }
        let Some((metrics, _)) = self.minimap_metrics() else {
            return;
        };
        self.dismiss_popups(cx);
        self.drag = Some(Drag::Minimap {
            grab: y - metrics.slider.0,
        });
        window.capture_pointer(hitbox);
        cx.notify();
    }

    /// Moves the slider along with the pointer, which holds it `grab` pixels from its top.
    pub(crate) fn drag_minimap(
        &mut self,
        grab: f32,
        position: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        let Some((metrics, area)) = self.minimap_metrics() else {
            return;
        };
        let y = (position.y - area.top()).as_f32();
        if self.set_scroll(metrics.scroll_for_slider(y - grab), self.scroll_left) {
            cx.notify();
        }
    }
}
