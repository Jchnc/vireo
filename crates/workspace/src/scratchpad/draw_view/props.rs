//! The panel of settings that floats at the left of the canvas: the colors, the lines and the
//! text of what is picked, or of what the tool in hand will draw. It shows only what means
//! something for what it is about.

use vireo_scratchpad::{
    Dash, Element, Fill, Head, Ink, OPACITIES, Order, Prop, Pt, Route, STROKE_WIDTHS, Shape, Style,
    TEXT_SIZES, Tool, same_size,
};
use vireo_ui::form::{FieldSize, IconButton};
use vireo_ui::gpui::assets::IconName;
use vireo_ui::gpui::component::{ActiveTheme as _, Theme, h_flex, v_flex};
use vireo_ui::gpui::prelude::FluentBuilder as _;
use vireo_ui::gpui::{
    AnyElement, Context, Div, ElementId, Hsla, InteractiveElement as _, IntoElement,
    ParentElement as _, StatefulInteractiveElement as _, Styled as _, div, px,
};
use vireo_ui::tip::Tipped;
use vireo_ui::zoom::zoomed;

use super::DrawView;
use super::bars::{Piece, floating};
use crate::scratchpad::canvas::{glyph, ink_color};

/// How wide the panel is, at a zoom of one.
const WIDTH: f32 = 212.0;
/// How far the panel is from the edge of the canvas, and from the top of it below the tools, at a
/// zoom of one.
const INSET: f32 = 12.0;
const TOP: f32 = 64.0;
/// How wide and tall a sample in a button is, at a zoom of one.
const SAMPLE: (f32, f32) = (24.0, 14.0);

/// Which settings the panel offers.
#[derive(Clone, Copy, Default)]
#[allow(clippy::struct_excessive_bools, reason = "one flag for each setting")]
struct Show {
    stroke: bool,
    fill: bool,
    width: bool,
    dash: bool,
    round: bool,
    sketchy: bool,
    opacity: bool,
    text_size: bool,
    heads: bool,
    route: bool,
}

impl Show {
    /// What the settings mean for `tool`, which has nothing picked.
    fn of_tool(tool: Tool) -> Self {
        let shape = |round: bool| Self {
            stroke: true,
            fill: true,
            width: true,
            dash: true,
            round,
            sketchy: true,
            opacity: true,
            text_size: true,
            heads: false,
            route: false,
        };
        let line = Self {
            stroke: true,
            width: true,
            dash: true,
            sketchy: true,
            opacity: true,
            ..Self::default()
        };
        match tool {
            Tool::Rectangle => shape(true),
            Tool::Diamond | Tool::Ellipse => shape(false),
            Tool::Arrow => Self {
                heads: true,
                route: true,
                ..line
            },
            Tool::Line => line,
            Tool::Pen => Self {
                sketchy: false,
                ..line
            },
            Tool::Text => Self {
                stroke: true,
                opacity: true,
                text_size: true,
                ..Self::default()
            },
            _ => Self::default(),
        }
    }

    /// What the settings mean for what is picked: whatever any of it has.
    fn of_elements<'a>(elements: impl Iterator<Item = &'a Element>) -> Self {
        let mut show = Self::default();
        for element in elements {
            show.stroke |= element.takes(Prop::Ink(Ink::Ink));
            show.fill |= element.takes(Prop::Fill(Fill::None));
            show.width |= element.takes(Prop::Width(0.0));
            show.dash |= element.takes(Prop::Dash(Dash::Solid));
            show.round |= element.takes(Prop::Round(true));
            show.sketchy |= element.takes(Prop::Sketchy(true));
            show.opacity |= element.takes(Prop::Opacity(1.0));
            show.text_size |= element.takes(Prop::TextSize(0.0));
            show.heads |= element.takes(Prop::EndHead(Head::None));
            show.route |= element.takes(Prop::Route(Route::Straight));
        }
        show
    }

    fn any(self) -> bool {
        self.stroke || self.width || self.opacity || self.text_size
    }
}

/// A number that tells the buttons of a row apart, from the value each stands for.
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
fn id_of(value: f32) -> usize {
    (value * 10.0).round().max(0.0) as usize
}

/// A line of the panel: its name, over what sets it.
fn section(theme: &Theme, name: &str, body: impl IntoElement) -> Div {
    v_flex()
        .gap_1()
        .child(
            div()
                .text_size(zoomed(11.0))
                .text_color(theme.muted_foreground)
                .child(name.to_owned()),
        )
        .child(body)
}

/// `panel` with the two sections that there are side by side, or the one there is.
fn beside(panel: Div, first: Option<Div>, second: Option<Div>) -> Div {
    match (first, second) {
        (Some(first), Some(second)) => panel.child(h_flex().gap_2().child(first).child(second)),
        (Some(only), None) | (None, Some(only)) => panel.child(only),
        (None, None) => panel,
    }
}

/// A button of the panel that is one of a few choices.
fn choice(
    theme: &Theme,
    id: impl Into<ElementId>,
    chosen: bool,
    tip: &str,
    body: impl IntoElement,
    on_click: impl Fn(&mut vireo_ui::gpui::Window, &mut vireo_ui::gpui::App) + 'static,
) -> AnyElement {
    let id = id.into();
    let accent = theme.primary;
    let hover = theme.list_hover;
    let button = div()
        .id(id.clone())
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .min_w(zoomed(28.0))
        .h(zoomed(26.0))
        .px_1()
        .rounded(theme.radius)
        .border_1()
        .border_color(if chosen {
            accent.opacity(0.55)
        } else {
            Hsla::transparent_black()
        })
        .when(chosen, |button| button.bg(accent.opacity(0.18)))
        .when(!chosen, |button| button.hover(|style| style.bg(hover)))
        .cursor_pointer()
        .child(body)
        .on_click(move |_, window, cx| on_click(window, cx));
    Tipped::new(id, tip.to_owned(), button).into_any_element()
}

/// A sample line of the width and the style given, for a button.
fn line_sample(width: f32, dash: Dash, sketchy: bool) -> impl IntoElement {
    let style = Style {
        width,
        dash,
        sketchy,
        end_head: Head::None,
        ..Style::default()
    };
    let (w, h) = SAMPLE;
    let line = Shape::Arrow {
        from: [2.0, h / 2.0],
        to: [w - 2.0, h / 2.0],
    };
    glyph(Element::new(0, line, &style), w, h)
}

/// A sample arrow with the heads given, for a button.
fn head_sample(start: Head, end: Head) -> impl IntoElement {
    let style = Style {
        width: 1.6,
        start_head: start,
        end_head: end,
        ..Style::default()
    };
    let (w, h) = SAMPLE;
    let arrow = Shape::Arrow {
        from: [3.0, h / 2.0],
        to: [w - 3.0, h / 2.0],
    };
    glyph(Element::new(0, arrow, &style), w, h)
}

/// A sample arrow that goes by the route given, for a button.
fn route_sample(route: Route) -> impl IntoElement {
    let style = Style {
        width: 1.6,
        route,
        ..Style::default()
    };
    let (w, h) = SAMPLE;
    let arrow = Shape::Arrow {
        from: [3.0, h - 3.0],
        to: [w - 3.0, 3.0],
    };
    glyph(Element::new(0, arrow, &style), w, h)
}

/// A sample rectangle with the fill and the corners given, for a button.
fn box_sample(fill: Fill, fill_ink: Ink, round: bool, sketchy: bool) -> impl IntoElement {
    let style = Style {
        width: 1.6,
        fill,
        fill_ink,
        round,
        sketchy,
        ..Style::default()
    };
    let (w, h) = SAMPLE;
    let rect = Shape::Rect {
        min: [3.0, 1.5],
        max: [w - 3.0, h - 1.5],
    };
    glyph(Element::new(0, rect, &style), w, h)
}

impl DrawView {
    /// What the settings show: the settings of what is picked, which are those of the first
    /// element that has each, and those of the pen for the rest.
    fn shown_style(&self) -> Style {
        let mut style = self.style;
        let picked: Vec<&Element> = self.picked_elements().map(AsRef::as_ref).collect();
        let first = |prop: Prop| {
            picked
                .iter()
                .find(|element| element.takes(prop))
                .map(|e| e.style())
        };
        if let Some(s) = first(Prop::Ink(Ink::Ink)) {
            style.ink = s.ink;
        }
        if let Some(s) = first(Prop::Fill(Fill::None)) {
            style.fill = s.fill;
            style.fill_ink = s.fill_ink;
        }
        if let Some(s) = first(Prop::Width(0.0)) {
            style.width = s.width;
        }
        if let Some(s) = first(Prop::Dash(Dash::Solid)) {
            style.dash = s.dash;
        }
        if let Some(s) = first(Prop::Round(true)) {
            style.round = s.round;
        }
        if let Some(s) = first(Prop::Sketchy(true)) {
            style.sketchy = s.sketchy;
        }
        if let Some(s) = first(Prop::Opacity(1.0)) {
            style.opacity = s.opacity;
        }
        if let Some(s) = first(Prop::TextSize(0.0)) {
            style.text_size = s.text_size;
        }
        if let Some(s) = first(Prop::EndHead(Head::None)) {
            style.start_head = s.start_head;
            style.end_head = s.end_head;
        }
        if let Some(s) = first(Prop::Route(Route::Straight)) {
            style.route = s.route;
        }
        style
    }

    /// A row of colors to choose from, `current` being the one that is chosen.
    fn render_inks(
        theme: &Theme,
        current: Ink,
        prefix: &'static str,
        prop: fn(Ink) -> Prop,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        h_flex().gap_1().flex_wrap().children(Ink::ALL.map(|ink| {
            let color = ink_color(ink, theme);
            let swatch = div()
                .id((prefix, ink as usize))
                .flex_none()
                .size(zoomed(20.0))
                .flex()
                .items_center()
                .justify_center()
                .rounded_full()
                .cursor_pointer()
                .border_1()
                .border_color(if current == ink {
                    color
                } else {
                    Hsla::transparent_black()
                })
                .child(div().size(zoomed(12.0)).rounded_full().bg(color))
                .on_click(cx.listener(move |this, _, _, cx| this.set_prop(prop(ink), cx)));
            Tipped::new((prefix, ink as usize), ink.label(), swatch)
        }))
    }

    /// The panel, when there is anything to set.
    pub(super) fn render_props(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let show = if self.selected.is_empty() {
            Show::of_tool(self.tool)
        } else {
            Show::of_elements(self.picked_elements().map(AsRef::as_ref))
        };
        if !show.any() {
            self.chrome.remove(Piece::Props);
            return None;
        }
        let theme = cx.theme().clone();
        let style = self.shown_style();
        let mut panel = v_flex().gap_2p5().px_3().pb_3().pt_1().w(zoomed(WIDTH));
        if show.stroke {
            let colors = Self::render_inks(&theme, style.ink, "draw-ink", Prop::Ink, cx);
            panel = panel.child(section(&theme, "Stroke", colors));
        }
        if show.fill {
            panel = panel.child(Self::fill_section(&theme, style, cx));
        }
        panel = Self::line_sections(panel, &theme, style, show, cx);
        if show.round || show.sketchy {
            panel = panel.child(Self::edges_section(&theme, style, show, cx));
        }
        if show.route {
            panel = panel.child(Self::route_section(&theme, style, cx));
        }
        if show.heads {
            panel = panel.child(Self::heads_section(&theme, style, cx));
        }
        panel = Self::tone_sections(panel, &theme, style, show, cx);
        if !self.selected.is_empty() {
            panel = panel.child(Self::arrange_section(&theme, self.grouping(), cx));
        }
        let placed = div().absolute().top(zoomed(TOP)).max_h_full();
        // It stays on the side that has less of the drawing under it.
        let at_left = self.props_at_left();
        let placed = if at_left {
            placed.left(zoomed(INSET))
        } else {
            placed.right(zoomed(INSET))
        };
        if !self.props_open {
            return Some(self.props_button(placed, &theme, cx));
        }
        let tucked = if at_left {
            IconName::ChevronLeft
        } else {
            IconName::ChevronRight
        };
        let header = h_flex()
            .flex_none()
            .items_center()
            .justify_between()
            .pl_3()
            .pr_1()
            .pt_1()
            .child(
                div()
                    .text_size(zoomed(11.0))
                    .text_color(theme.muted_foreground)
                    .child("Style"),
            )
            .child(
                IconButton::new("draw-props-close", tucked)
                    .size(FieldSize::Small)
                    .tooltip("Hide the Style")
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_props(cx))),
            );
        Some(
            placed
                .child(
                    floating(&theme)
                        .id("draw-props")
                        .flex()
                        .flex_col()
                        .max_h(px(self.canvas_size()[1] - 120.0).max(zoomed(120.0)))
                        .child(self.chrome.probe(Piece::Props))
                        .child(header)
                        .child(
                            div()
                                .id("draw-props-rows")
                                .min_h_0()
                                .overflow_y_scroll()
                                .child(panel),
                        ),
                )
                .into_any_element(),
        )
    }

    /// The button that brings the panel of settings back, in `placed`, while it is tucked away.
    fn props_button(&self, placed: Div, theme: &Theme, cx: &mut Context<Self>) -> AnyElement {
        placed
            .child(
                floating(theme)
                    .p_1()
                    .child(self.chrome.probe(Piece::Props))
                    .child(
                        IconButton::new("draw-props-open", IconName::Palette)
                            .size(FieldSize::Small)
                            .tooltip("Show the Style")
                            .on_click(cx.listener(|this, _, _, cx| this.toggle_props(cx))),
                    ),
            )
            .into_any_element()
    }

    /// Shows or hides the panel of settings, which the drawing remembers.
    fn toggle_props(&mut self, cx: &mut Context<Self>) {
        self.props_open = !self.props_open;
        // The panel comes back as it was left: folded stays folded when the drawing is opened
        // again.
        self.board.set_folded(!self.props_open);
        self.changed(cx);
    }

    /// The width and the style of the lines.
    fn line_sections(
        panel: Div,
        theme: &Theme,
        style: Style,
        show: Show,
        cx: &mut Context<Self>,
    ) -> Div {
        let widths = show.width.then(|| {
            let widths = h_flex().gap_0p5().children(STROKE_WIDTHS.map(|width| {
                let tip = if width < 2.0 {
                    "Thin"
                } else if width < 3.0 {
                    "Regular"
                } else {
                    "Bold"
                };
                let chosen = same_size(style.width, width);
                choice(
                    theme,
                    ("draw-width", id_of(width)),
                    chosen,
                    tip,
                    line_sample(width, Dash::Solid, false),
                    Self::setter(Prop::Width(width), cx),
                )
            }));
            section(theme, "Stroke width", widths)
        });
        let dashes = show.dash.then(|| {
            let dashes =
                h_flex()
                    .gap_0p5()
                    .children([Dash::Solid, Dash::Dashed, Dash::Dotted].map(|dash| {
                        let tip = match dash {
                            Dash::Solid => "Solid",
                            Dash::Dashed => "Dashed",
                            Dash::Dotted => "Dotted",
                        };
                        choice(
                            theme,
                            ("draw-dash", dash as usize),
                            style.dash == dash,
                            tip,
                            line_sample(2.0, dash, false),
                            Self::setter(Prop::Dash(dash), cx),
                        )
                    }));
            section(theme, "Stroke style", dashes)
        });
        panel.children(widths).children(dashes)
    }

    /// The opacity and the size of the text.
    fn tone_sections(
        mut panel: Div,
        theme: &Theme,
        style: Style,
        show: Show,
        cx: &mut Context<Self>,
    ) -> Div {
        if show.opacity {
            let steps = h_flex().gap_0p5().children(OPACITIES.map(|opacity| {
                let label = format!("{:.0}", opacity * 100.0);
                choice(
                    theme,
                    ("draw-opacity", id_of(opacity)),
                    same_size(style.opacity, opacity),
                    &format!("{label}% opaque"),
                    div().text_size(zoomed(11.0)).child(label),
                    Self::setter(Prop::Opacity(opacity), cx),
                )
            }));
            panel = panel.child(section(theme, "Opacity", steps));
        }
        if show.text_size {
            let sizes =
                h_flex()
                    .gap_0p5()
                    .children(["S", "M", "L", "XL"].into_iter().zip(TEXT_SIZES).map(
                        |(label, size)| {
                            choice(
                                theme,
                                ("draw-text-size", id_of(size)),
                                same_size(style.text_size, size),
                                &format!("Text size {label}"),
                                div().text_size(zoomed(11.0)).child(label),
                                Self::setter(Prop::TextSize(size), cx),
                            )
                        },
                    ));
            panel = panel.child(section(theme, "Text size", sizes));
        }
        panel
    }

    /// What a choice of the panel does when it is clicked: sets `prop`.
    fn setter(
        prop: Prop,
        cx: &mut Context<Self>,
    ) -> impl Fn(&mut vireo_ui::gpui::Window, &mut vireo_ui::gpui::App) + 'static {
        let view = cx.entity().downgrade();
        move |_, cx| {
            let _ = view.update(cx, |this, cx| this.set_prop(prop, cx));
        }
    }

    /// Whether the panel is at the left of the canvas rather than the right: where fewer of the
    /// elements of the drawing are under it.
    fn props_at_left(&self) -> bool {
        let view = self.view();
        let picked = self.picked();
        let boxes: Vec<((Pt, Pt), usize)> = self
            .board
            .elements()
            .iter()
            .map(|element| {
                let (min, max) = element.bounds();
                // What is picked is what is being worked on, which the panel keeps off of.
                let weight = if picked.contains(&element.key) {
                    PICKED_WEIGHT
                } else {
                    1
                };
                ((view.to_screen(min), view.to_screen(max)), weight)
            })
            .collect();
        let width = zoomed(WIDTH).as_f32();
        let inset = zoomed(INSET).as_f32();
        left_is_emptier(
            &boxes,
            [inset, inset + width],
            self.canvas_size()[0] - inset - width,
        )
    }

    fn fill_section(theme: &Theme, style: Style, cx: &mut Context<Self>) -> Div {
        let kinds = [
            (Fill::None, "No fill"),
            (Fill::Hatch, "Hatched"),
            (Fill::Solid, "Solid"),
        ];
        let buttons = h_flex().gap_0p5().children(kinds.map(|(fill, tip)| {
            choice(
                theme,
                ("draw-fill", fill as usize),
                style.fill == fill,
                tip,
                box_sample(fill, style.fill_ink, false, false),
                Self::setter(Prop::Fill(fill), cx),
            )
        }));
        let mut body = v_flex().gap_1p5().child(buttons);
        if style.fill != Fill::None {
            body = body.child(Self::render_inks(
                theme,
                style.fill_ink,
                "draw-fill-ink",
                Prop::FillInk,
                cx,
            ));
        }
        section(theme, "Fill", body)
    }

    fn edges_section(theme: &Theme, style: Style, show: Show, cx: &mut Context<Self>) -> Div {
        let corners = show.round.then(|| {
            let mut body = h_flex().gap_0p5();
            for (round, tip) in [(false, "Sharp corners"), (true, "Rounded corners")] {
                body = body.child(choice(
                    theme,
                    ("draw-round", usize::from(round)),
                    style.round == round,
                    tip,
                    box_sample(Fill::None, style.fill_ink, round, false),
                    Self::setter(Prop::Round(round), cx),
                ));
            }
            section(theme, "Corners", body)
        });
        let edges = show.sketchy.then(|| {
            let mut body = h_flex().gap_0p5();
            for (sketchy, tip) in [(false, "Clean lines"), (true, "Sketchy lines")] {
                body = body.child(choice(
                    theme,
                    ("draw-sketchy", usize::from(sketchy)),
                    style.sketchy == sketchy,
                    tip,
                    line_sample(2.0, Dash::Solid, sketchy),
                    Self::setter(Prop::Sketchy(sketchy), cx),
                ));
            }
            section(theme, "Edges", body)
        });
        beside(v_flex(), corners, edges)
    }

    /// How an arrow gets from its start to its end.
    fn route_section(theme: &Theme, style: Style, cx: &mut Context<Self>) -> Div {
        let routes = h_flex().gap_0p5().children(Route::ALL.map(|route| {
            choice(
                theme,
                ("draw-route", route as usize),
                style.route == route,
                route.label(),
                route_sample(route),
                Self::setter(Prop::Route(route), cx),
            )
        }));
        section(theme, "Arrow type", routes)
    }

    fn heads_section(theme: &Theme, style: Style, cx: &mut Context<Self>) -> Div {
        let row = |start: bool, cx: &mut Context<Self>| {
            h_flex().gap_0p5().children(Head::ALL.map(|head| {
                let (current, prop) = if start {
                    (style.start_head, Prop::StartHead(head))
                } else {
                    (style.end_head, Prop::EndHead(head))
                };
                let sample = if start {
                    head_sample(head, Head::None)
                } else {
                    head_sample(Head::None, head)
                };
                choice(
                    theme,
                    (
                        if start {
                            "draw-start-head"
                        } else {
                            "draw-end-head"
                        },
                        head as usize,
                    ),
                    current == head,
                    head.label(),
                    sample,
                    Self::setter(prop, cx),
                )
            }))
        };
        v_flex()
            .gap_2()
            .child(section(theme, "Start", row(true, cx)))
            .child(section(theme, "End", row(false, cx)))
    }

    /// Where what is picked is in the stack, and copies and deletes.
    fn arrange_section(theme: &Theme, grouping: (bool, bool), cx: &mut Context<Self>) -> Div {
        let order = |id: &'static str,
                     icon: IconName,
                     tip: &'static str,
                     keys: &'static str,
                     order: Order,
                     cx: &mut Context<Self>| {
            IconButton::new(id, icon)
                .size(FieldSize::Small)
                .tooltip(tip)
                .shortcut(keys)
                .on_click(cx.listener(move |this, _, _, cx| this.order(order, cx)))
        };
        let layers = h_flex()
            .gap_0p5()
            .child(order(
                "draw-back",
                IconName::SendToBack,
                "Send to Back",
                "Ctrl+Shift+[",
                Order::Back,
                cx,
            ))
            .child(order(
                "draw-backward",
                IconName::ChevronDown,
                "Send Backward",
                "Ctrl+[",
                Order::Backward,
                cx,
            ))
            .child(order(
                "draw-forward",
                IconName::ChevronUp,
                "Bring Forward",
                "Ctrl+]",
                Order::Forward,
                cx,
            ))
            .child(order(
                "draw-front",
                IconName::BringToFront,
                "Bring to Front",
                "Ctrl+Shift+]",
                Order::Front,
                cx,
            ));
        let (can_group, can_ungroup) = grouping;
        let actions = h_flex()
            .gap_0p5()
            .child(
                IconButton::new("draw-group", IconName::Group)
                    .size(FieldSize::Small)
                    .tooltip("Group")
                    .shortcut(vireo_ui::primary("Ctrl+G"))
                    .disabled(!can_group)
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.group_picked(&super::GroupPicked, window, cx);
                    })),
            )
            .child(
                IconButton::new("draw-ungroup", IconName::Ungroup)
                    .size(FieldSize::Small)
                    .tooltip("Ungroup")
                    .shortcut(vireo_ui::primary("Ctrl+Shift+G"))
                    .disabled(!can_ungroup)
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.ungroup_picked(&super::UngroupPicked, window, cx);
                    })),
            )
            .child(
                IconButton::new("draw-duplicate", IconName::Copy)
                    .size(FieldSize::Small)
                    .tooltip("Duplicate")
                    .shortcut(vireo_ui::primary("Ctrl+D"))
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.duplicate(&super::Duplicate, window, cx);
                    })),
            )
            .child(
                IconButton::new("draw-delete", IconName::Trash)
                    .size(FieldSize::Small)
                    .tooltip("Delete")
                    .shortcut("Delete")
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.delete_selected(&super::DeleteSelected, window, cx);
                    })),
            );
        section(
            theme,
            "Arrange",
            v_flex().gap_1().child(layers).child(actions),
        )
    }
}

/// How many drawings of the other elements a picked element counts for, when the side of the
/// canvas the panel goes to is chosen.
const PICKED_WEIGHT: usize = 1000;

/// Whether less is under a strip of the canvas from `left[0]` to `left[1]` than under one of the
/// same width that starts at `right`, all in pixels from its left edge: the boxes that are over
/// it, each counted as many times as its weight. A tie is the left, where the panel starts.
fn left_is_emptier(boxes: &[((Pt, Pt), usize)], left: [f32; 2], right: f32) -> bool {
    let width = left[1] - left[0];
    let under = |from: f32| {
        boxes
            .iter()
            .filter(|((min, max), _)| max[0] > from && min[0] < from + width)
            .map(|(_, weight)| weight)
            .sum::<usize>()
    };
    under(left[0]) <= under(right)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_panel_goes_to_the_side_with_less_under_it() {
        let boxes = [
            (([20.0, 100.0], [120.0, 200.0]), 1),
            (([40.0, 300.0], [90.0, 340.0]), 1),
        ];
        assert!(!left_is_emptier(&boxes, [12.0, 224.0], 764.0));
        assert!(
            left_is_emptier(&[], [12.0, 224.0], 764.0),
            "a tie is the left"
        );
        let both = [
            (([20.0, 0.0], [60.0, 10.0]), 1),
            (([800.0, 0.0], [900.0, 10.0]), 1),
        ];
        assert!(left_is_emptier(&both, [12.0, 224.0], 764.0));
        // What only touches the strip is not under it.
        let beside = [(([224.0, 0.0], [300.0, 10.0]), 1)];
        assert!(left_is_emptier(&beside, [12.0, 224.0], 764.0));
    }

    #[test]
    fn the_panel_keeps_off_what_is_picked_even_when_the_rest_is_on_that_side_too() {
        let boxes = [
            (([20.0, 0.0], [60.0, 10.0]), 1),
            (([30.0, 50.0], [70.0, 90.0]), 1),
            (([40.0, 100.0], [80.0, 130.0]), 1),
            (([800.0, 0.0], [900.0, 10.0]), PICKED_WEIGHT),
        ];
        assert!(left_is_emptier(&boxes, [12.0, 224.0], 764.0));
        let mirrored = [
            (([20.0, 0.0], [60.0, 10.0]), PICKED_WEIGHT),
            (([800.0, 0.0], [900.0, 10.0]), 1),
            (([820.0, 50.0], [900.0, 90.0]), 1),
        ];
        assert!(!left_is_emptier(&mirrored, [12.0, 224.0], 764.0));
    }

    #[test]
    fn a_tool_offers_what_it_draws_with() {
        let rectangle = Show::of_tool(Tool::Rectangle);
        assert!(rectangle.fill && rectangle.round && rectangle.text_size);
        assert!(
            !Show::of_tool(Tool::Diamond).round,
            "only a rectangle has corners"
        );
        let arrow = Show::of_tool(Tool::Arrow);
        assert!(arrow.heads && arrow.route && !arrow.fill);
        assert!(!Show::of_tool(Tool::Line).route, "a line has no bends");
        assert!(!Show::of_tool(Tool::Line).heads);
        assert!(
            !Show::of_tool(Tool::Pen).sketchy,
            "a pen line is drawn by hand already"
        );
        let text = Show::of_tool(Tool::Text);
        assert!(text.text_size && !text.width);
        assert!(!Show::of_tool(Tool::Select).any());
        assert!(!Show::of_tool(Tool::Eraser).any());
    }

    #[test]
    fn what_is_picked_offers_what_any_of_it_has() {
        let style = Style::default();
        let rect = Element::new(
            1,
            Shape::rect([0.0, 0.0], [10.0, 10.0]).expect("big"),
            &style,
        );
        let text = Element::new(2, Shape::text([0.0, 0.0], "a", 20.0).expect("text"), &style);
        let picture = Element::new(3, Shape::image([0.0, 0.0], [10.0, 10.0], "a.png"), &style);
        let both = Show::of_elements([&rect, &text].into_iter());
        assert!(both.fill && both.text_size && both.width);
        let alone = Show::of_elements([&text].into_iter());
        assert!(!alone.fill && !alone.width && alone.text_size);
        assert!(!Show::of_elements([&picture].into_iter()).any());
    }

    #[test]
    fn buttons_of_a_row_have_names_of_their_own() {
        let widths: Vec<usize> = STROKE_WIDTHS.iter().map(|w| id_of(*w)).collect();
        assert!(widths.windows(2).all(|pair| pair[0] != pair[1]));
        let sizes: Vec<usize> = TEXT_SIZES.iter().map(|s| id_of(*s)).collect();
        assert!(sizes.windows(2).all(|pair| pair[0] != pair[1]));
    }
}
