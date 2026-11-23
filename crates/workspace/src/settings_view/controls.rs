//! How the settings tab looks: page headers, grouped cards, rows and the
//! controls in them.
//!
//! Every control sits in the same frame (one height, radius, border and
//! focus ring) and in a column of one width, so the controls of a page line
//! up whatever their kind.

use vireo_ui::gpui::assets::IconName as Lucide;
use vireo_ui::gpui::base::NumberInput as StepField;
use vireo_ui::gpui::component::input::{Input, InputState};
use vireo_ui::gpui::component::{Icon, Sizable as _, Theme, h_flex, v_flex};
use vireo_ui::gpui::prelude::FluentBuilder as _;
use vireo_ui::gpui::{
    AnyElement, Div, ElementId, Entity, FocusHandle, FontWeight, InteractiveElement as _,
    IntoElement, ParentElement as _, Pixels, SharedString, Stateful,
    StatefulInteractiveElement as _, Styled, TextAlign, div, px,
};

/// Width of the column the controls of a page share.
pub(super) const CONTROL_WIDTH: f32 = 208.0;

/// Height of every control.
pub(super) const CONTROL_HEIGHT: f32 = 28.0;

/// Room kept beside a control for the reset button.
const RESET_SLOT: f32 = 24.0;

/// Text size of rows and controls.
const TEXT: f32 = 13.0;

/// Corner radius of the cards.
const CARD_RADIUS: Pixels = px(8.0);

/// Width of the stepper column of a number field.
const STEPPER_WIDTH: f32 = 22.0;

/// The frame of a field: the border, background and focus ring shared by
/// text, number and choice fields. The ring shows while `focus` or anything
/// inside the frame has the focus.
pub(super) fn field_frame(
    id: impl Into<ElementId>,
    focus: &FocusHandle,
    locked: bool,
    theme: &Theme,
) -> Stateful<Div> {
    let ring = theme.ring;
    let hover = theme.muted_foreground.opacity(0.5);
    div()
        .id(id)
        .track_focus(focus)
        .flex_none()
        .flex()
        .items_center()
        .w(px(CONTROL_WIDTH))
        .h(px(CONTROL_HEIGHT))
        .rounded(theme.radius)
        .border_1()
        .border_color(theme.input)
        .bg(theme.background)
        .text_size(px(TEXT))
        .text_color(theme.foreground)
        .when(locked, |el| el.opacity(0.5))
        .when(!locked, |el| {
            el.hover(move |style| style.border_color(hover))
        })
        .in_focus(move |style| style.border_color(ring))
}

/// A one-line text field.
pub(super) fn text_field(
    id: impl Into<ElementId>,
    input: &Entity<InputState>,
    focus: &FocusHandle,
    locked: bool,
    theme: &Theme,
) -> AnyElement {
    field_frame(id, focus, locked, theme)
        .child(
            Input::new(input)
                .small()
                .appearance(false)
                .disabled(locked)
                .text_size(px(TEXT)),
        )
        .into_any_element()
}

/// A field for a number: the value right-aligned, with small steppers in
/// the frame. The arrow keys step it too.
pub(super) fn number_field(
    id: impl Into<ElementId>,
    input: &Entity<InputState>,
    label: &'static str,
    focus: &FocusHandle,
    locked: bool,
    theme: &Theme,
) -> AnyElement {
    let (muted, foreground) = (theme.muted_foreground, theme.foreground);
    let (hover, border) = (theme.list_hover, theme.border);
    let corner = (theme.radius - px(1.0)).max(px(0.0));
    let stepper = StepField::new(input)
        .disabled(locked)
        .accessibility_label(label)
        .controls_right()
        .size_full()
        .input(
            Input::new(input)
                .small()
                .appearance(false)
                .disabled(locked)
                .text_size(px(TEXT))
                .text_align(TextAlign::Right),
        )
        .increment_button(move |button| {
            button
                .w(px(STEPPER_WIDTH))
                .flex()
                .items_center()
                .justify_center()
                .border_l_1()
                .border_b_1()
                .border_color(border)
                .rounded_tr(corner)
                .text_color(muted)
                .hover(move |style| style.bg(hover).text_color(foreground))
                .child(Icon::new(Lucide::ChevronUp).size(px(10.0)))
        })
        .decrement_button(move |button| {
            button
                .w(px(STEPPER_WIDTH))
                .flex()
                .items_center()
                .justify_center()
                .border_l_1()
                .border_color(border)
                .rounded_br(corner)
                .text_color(muted)
                .hover(move |style| style.bg(hover).text_color(foreground))
                .child(Icon::new(Lucide::ChevronDown).size(px(10.0)))
        });
    field_frame(id, focus, locked, theme)
        .child(stepper)
        .into_any_element()
}

/// A dropdown: `select` is the library's, drawn without a frame of its own.
pub(super) fn select_field(
    id: impl Into<ElementId>,
    select: impl IntoElement,
    focus: &FocusHandle,
    locked: bool,
    theme: &Theme,
) -> AnyElement {
    field_frame(id, focus, locked, theme)
        .child(select)
        .into_any_element()
}

/// The title and summary at the top of a page.
pub(super) fn page_header(title: &'static str, summary: &'static str, theme: &Theme) -> Div {
    v_flex()
        .gap_1()
        .pt_8()
        .pb_2()
        .child(
            div()
                .text_size(px(20.0))
                .line_height(px(26.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme.foreground)
                .child(title),
        )
        .child(
            div()
                .text_size(px(TEXT))
                .text_color(theme.muted_foreground)
                .child(summary),
        )
}

/// The small title above a group of rows.
pub(super) fn group_title(title: &'static str, theme: &Theme) -> Div {
    div()
        .pt_6()
        .pb_2()
        .px_1()
        .text_size(px(12.0))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(theme.muted_foreground)
        .child(title)
}

/// A bordered card holding `rows`, a hairline between each two.
pub(super) fn group_card(rows: Vec<AnyElement>, theme: &Theme) -> Div {
    let mut card = v_flex()
        .w_full()
        .rounded(CARD_RADIUS)
        .border_1()
        .border_color(theme.border)
        .bg(theme.secondary);
    for (index, row) in rows.into_iter().enumerate() {
        if index > 0 {
            card = card.child(div().h(px(1.0)).mx_4().bg(theme.border.opacity(0.6)));
        }
        card = card.child(row);
    }
    card
}

/// What is shown when a search finds nothing.
pub(super) fn empty_state(query: &str, theme: &Theme) -> Div {
    v_flex()
        .items_center()
        .gap_2()
        .py_16()
        .child(
            Icon::new(Lucide::SearchX)
                .size(px(28.0))
                .text_color(theme.muted_foreground.opacity(0.7)),
        )
        .child(
            div()
                .text_size(px(14.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme.foreground)
                .child("No settings found"),
        )
        .child(
            div()
                .max_w(px(360.0))
                .text_center()
                .text_size(px(12.0))
                .text_color(theme.muted_foreground)
                .child(format!(
                    "Nothing matches \u{201c}{}\u{201d}. Try another word, or part of a setting's key.",
                    query.trim()
                )),
        )
}

/// An entry of the page list.
pub(super) fn nav_item(
    id: impl Into<ElementId>,
    icon: Lucide,
    title: &'static str,
    selected: bool,
    theme: &Theme,
) -> Stateful<Div> {
    let (hover, ring) = (theme.list_hover, theme.ring);
    div()
        .id(id)
        .tab_index(0)
        .flex()
        .items_center()
        .gap_2p5()
        .w_full()
        .h(px(28.0))
        .px_2p5()
        .rounded(theme.radius)
        .border_1()
        .border_color(theme.transparent)
        .text_size(px(TEXT))
        .cursor_pointer()
        .focus_visible(move |style| style.border_color(ring))
        .when(selected, |el| {
            el.bg(theme.list_active)
                .text_color(theme.foreground)
                .font_weight(FontWeight::MEDIUM)
        })
        .when(!selected, |el| {
            el.text_color(theme.muted_foreground)
                .hover(move |style| style.bg(hover))
        })
        .child(Icon::new(icon).size(px(15.0)).text_color(if selected {
            theme.primary
        } else {
            theme.muted_foreground
        }))
        .child(title)
}

/// One row: what the setting is called and does on the left, its control in
/// the shared column on the right.
pub(super) struct SettingRow {
    id: &'static str,
    title: &'static str,
    key: Option<&'static str>,
    description: &'static str,
    modified: bool,
    error: Option<String>,
    control: AnyElement,
    reset: Option<AnyElement>,
    first: bool,
    last: bool,
}

impl SettingRow {
    pub(super) fn new(
        id: &'static str,
        title: &'static str,
        description: &'static str,
        control: AnyElement,
    ) -> Self {
        Self {
            id,
            title,
            key: None,
            description,
            modified: false,
            error: None,
            control,
            reset: None,
            first: true,
            last: true,
        }
    }

    /// Tells whether the row is the first or last of its card, so the hover
    /// color follows the card's corners.
    pub(super) fn edges(mut self, first: bool, last: bool) -> Self {
        self.first = first;
        self.last = last;
        self
    }

    /// The key in the settings file, shown while the pointer is over the row.
    pub(super) fn key(mut self, key: &'static str) -> Self {
        self.key = Some(key);
        self
    }

    /// Marks the value as differing from the default.
    pub(super) fn modified(mut self, modified: bool) -> Self {
        self.modified = modified;
        self
    }

    /// Why what was typed is not accepted, shown under the control.
    pub(super) fn error(mut self, error: Option<String>) -> Self {
        self.error = error;
        self
    }

    /// A button shown beside the control while the pointer is over the row.
    pub(super) fn reset(mut self, reset: Option<AnyElement>) -> Self {
        self.reset = reset;
        self
    }

    pub(super) fn render(self, theme: &Theme) -> AnyElement {
        let hover = theme.list_hover.opacity(0.5);
        let id = self.id;
        let title = h_flex()
            .gap_2()
            .items_center()
            .child(
                div()
                    .font_weight(FontWeight::MEDIUM)
                    .line_height(px(18.0))
                    .text_color(theme.foreground)
                    .child(self.title),
            )
            .when_some(self.key, |el, key| {
                el.child(
                    div()
                        .invisible()
                        .group_hover(id, Styled::visible)
                        .text_size(px(11.0))
                        .font_family(theme.mono_font_family.clone())
                        .text_color(theme.muted_foreground.opacity(0.8))
                        .child(key),
                )
            });
        let description = div()
            .text_size(px(12.0))
            .line_height(px(17.0))
            .text_color(theme.muted_foreground)
            .child(self.description);
        let control = v_flex()
            .flex_none()
            .items_end()
            .gap_1()
            .child(
                h_flex()
                    .items_center()
                    .gap_1()
                    .child(div().flex_none().w(px(RESET_SLOT)).children(self.reset))
                    .child(
                        h_flex()
                            .min_w(px(CONTROL_WIDTH))
                            .justify_end()
                            .child(self.control),
                    ),
            )
            .when_some(self.error, |el, error| {
                el.child(
                    div()
                        .w(px(CONTROL_WIDTH))
                        .text_size(px(12.0))
                        .line_height(px(16.0))
                        .text_color(theme.danger)
                        .child(error),
                )
            });
        h_flex()
            .id(ElementId::from(id))
            .group(id)
            .relative()
            .items_start()
            .gap_6()
            .px_4()
            .py_3()
            .text_size(px(TEXT))
            .when(self.first, |el| el.rounded_t(CARD_RADIUS - px(1.0)))
            .when(self.last, |el| el.rounded_b(CARD_RADIUS - px(1.0)))
            .hover(move |style| style.bg(hover))
            .when(self.modified, |el| el.child(modified_dot(id, theme)))
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .gap_0p5()
                    .child(title)
                    .child(description),
            )
            .child(div().flex_none().pt(px(4.0)).child(control))
            .into_any_element()
    }
}

/// The dot in the margin of a row whose value is not the default.
fn modified_dot(id: &'static str, theme: &Theme) -> impl IntoElement {
    div()
        .id(SharedString::from(format!("modified-{id}")))
        .absolute()
        .left(px(6.0))
        .top(px(18.0))
        .size(px(6.0))
        .rounded_full()
        .bg(theme.primary)
        .tooltip(vireo_ui::tooltip("Changed from the default"))
}
