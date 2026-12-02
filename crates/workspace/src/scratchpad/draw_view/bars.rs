//! The bars of a drawing: the line with its title and the commands that write it out, and the
//! pieces that float over the canvas, which are the tools, undo and redo, and the zoom.

use std::cell::Cell;
use std::rc::Rc;

use vireo_scratchpad::{MAX_ZOOM, MIN_ZOOM, Pt, Tool};
use vireo_ui::form::{FieldSize, IconButton, TextField};
use vireo_ui::gpui::assets::IconName;
use vireo_ui::gpui::component::{ActiveTheme as _, Theme, h_flex};
use vireo_ui::gpui::{
    AnyElement, Bounds, Context, Div, InteractiveElement as _, IntoElement, ParentElement as _,
    Pixels, Point, StatefulInteractiveElement as _, Styled as _, canvas, div, px,
};
use vireo_ui::menu::{Menu, MenuItem};
use vireo_ui::surface::{Surface, popover};
use vireo_ui::tip::{Tip, Tipped};
use vireo_ui::zoom::zoomed;

use super::{DrawView, Redo, Undo, ZOOM_STEP};

/// What one button of the tools does.
struct ToolSpec {
    tool: Tool,
    icon: IconName,
    label: &'static str,
    /// The key that chooses it, as the tip shows it.
    keys: &'static str,
    /// What else chooses it, which the tip says in words.
    also: &'static str,
}

const fn spec(
    tool: Tool,
    icon: IconName,
    label: &'static str,
    keys: &'static str,
    also: &'static str,
) -> ToolSpec {
    ToolSpec {
        tool,
        icon,
        label,
        keys,
        also,
    }
}

/// The tools, in groups that the bar sets apart: moving, drawing shapes and lines, adding.
const GROUPS: [&[ToolSpec]; 3] = [
    &[
        spec(
            Tool::Select,
            IconName::MousePointer2,
            "Select",
            "V",
            "Or press 1",
        ),
        spec(
            Tool::Hand,
            IconName::Hand,
            "Move the Canvas",
            "H",
            "Or hold Space and drag",
        ),
    ],
    &[
        spec(
            Tool::Rectangle,
            IconName::Square,
            "Rectangle",
            "R",
            "Or press 2",
        ),
        spec(
            Tool::Diamond,
            IconName::Diamond,
            "Diamond",
            "D",
            "Or press 3",
        ),
        spec(
            Tool::Ellipse,
            IconName::Circle,
            "Ellipse",
            "O",
            "Or press 4",
        ),
        spec(
            Tool::Arrow,
            IconName::MoveUpRight,
            "Arrow",
            "A",
            "Or press 5",
        ),
        spec(Tool::Line, IconName::Minus, "Line", "L", "Or press 6"),
        spec(Tool::Pen, IconName::Pencil, "Draw", "P", "Or press 7"),
    ],
    &[
        spec(
            Tool::Text,
            IconName::Type,
            "Text",
            "T",
            "Or press 8, or double click the canvas",
        ),
        spec(
            Tool::Image,
            IconName::ImagePlus,
            "Add a Picture",
            "9",
            "Or paste or drop one",
        ),
        spec(Tool::Eraser, IconName::Eraser, "Eraser", "E", "Or press 0"),
    ],
];

/// The pieces that float over the canvas.
#[derive(Clone, Copy)]
pub(super) enum Piece {
    Tools,
    History,
    Zoom,
    Props,
}

/// Where the pieces that float over the canvas were painted last, which what else is put over
/// the canvas keeps clear of: the box that is typed in beside turned words must not hide the
/// zoom or the settings, which it would otherwise be put right over.
#[derive(Default)]
pub(super) struct Chrome {
    pieces: [Cell<Bounds<Pixels>>; 4],
}

impl Chrome {
    /// An element for `piece`, to be put inside it, which notes where the piece is as it is
    /// painted.
    pub(super) fn probe(self: &Rc<Self>, piece: Piece) -> impl IntoElement + use<> {
        let chrome = Rc::clone(self);
        canvas(
            move |bounds, _, _| chrome.pieces[piece as usize].set(bounds),
            |_, (), _, _| {},
        )
        .absolute()
        .size_full()
    }

    /// Notes that `piece` is not there, as when the panel of settings has nothing to set.
    pub(super) fn remove(&self, piece: Piece) {
        self.pieces[piece as usize].set(Bounds::default());
    }

    /// The pieces that are there, each as its top left corner and its bottom right in pixels
    /// from `origin`, the corner of the canvas.
    pub(super) fn rects(&self, origin: Point<Pixels>) -> Vec<(Pt, Pt)> {
        self.pieces
            .iter()
            .map(Cell::get)
            .filter(|bounds| !bounds.is_empty())
            .map(|bounds| {
                let min = bounds.origin - origin;
                let max = bounds.bottom_right() - origin;
                (
                    [min.x.as_f32(), min.y.as_f32()],
                    [max.x.as_f32(), max.y.as_f32()],
                )
            })
            .collect()
    }
}

/// A surface that floats over the canvas: the popover of the menus, over everything under it.
pub(super) fn floating(theme: &Theme) -> Div {
    popover(div().occlude(), theme, Surface::Large)
}

fn rule(theme: &Theme) -> Div {
    div()
        .flex_none()
        .w(px(1.0))
        .h(zoomed(16.0))
        .mx_1()
        .bg(theme.border)
}

impl DrawView {
    /// The line above the canvas: the title, and what writes the drawing out.
    pub(super) fn render_header(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme().clone();
        let view = cx.entity().downgrade();
        let picked = !self.selected.is_empty();
        let empty = self.board.is_empty();
        let export = IconButton::new("draw-export-button", IconName::ImageDown)
            .size(FieldSize::Small)
            .disabled(empty)
            .tooltip("Export as a Picture")
            .dropdown("draw-export", move |_, _| {
                Menu::new()
                    .item(
                        MenuItem::new("Save as PNG\u{2026}")
                            .icon(IconName::ImageDown)
                            .on_view(&view, |this, _, cx| this.export(false, false, cx)),
                    )
                    .item(
                        MenuItem::new("Save What Is Selected as PNG\u{2026}")
                            .icon(IconName::ImageDown)
                            .disabled(!picked)
                            .on_view(&view, |this, _, cx| this.export(true, false, cx)),
                    )
                    .separator()
                    .item(
                        MenuItem::new("Copy as PNG")
                            .icon(IconName::ClipboardCopy)
                            .on_view(&view, |this, _, cx| this.export(false, true, cx)),
                    )
                    .item(
                        MenuItem::new("Copy What Is Selected as PNG")
                            .icon(IconName::ClipboardCopy)
                            .disabled(!picked)
                            .on_view(&view, |this, _, cx| this.export(true, true, cx)),
                    )
            });
        h_flex()
            .flex_none()
            .min_h(zoomed(38.0))
            .px_3()
            .items_center()
            .gap_0p5()
            .border_b_1()
            .border_color(theme.border)
            .child(
                div()
                    .flex_none()
                    .w(zoomed(240.0))
                    .child(TextField::new("draw-title", &self.title).bare(true)),
            )
            .child(div().flex_1().min_w(px(8.0)))
            .child(
                IconButton::new("draw-grid", IconName::LayoutGrid)
                    .size(FieldSize::Small)
                    .toggled(self.grid)
                    .tooltip("Show the Grid and Snap to It")
                    .shortcut("G")
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_grid(cx))),
            )
            .child(export)
    }

    /// One button of the tools.
    fn render_tool(&self, spec: &ToolSpec, cx: &mut Context<Self>) -> IconButton {
        let tool = spec.tool;
        IconButton::new(("draw-tool", tool as usize), spec.icon)
            .size(FieldSize::Small)
            .toggled(self.tool == tool && tool != Tool::Image)
            .tooltip(Tip::new(spec.label).keys(spec.keys).detail(spec.also))
            .on_click(cx.listener(move |this, _, window, cx| this.use_tool(tool, window, cx)))
    }

    /// The tools, in a bar that floats at the top of the canvas.
    pub(super) fn render_tools(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme().clone();
        let mut bar = floating(&theme).flex().items_center().gap_0p5().p_1();
        for (at, group) in GROUPS.iter().enumerate() {
            if at > 0 {
                bar = bar.child(rule(&theme));
            }
            for spec in *group {
                bar = bar.child(self.render_tool(spec, cx));
            }
        }
        let sticky = self.sticky;
        bar.child(self.chrome.probe(Piece::Tools))
            .child(rule(&theme))
            .child(
                IconButton::new(
                    "draw-sticky",
                    if sticky {
                        IconName::Lock
                    } else {
                        IconName::LockOpen
                    },
                )
                .size(FieldSize::Small)
                .toggled(sticky)
                .tooltip(if sticky {
                    "The Tool Stays Active"
                } else {
                    "Keep the Tool Active"
                })
                .on_click(cx.listener(|this, _, _, cx| {
                    this.sticky = !this.sticky;
                    cx.notify();
                })),
            )
    }

    /// Undo and redo, at the bottom left of the canvas.
    pub(super) fn render_history(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme().clone();
        floating(&theme)
            .flex()
            .items_center()
            .gap_0p5()
            .p_1()
            .child(self.chrome.probe(Piece::History))
            .child(
                IconButton::new("draw-undo", IconName::Undo2)
                    .size(FieldSize::Small)
                    .disabled(!self.board.can_undo())
                    .tooltip("Undo")
                    .shortcut(vireo_ui::primary("Ctrl+Z"))
                    .on_click(cx.listener(|this, _, window, cx| this.undo(&Undo, window, cx))),
            )
            .child(
                IconButton::new("draw-redo", IconName::Redo2)
                    .size(FieldSize::Small)
                    .disabled(!self.board.can_redo())
                    .tooltip("Redo")
                    .shortcut(vireo_ui::primary("Ctrl+Y"))
                    .on_click(cx.listener(|this, _, window, cx| this.redo(&Redo, window, cx))),
            )
    }

    /// Zooming and fitting, at the bottom right of the canvas.
    pub(super) fn render_zoom(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme().clone();
        let percent = format!("{:.0}%", self.view().zoom * 100.0);
        floating(&theme)
            .flex()
            .items_center()
            .gap_0p5()
            .p_1()
            .child(self.chrome.probe(Piece::Zoom))
            .child(
                IconButton::new("draw-zoom-out", IconName::ZoomOut)
                    .size(FieldSize::Small)
                    .disabled(self.view().zoom <= MIN_ZOOM)
                    .tooltip("Zoom Out")
                    .shortcut("-")
                    .on_click(cx.listener(|this, _, _, cx| this.zoom_by(1.0 / ZOOM_STEP, cx))),
            )
            .child(Tipped::new(
                "draw-zoom-percent",
                "Actual Size",
                div()
                    .id("draw-zoom-percent")
                    .w(zoomed(42.0))
                    .text_center()
                    .text_size(zoomed(12.0))
                    .text_color(theme.muted_foreground)
                    .cursor_pointer()
                    .child(percent)
                    .on_click(cx.listener(|this, _, _, cx| this.actual_size(cx))),
            ))
            .child(
                IconButton::new("draw-zoom-in", IconName::ZoomIn)
                    .size(FieldSize::Small)
                    .disabled(self.view().zoom >= MAX_ZOOM)
                    .tooltip("Zoom In")
                    .shortcut("+")
                    .on_click(cx.listener(|this, _, _, cx| this.zoom_by(ZOOM_STEP, cx))),
            )
            .child(
                IconButton::new("draw-fit", IconName::Focus)
                    .size(FieldSize::Small)
                    .tooltip("Fit the Drawing")
                    .shortcut("F")
                    .on_click(cx.listener(|this, _, _, cx| this.fit(cx))),
            )
    }

    /// The floating pieces over the canvas, placed at its edges.
    pub(super) fn render_floating(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let inset = zoomed(12.0);
        vec![
            div()
                .absolute()
                .top(inset)
                .left_0()
                .right_0()
                .flex()
                .justify_center()
                .child(self.render_tools(cx))
                .into_any_element(),
            div()
                .absolute()
                .left(inset)
                .bottom(inset)
                .child(self.render_history(cx))
                .into_any_element(),
            div()
                .absolute()
                .right(inset)
                .bottom(inset)
                .child(self.render_zoom(cx))
                .into_any_element(),
        ]
    }
}
