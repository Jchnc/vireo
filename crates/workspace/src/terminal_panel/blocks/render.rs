//! Drawing the blocks: only those in view, and of a long output only the lines in view.

use std::cell::Cell;
use std::rc::Rc;

use vireo_terminal::{Block, PromptStyle, TermColor};
use vireo_ui::form::IconButton;
use vireo_ui::gpui::assets::IconName as Lucide;
use vireo_ui::gpui::component::{h_flex, v_flex};
use vireo_ui::gpui::prelude::FluentBuilder as _;
use vireo_ui::gpui::{
    AnyElement, App, Bounds, Context, Div, Font, FontWeight, Hsla, InteractiveElement as _,
    IntoElement, MouseButton, ParentElement as _, Pixels, SharedString, Styled, Window, canvas,
    div, px,
};
use vireo_ui::zoom::{crisp, hairline, snap, zoomed};
use vireo_ui::{ActiveVireoTheme as _, color};

use super::layout::{self, Sizes};
use super::{Frame, State, text};
use crate::terminal_panel::{INSET, PADDING, Palette, TerminalPanel, text_lines};

/// The colors of the blocks, all from the theme.
struct Tones {
    muted: Hsla,
    border: Hsla,
    error: Hsla,
    hover: Hsla,
    accent_cell: TermColor,
}

impl Tones {
    fn new(cx: &App) -> Self {
        let colors = &cx.vireo_theme().colors;
        let accent = colors.accent;
        Self {
            muted: color(colors.text_muted).into(),
            border: color(colors.border).into(),
            error: color(colors.error).into(),
            hover: Hsla::from(color(colors.hover)).opacity(0.6),
            accent_cell: TermColor::Rgb(accent.r, accent.g, accent.b),
        }
    }
}

/// Lines of the terminal to draw as the terminal draws them.
struct Rows {
    /// The first line of them in the terminal.
    first: usize,
    count: usize,
    /// Where they start, in pixels from the top of the first block.
    top: f32,
    /// A line and a column up to which the cells are drawn in the accent: the prompt.
    tint: Option<(usize, u16)>,
}

/// What is drawn with the blocks around.
struct Scene<'a> {
    frame: &'a Frame,
    state: &'a State,
    tones: &'a Tones,
    palette: &'a Palette,
    mono: &'a Font,
    focused: bool,
    /// Where the view starts, on a device pixel.
    view_top: f32,
}

impl TerminalPanel {
    /// The blocks of the shown shell, or `None` when it has none to show and the grid is drawn.
    pub(in crate::terminal_panel) fn render_transcript(
        &mut self,
        palette: &Palette,
        mono: &Font,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !self.lay_out_blocks(cx) {
            return None;
        }
        let session = self.session()?;
        let frame = session.blocks.frame.as_ref()?;
        let tones = Tones::new(cx);
        let scene = Scene {
            frame,
            state: &session.blocks,
            tones: &tones,
            palette,
            mono,
            focused: self.focus_handle.is_focused(window),
            view_top: snap(px(frame.view_top)).as_f32(),
        };
        let in_view = frame
            .layout
            .visible(scene.view_top, scene.view_top + frame.viewport);
        let blocks: Vec<AnyElement> = in_view
            .map(|index| self.render_block(&scene, index, cx))
            .collect();

        let area = Rc::clone(&self.grid_bounds);
        let entity = cx.entity().downgrade();
        Some(
            div()
                .id("terminal-blocks")
                .relative()
                .flex_1()
                .min_h_0()
                .overflow_hidden()
                .text_color(palette.foreground)
                .when(self.hover.is_some(), Styled::cursor_pointer)
                // The blocks are inset as the grid of a terminal without them is, so that the
                // shell has the same size in both and is not resized when a program takes the
                // screen.
                .child(
                    div()
                        .absolute()
                        .top(crisp(PADDING))
                        .bottom(crisp(PADDING))
                        .left(crisp(INSET))
                        .right(crisp(INSET))
                        .child(
                            canvas(
                                move |bounds, _, cx| {
                                    if area.get() != Some(bounds) {
                                        area.set(Some(bounds));
                                        let _ = entity.update(cx, |_, cx| cx.notify());
                                    }
                                },
                                |_, (), _, _| {},
                            )
                            .absolute()
                            .size_full(),
                        ),
                )
                .children(blocks)
                .into_any_element(),
        )
    }

    fn render_block(&self, scene: &Scene, index: usize, cx: &mut Context<Self>) -> AnyElement {
        let layout = &scene.frame.layout;
        let sizes = *layout.sizes();
        let spec = &layout.specs()[index];
        let block = &scene.frame.blocks[index];
        let (top, height) = layout.span(index).unwrap_or_default();
        let tones = scene.tones;
        let selected = scene.state.selected == Some(spec.id);
        let hovered = scene.state.hovered == Some(spec.id);
        let minimal = scene.state.style == Some(PromptStyle::Minimal);

        let command = if spec.grid_command {
            let tint = (spec.live && minimal)
                .then_some(block.input)
                .flatten()
                .and_then(|input| Some((input.row, u16::try_from(input.column).ok()?)));
            self.rows(
                scene,
                &Rows {
                    first: spec.start,
                    count: spec.command_rows,
                    top: top + layout.command_offset(index),
                    tint,
                },
                cx,
            )
        } else {
            self.command_text(scene, block, sizes)
        };
        let output = if spec.shows_output() {
            Some(self.rows(
                scene,
                &Rows {
                    first: spec.output_start,
                    count: spec.output_rows(),
                    top: top + layout.output_offset(index),
                    tint: None,
                },
                cx,
            ))
        } else if spec.shows_hidden() {
            Some(
                div()
                    .flex_none()
                    .h(px(sizes.hidden))
                    .pt(zoomed(4.0))
                    .text_size(zoomed(12.0))
                    .text_color(tones.muted)
                    .child(SharedString::from(text::hidden_label(spec.output_rows())))
                    .into_any_element(),
            )
        } else {
            None
        };

        div()
            .absolute()
            .top(px(top - scene.view_top))
            .left_0()
            .w_full()
            .h(px(height))
            .flex()
            .flex_col()
            .px(crisp(INSET))
            .pt(px(sizes.top))
            .pb(px(sizes.bottom))
            .when(index > 0, |el| {
                el.border_t(hairline()).border_color(tones.border)
            })
            .when(selected || hovered, |el| el.bg(tones.hover))
            .when(text::failed(block.state), |el| {
                el.child(
                    div()
                        .absolute()
                        .left_0()
                        .top_0()
                        .bottom_0()
                        .w(crisp(2.0))
                        .bg(tones.error),
                )
            })
            .when(spec.meta, |el| {
                el.child(Self::meta_line(scene, block, sizes))
            })
            .child(command)
            .children(output)
            .when(!spec.live && (selected || hovered), |el| {
                // Placed inside the divider, which the offset counts.
                let divider = if index > 0 { sizes.divider } else { 0.0 };
                el.child(self.actions(layout.command_offset(index) - divider, block, scene, cx))
            })
            .into_any_element()
    }

    /// The line above a block: its folder and branch, and at the right how it ended.
    fn meta_line(scene: &Scene, block: &Block, sizes: Sizes) -> Div {
        let tones = scene.tones;
        let status = text::status(block.state, |since| since.elapsed());
        let branch = scene.state.branches.get(block.id);
        h_flex()
            .flex_none()
            .h(px(sizes.meta))
            .items_center()
            .gap(zoomed(10.0))
            .text_size(zoomed(12.0))
            .text_color(tones.muted)
            .whitespace_nowrap()
            .child(
                h_flex()
                    .flex_1()
                    .min_w_0()
                    .gap(zoomed(10.0))
                    .overflow_hidden()
                    .children(block.cwd.clone().map(SharedString::from))
                    .children(branch.map(|name| SharedString::from(name.to_owned()))),
            )
            .child(
                h_flex()
                    .flex_none()
                    .gap(zoomed(12.0))
                    .children(
                        status
                            .code
                            .map(|code| div().text_color(tones.error).child(code)),
                    )
                    .children(status.time),
            )
    }

    /// The command of a block, in the weight of a heading, a line of it to a line of the grid.
    fn command_text(&self, scene: &Scene, block: &Block, sizes: Sizes) -> AnyElement {
        let columns = usize::from(self.size.0).max(1);
        let lines = text::command_lines(block.command.as_deref().unwrap_or_default(), columns);
        let strong = Font {
            weight: FontWeight::SEMIBOLD,
            ..scene.mono.clone()
        };
        v_flex()
            .flex_none()
            .w_full()
            .font(strong)
            .text_size(px(self.metrics.font_size))
            .text_color(scene.palette.foreground)
            .children(lines.into_iter().map(|line| {
                div()
                    .h(px(sizes.line))
                    .line_height(px(sizes.line))
                    .whitespace_nowrap()
                    .child(SharedString::from(line))
            }))
            .into_any_element()
    }

    /// Lines of the terminal, of which only those in view are made. They sit where they would
    /// among all of them, so that what is over them (the selection, a match, the cursor) is
    /// put as it is on the grid.
    fn rows(&self, scene: &Scene, at: &Rows, cx: &mut Context<Self>) -> AnyElement {
        let line = self.metrics.line_height;
        let in_view =
            layout::visible_rows(at.top, at.count, line, scene.view_top, scene.frame.viewport);
        let whole = px(rows_height(at.count, line));
        let (Some(terminal), false) = (self.active_terminal(), in_view.is_empty()) else {
            return div().flex_none().h(whole).into_any_element();
        };
        let first = at.first + in_view.start;
        let mut snapshot = terminal.window(first, in_view.len());
        if let Some((row, column)) = at.tint
            && let Some(cells) = row
                .checked_sub(first)
                .and_then(|index| snapshot.cells.get_mut(index))
        {
            text::tint_before(cells, column, scene.tones.accent_cell);
        }
        let overlays = self.overlays(&snapshot, first, scene.focused, cx);
        let lines = text_lines(&snapshot, scene.palette, scene.mono, line);
        div()
            .relative()
            .flex_none()
            .w_full()
            .h(whole)
            .font(scene.mono.clone())
            .text_size(px(self.metrics.font_size))
            .line_height(px(line))
            .text_color(scene.palette.foreground)
            .child(
                div()
                    .absolute()
                    .top(px(rows_height(in_view.start, line)))
                    .left_0()
                    .w_full()
                    .h(px(rows_height(in_view.len(), line)))
                    .children(overlays)
                    .child(v_flex().children(lines)),
            )
            .into_any_element()
    }

    /// The buttons at the right of the first line of a block that is hovered or selected.
    fn actions(
        &self,
        top: f32,
        block: &Block,
        scene: &Scene,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(facts) = self.facts_of(block.id) else {
            return div().into_any_element();
        };
        let id = block.id;
        let key = usize::try_from(id).unwrap_or_default();
        // The menu is the one of the right button, which the body of the panel keeps: it has to
        // outlive these buttons, which go when the menu covers the pointer.
        let anchor = Rc::new(Cell::new(Bounds::<Pixels>::default()));
        let measured = Rc::clone(&anchor);
        let menu = self.block_menu.clone();
        let more = div()
            .relative()
            .flex_none()
            .child(
                IconButton::new(("block-more", key), Lucide::Ellipsis)
                    .row()
                    .tooltip("More")
                    .on_click(move |_, window, cx| menu.open_below(anchor.get(), window, cx)),
            )
            .child(
                canvas(move |bounds, _, _| measured.set(bounds), |_, (), _, _| {})
                    .absolute()
                    .top_0()
                    .left_0()
                    .size_full(),
            );
        h_flex()
            .absolute()
            .top(px(top))
            .right(crisp(10.0))
            .gap(zoomed(2.0))
            .text_color(scene.tones.muted)
            // The buttons are not the start of a selection of text.
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    window.focus(&this.focus_handle, cx);
                    cx.stop_propagation();
                }),
            )
            .child(
                IconButton::new(("block-copy", key), Lucide::Copy)
                    .row()
                    .tooltip("Copy Output")
                    .disabled(!facts.output)
                    .on_click(cx.listener(move |this, _, _, cx| this.copy_output(id, cx))),
            )
            .child(
                IconButton::new(("block-run", key), Lucide::RotateCcw)
                    .row()
                    .tooltip("Run Again")
                    .disabled(!facts.runnable())
                    .on_click(cx.listener(move |this, _, _, cx| this.run_again(id, cx))),
            )
            .child(more)
            .into_any_element()
    }
}

/// `count` lines of `line` pixels.
#[expect(clippy::cast_precision_loss, reason = "a count of lines on a screen")]
fn rows_height(count: usize, line: f32) -> f32 {
    count as f32 * line
}
