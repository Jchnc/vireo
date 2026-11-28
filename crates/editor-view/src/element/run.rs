//! Run buttons in the gutter: a play icon beside each program and test, which
//! shows how the last run went.

use std::collections::HashSet;
use std::time::Duration;

use vireo_language::RunnableKind;
use vireo_ui::gpui::assets::IconName;
use vireo_ui::gpui::{
    App, Bounds, Context, Hsla, Pixels, SharedString, TransformationMatrix, Window, fill, point,
    px, radians, size,
};
use vireo_ui::{ActiveVireoTheme as _, color};

use super::Grid;
use crate::geometry::gutter_padding_left;
use crate::rows::Visible;
use crate::runs::{RunState, describe};
use crate::view::EditorView;
use vireo_ui::tip::Tip;
use vireo_ui::zoom::zoomed;

/// Side of the icon, before the zoom; the button is the whole left padding of the gutter,
/// which holds no numbers.
const ICON: f32 = 12.0;
/// How much of the muted text color an idle play icon keeps.
const IDLE_OPACITY: f32 = 0.5;
/// How much of the accent color the button under the pointer gets behind it.
const HOVER_OPACITY: f32 = 0.16;
const HOVER_RADIUS: f32 = 4.0;
/// Milliseconds a spinner takes to turn once.
const SPIN: Duration = Duration::from_millis(900);

/// One button's icon.
struct Icon {
    bounds: Bounds<Pixels>,
    path: SharedString,
    color: Hsla,
    spinning: bool,
}

/// The run buttons of a frame.
#[derive(Default)]
pub(super) struct RunButtons {
    icons: Vec<Icon>,
    /// The button under the pointer, which is lit.
    lit: Option<(Bounds<Pixels>, Hsla)>,
    /// Where each can be clicked, with the index of its item.
    pub hits: Vec<(Bounds<Pixels>, usize)>,
    /// What each says when the pointer rests on it.
    pub tips: Vec<(Bounds<Pixels>, Tip)>,
}

impl RunButtons {
    /// Whether an icon turns, which keeps frames coming.
    fn spinning(&self) -> bool {
        self.icons.iter().any(|icon| icon.spinning)
    }

    pub(super) fn paint(&self, window: &mut Window, cx: &App) {
        if let Some((bounds, color)) = self.lit {
            window.paint_quad(fill(bounds, color).corner_radii(zoomed(HOVER_RADIUS)));
        }
        // The icons hold still when the user asked for less motion.
        let moving = self.spinning() && !cx.reduce_motion();
        for icon in &self.icons {
            let turn = if icon.spinning && moving {
                spin(icon.bounds, window)
            } else {
                TransformationMatrix::unit()
            };
            if let Err(error) =
                window.paint_svg(icon.bounds, icon.path.clone(), None, turn, icon.color, cx)
            {
                tracing::warn!(%error, "failed to paint a run button");
            }
        }
        if moving {
            // At the pace of every loop, not of the display; see `motion`.
            vireo_ui::motion::keep_looping(window, cx);
        }
    }
}

/// The rotation of a spinner in `bounds` at this moment, around its center.
fn spin(bounds: Bounds<Pixels>, window: &Window) -> TransformationMatrix {
    let turn = vireo_ui::motion::turn(SPIN);
    let scale = window.scale_factor();
    let center = bounds.center();
    TransformationMatrix::unit()
        .translate(center.scale(scale))
        .rotate(radians(turn * std::f32::consts::TAU))
        .translate(center.scale(-scale))
}

/// The icon and color that show how a run went; a button that has not
/// run is a play icon.
fn look(
    kind: RunnableKind,
    state: Option<RunState>,
    lit: bool,
    cx: &Context<EditorView>,
) -> (IconName, Hsla) {
    let colors = &cx.vireo_theme().colors;
    let hsla = |value| Hsla::from(color(value));
    // A request is sent rather than run.
    let idle = if kind == RunnableKind::Request {
        IconName::SendHorizontal
    } else {
        IconName::Play
    };
    match state {
        _ if lit => (idle, hsla(colors.accent)),
        Some(RunState::Running) => (IconName::LoaderCircle, hsla(colors.accent)),
        Some(RunState::Passed) => (IconName::CircleCheck, hsla(colors.success)),
        Some(RunState::Failed) => (IconName::CircleX, hsla(colors.error)),
        None => (idle, hsla(colors.text_muted).opacity(IDLE_OPACITY)),
    }
}

impl EditorView {
    /// The buttons of the programs and tests in view.
    pub(super) fn run_buttons(
        &mut self,
        rows: &Visible,
        grid: &Grid,
        cx: &Context<Self>,
    ) -> RunButtons {
        let mut out = RunButtons::default();
        if !self.appearance.run_buttons || self.runs.is_empty() {
            self.runs.hits.clear();
            return out;
        }
        // Without the edits since the items were found, where they are is
        // not known, and no button is better than one on the wrong line.
        let changes = self.changes_since_runnables().unwrap_or_default();
        let hovered = self.runs.hovered;
        // A breakpoint takes the slot of the line it is on.
        let marked: HashSet<usize> = self.current_marks().iter().map(|mark| mark.line).collect();
        for item in self.runs.shown(rows, &changes) {
            if marked.contains(&item.line) {
                continue;
            }
            let Some(runnable) = self.runs.item(item.index) else {
                continue;
            };
            let lit = hovered == Some(item.index);
            let (icon, tint) = look(runnable.kind, item.state, lit, cx);
            let slot = Bounds::new(
                point(grid.bounds.left(), grid.row_top(item.line)),
                size(px(gutter_padding_left()), px(grid.line_height)),
            );
            if lit {
                let accent = Hsla::from(color(cx.vireo_theme().colors.accent));
                out.lit = Some((slot, accent.opacity(HOVER_OPACITY)));
            }
            out.icons.push(Icon {
                bounds: Bounds::centered_at(slot.center(), size(zoomed(ICON), zoomed(ICON))),
                path: icon.path(),
                color: tint,
                spinning: !lit && item.state == Some(RunState::Running),
            });
            out.hits.push((slot, item.index));
            let (label, detail) = describe(runnable, item.state);
            let mut tip = Tip::new(label);
            if let Some(detail) = detail {
                tip = tip.detail(detail);
            }
            out.tips.push((slot, tip));
        }
        self.runs.hits.clone_from(&out.hits);
        out
    }
}
