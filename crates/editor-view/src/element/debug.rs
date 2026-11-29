//! What debugging adds to a frame: the dots of breakpoints in the gutter, the arrow at the
//! line the program stopped on, and the band that tints the line.

use std::collections::HashMap;

use vireo_ui::gpui::assets::IconName;
use vireo_ui::gpui::{
    AnyElement, App, Bounds, Context, Hsla, Pixels, SharedString, TransformationMatrix, Window,
    fill, point, px, size,
};
use vireo_ui::tip::Tip;
use vireo_ui::zoom::zoomed;
use vireo_ui::{ActiveVireoTheme as _, color};

use super::{Grid, tip_over};
use crate::debug::{BreakpointKind, BreakpointMark, BreakpointState, ExecutionMark};
use crate::geometry::gutter_padding_left;
use crate::rows::Visible;
use crate::view::EditorView;

/// Diameter of a dot.
const DOT: f32 = 10.0;
/// Diameter of the hole in the dot of a conditional breakpoint.
const HOLE: f32 = 4.0;
/// Side of the icons: the arrow and the diamond of a logpoint.
const ICON: f32 = 13.0;
/// How much of its color the dot under the pointer shows, as a preview.
const PREVIEW_OPACITY: f32 = 0.38;
/// How much of its color the dot of a breakpoint that is not in effect keeps.
const DIM_OPACITY: f32 = 0.55;
/// How much of the warning color the line the program stopped on is tinted with, and how
/// much the line of a frame that called it.
const BAND_CURRENT: f32 = 0.20;
const BAND_CALLER: f32 = 0.09;

/// One dot.
struct Dot {
    bounds: Bounds<Pixels>,
    fill: Hsla,
    /// Drawn around the dot, in place of filling it, for a breakpoint turned off.
    ring: Option<Hsla>,
    /// The color of the hole in the middle, which a conditional breakpoint has.
    hole: Option<Hsla>,
}

/// One icon.
struct Glyph {
    bounds: Bounds<Pixels>,
    path: SharedString,
    color: Hsla,
}

/// The debugging marks of a frame.
#[derive(Default)]
pub(super) struct DebugMarks {
    dots: Vec<Dot>,
    glyphs: Vec<Glyph>,
    /// The tint of the line the program is stopped on, with the box it covers.
    pub bands: Vec<(Bounds<Pixels>, Hsla)>,
    /// Where a click on a line's slot lands, with the line.
    pub hits: Vec<(Bounds<Pixels>, usize)>,
    /// What each mark says when the pointer rests on it.
    tips: Vec<(Bounds<Pixels>, Tip)>,
    /// The tips, laid out for the frame.
    tip_elements: Vec<AnyElement>,
}

impl DebugMarks {
    /// Lays out the tips of the marks, which show when the pointer rests on them.
    pub(super) fn prepaint_tips(&mut self, window: &mut Window, cx: &mut App) {
        self.tip_elements = self
            .tips
            .iter()
            .enumerate()
            .map(|(index, (area, tip))| {
                tip_over("breakpoint", index, (*area, tip.clone()), window, cx)
            })
            .collect();
    }

    pub(super) fn paint_tips(&mut self, window: &mut Window, cx: &mut App) {
        for tip in &mut self.tip_elements {
            tip.paint(window, cx);
        }
    }

    pub(super) fn paint(&self, window: &mut Window, cx: &App) {
        for dot in &self.dots {
            let quad = fill(dot.bounds, dot.fill).corner_radii(dot.bounds.size.width / 2.0);
            window.paint_quad(match dot.ring {
                Some(ring) => quad.border_widths(zoomed(1.5)).border_color(ring),
                None => quad,
            });
            if let Some(ground) = dot.hole {
                let hole =
                    Bounds::centered_at(dot.bounds.center(), size(zoomed(HOLE), zoomed(HOLE)));
                window.paint_quad(fill(hole, ground).corner_radii(zoomed(HOLE / 2.0)));
            }
        }
        for glyph in &self.glyphs {
            if let Err(error) = window.paint_svg(
                glyph.bounds,
                glyph.path.clone(),
                None,
                TransformationMatrix::unit(),
                glyph.color,
                cx,
            ) {
                tracing::warn!(%error, "failed to paint a debugging mark");
            }
        }
    }
}

/// Whether a run button is in `slot`, which then belongs to it.
fn has_run_button(view: &EditorView, slot: Bounds<Pixels>) -> bool {
    view.runs
        .hits
        .iter()
        .any(|(bounds, _)| bounds.origin == slot.origin)
}

/// What a tip says of a breakpoint.
fn describe(mark: &BreakpointMark) -> (&'static str, Option<String>) {
    let title = match (mark.state, mark.kind) {
        (BreakpointState::Disabled, _) => "Disabled breakpoint",
        (BreakpointState::Unverified, _) => "Unverified breakpoint",
        (_, BreakpointKind::Stop) => "Breakpoint",
        (_, BreakpointKind::Conditional) => "Conditional breakpoint",
        (_, BreakpointKind::Log) => "Logpoint",
    };
    (title, mark.note.clone())
}

impl EditorView {
    /// Whether the slot of `line` at the left edge of the gutter is `slot` and free: there is room
    /// for it, and no breakpoint, stop of the program or run button has it.
    pub(super) fn edge_is_free(&self, line: usize, slot: Bounds<Pixels>) -> bool {
        self.appearance.line_numbers.shown()
            && !has_run_button(self, slot)
            && !self.current_marks().iter().any(|mark| mark.line == line)
            && self
                .current_execution()
                .is_none_or(|stopped| stopped.line != line)
    }

    /// The marks of the lines in view: a dot for each breakpoint, the arrow and the band of the
    /// line the program stopped on, and a faint dot on the line under the pointer, unless the
    /// lightbulb of `bulb` has the slot of that line.
    pub(super) fn debug_marks(
        &mut self,
        rows: &Visible,
        grid: &Grid,
        bulb: Option<usize>,
        cx: &Context<Self>,
    ) -> DebugMarks {
        let mut out = DebugMarks::default();
        // Only files can be debugged, and the slots are the room the line numbers leave.
        if self.path().is_none() || !self.appearance.line_numbers.shown() {
            self.debug.hits.clear();
            return out;
        }
        let marks: HashMap<usize, BreakpointMark> = self
            .current_marks()
            .into_iter()
            .map(|mark| (mark.line, mark))
            .collect();
        let execution = self.current_execution();
        let colors = &cx.vireo_theme().colors;
        let hsla = |value| Hsla::from(color(value));
        let palette = Palette {
            error: hsla(colors.error),
            info: hsla(colors.info),
            warning: hsla(colors.warning),
            muted: hsla(colors.text_muted),
            ground: hsla(colors.editor_background),
        };
        self.debug.hits.clear();
        let hovered = self.debug.hovered;
        for line in rows.iter() {
            let slot = Bounds::new(
                point(grid.bounds.left(), grid.row_top(line)),
                size(px(gutter_padding_left()), px(grid.line_height)),
            );
            out.hits.push((slot, line));
            self.debug.hits.push((slot, line));
            match marks.get(&line) {
                Some(mark) => {
                    add_breakpoint(&mut out, slot, mark, &palette);
                    let (title, note) = describe(mark);
                    let tip = Tip::new(title);
                    out.tips
                        .push((slot, note.map_or(tip.clone(), |note| tip.detail(note))));
                }
                None if hovered == Some(line)
                    && bulb != Some(line)
                    && execution.is_none_or(|at| at.line != line)
                    && !has_run_button(self, slot) =>
                {
                    let bounds = Bounds::centered_at(slot.center(), size(zoomed(DOT), zoomed(DOT)));
                    out.dots.push(Dot {
                        bounds,
                        fill: palette.error.opacity(PREVIEW_OPACITY),
                        ring: None,
                        hole: None,
                    });
                }
                None => {}
            }
            if let Some(mark) = execution.filter(|mark| mark.line == line) {
                add_execution(&mut out, slot, mark, grid.band(line), &palette);
            }
        }
        out
    }
}

/// The colors the marks are drawn in.
struct Palette {
    error: Hsla,
    info: Hsla,
    warning: Hsla,
    muted: Hsla,
    ground: Hsla,
}

fn add_breakpoint(out: &mut DebugMarks, slot: Bounds<Pixels>, mark: &BreakpointMark, p: &Palette) {
    let bounds = Bounds::centered_at(slot.center(), size(zoomed(DOT), zoomed(DOT)));
    if mark.kind == BreakpointKind::Log {
        let tint = match mark.state {
            BreakpointState::Active => p.info,
            BreakpointState::Disabled => p.info.opacity(DIM_OPACITY),
            BreakpointState::Unverified => p.muted.opacity(DIM_OPACITY),
        };
        out.glyphs.push(Glyph {
            bounds: Bounds::centered_at(slot.center(), size(zoomed(ICON), zoomed(ICON))),
            path: IconName::Diamond.path(),
            color: tint,
        });
        return;
    }
    let (fill, ring) = match mark.state {
        BreakpointState::Active => (p.error, None),
        BreakpointState::Disabled => (Hsla::transparent_black(), Some(p.error.opacity(0.7))),
        BreakpointState::Unverified => (p.muted.opacity(DIM_OPACITY), None),
    };
    out.dots.push(Dot {
        bounds,
        fill,
        ring,
        hole: (mark.kind == BreakpointKind::Conditional).then_some(p.ground),
    });
}

fn add_execution(
    out: &mut DebugMarks,
    slot: Bounds<Pixels>,
    mark: ExecutionMark,
    band: Bounds<Pixels>,
    p: &Palette,
) {
    let (opacity, icon) = if mark.current {
        (BAND_CURRENT, IconName::ArrowRight)
    } else {
        (BAND_CALLER, IconName::CornerDownRight)
    };
    out.bands.push((band, p.warning.opacity(opacity)));
    out.glyphs.push(Glyph {
        bounds: Bounds::centered_at(slot.center(), size(zoomed(ICON), zoomed(ICON))),
        path: icon.path(),
        color: if mark.current {
            p.warning
        } else {
            p.warning.opacity(0.7)
        },
    });
}
