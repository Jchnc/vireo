//! How the settings tab is laid out: page headers, grouped cards and rows.
//!
//! The controls in the rows are the shared form controls, set in a column of
//! one width so the controls of a page line up whatever their kind.

use vireo_ui::form::{FieldSize, IconButton};
use vireo_ui::gpui::assets::IconName as Lucide;

use vireo_ui::gpui::component::{Icon, Theme, h_flex, v_flex};
use vireo_ui::gpui::prelude::FluentBuilder as _;
use vireo_ui::gpui::{
    AnyElement, Div, ElementId, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement as _, Pixels, SharedString, Stateful, Styled, div, px,
};
use vireo_ui::list::ListRow;
use vireo_ui::tip::Tipped;
use vireo_ui::zoom::zoomed;

/// Width of the column the controls of a page share.
pub(super) const CONTROL_WIDTH: f32 = 208.0;

/// Room kept beside a control for the reset button.
const RESET_SLOT: f32 = 24.0;

/// The width, before the zoom, under which the pages are a rail of icons
/// rather than a list: the list and a page with a column of controls beside
/// their text no longer fit together.
const RAIL_BELOW: f32 = 720.0;

/// The width, before the zoom, under which a row puts its control under its
/// text, for the control and the text no longer fit side by side.
const STACKED_BELOW: f32 = 600.0;

/// Width of the rail of pages.
pub(super) const RAIL_WIDTH: f32 = 52.0;

/// What the tab gives up when the group it is in is narrow, from the width it
/// is drawn at.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Fit {
    /// The pages are icons in a narrow rail, named by their tips.
    pub rail: bool,
    /// Rows, and the bar above them, put their parts one under the other.
    pub stacked: bool,
}

impl Fit {
    /// The fit for a tab `width` wide, before the zoom. One that has not
    /// been measured yet, of width 0, has all its room.
    pub(super) fn of(width: f32) -> Self {
        let measured = width > 0.0;
        Self {
            rail: measured && width < RAIL_BELOW,
            stacked: measured && width < STACKED_BELOW,
        }
    }
}

/// Text size of rows and controls.
const TEXT: f32 = 13.0;

/// Corner radius of the cards, at the zoom now.
fn card_radius() -> Pixels {
    zoomed(8.0)
}

/// The title and summary at the top of a page.
pub(crate) fn page_header(
    title: impl Into<SharedString>,
    summary: impl Into<SharedString>,
    theme: &Theme,
) -> Div {
    v_flex()
        .gap_1()
        .pt_8()
        .pb_2()
        .child(
            div()
                .text_size(zoomed(20.0))
                .line_height(zoomed(26.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme.foreground)
                .child(title.into()),
        )
        .child(
            div()
                .text_size(zoomed(TEXT))
                .text_color(theme.muted_foreground)
                .child(summary.into()),
        )
}

/// The small title above a group of rows.
pub(crate) fn group_title(title: &'static str, theme: &Theme) -> Div {
    div()
        .pt_6()
        .pb_2()
        .text_size(zoomed(12.0))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(theme.muted_foreground)
        .child(title)
}

/// A bordered card holding `rows`, a hairline between each two.
pub(super) fn group_card(rows: Vec<AnyElement>, theme: &Theme) -> Div {
    let mut card = v_flex()
        .w_full()
        .rounded(card_radius())
        .border_1()
        .border_color(theme.border)
        .bg(theme.secondary);
    for (index, row) in rows.into_iter().enumerate() {
        if index > 0 {
            card = card.child(div().h(zoomed(1.0)).mx_4().bg(theme.border.opacity(0.6)));
        }
        card = card.child(row);
    }
    card
}

/// A quiet line of explanation above the rows of a page.
pub(super) fn note_row(icon: Lucide, text: impl Into<SharedString>, theme: &Theme) -> Div {
    h_flex()
        .w_full()
        .mt_3()
        .px_3()
        .py_2()
        .gap_2p5()
        .items_start()
        .rounded(card_radius())
        .border_1()
        .border_color(theme.primary.opacity(0.28))
        .bg(theme.primary.opacity(0.07))
        .text_size(zoomed(12.5))
        .line_height(zoomed(18.0))
        .text_color(theme.foreground.opacity(0.85))
        .child(
            div()
                .flex_none()
                .pt(zoomed(2.0))
                .child(Icon::new(icon).size(zoomed(14.0)).text_color(theme.primary)),
        )
        .child(div().flex_1().min_w_0().child(text.into()))
}

/// The small mark that says the folder sets a value; the caller adds what a
/// click does.
pub(super) fn folder_badge(id: impl Into<ElementId>, theme: &Theme) -> Stateful<Div> {
    h_flex()
        .id(id)
        .flex_none()
        .items_center()
        .gap_1()
        .px_1p5()
        .h(zoomed(18.0))
        .rounded_full()
        .border_1()
        .border_color(theme.primary.opacity(0.4))
        .bg(theme.primary.opacity(0.14))
        .text_size(zoomed(10.5))
        .font_weight(FontWeight::MEDIUM)
        .text_color(theme.primary)
        .cursor_pointer()
        .hover({
            let fill = theme.primary.opacity(0.24);
            move |style| style.bg(fill)
        })
        .child(Icon::new(Lucide::FolderOpen).size(zoomed(10.0)))
        .child("Folder")
}

/// What is shown when a search finds nothing.
pub(super) fn empty_state(query: &str, theme: &Theme) -> Div {
    v_flex()
        .items_center()
        .gap_2()
        .py_16()
        .child(
            Icon::new(Lucide::SearchX)
                .size(zoomed(28.0))
                .text_color(theme.muted_foreground.opacity(0.7)),
        )
        .child(
            div()
                .text_size(zoomed(14.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme.foreground)
                .child("No settings found"),
        )
        .child(
            div()
                .max_w(zoomed(360.0))
                .text_center()
                .text_size(zoomed(12.0))
                .text_color(theme.muted_foreground)
                .child(format!(
                    "Nothing matches \u{201c}{}\u{201d}. Try another word, or part of a setting's key.",
                    query.trim()
                )),
        )
}

/// An entry of the page list.
pub(crate) fn nav_item(
    id: impl Into<ElementId>,
    icon: Lucide,
    title: &'static str,
    selected: bool,
    theme: &Theme,
) -> ListRow {
    ListRow::new(id)
        .size(FieldSize::Medium)
        .w_full()
        .focusable(true)
        .selected(selected)
        .icon(icon)
        .icon_color(if selected {
            theme.primary
        } else {
            theme.muted_foreground
        })
        .label(title)
        .text_color(if selected {
            theme.foreground
        } else {
            theme.muted_foreground
        })
        .when(selected, |row| row.font_weight(FontWeight::MEDIUM))
}

/// An entry of the rail of pages, which is its icon, named by a tip.
pub(crate) fn rail_item(
    id: impl Into<ElementId>,
    icon: Lucide,
    title: &'static str,
    selected: bool,
) -> IconButton {
    IconButton::new(id, icon)
        .size(FieldSize::Large)
        .toggled(selected)
        .tooltip(title)
        .focusable(true)
}

/// One row: what the setting is called and does on the left, its control in
/// the shared column on the right. Where there is little room the control
/// goes under the text instead.
pub(super) struct SettingRow {
    id: &'static str,
    title: &'static str,
    key: Option<&'static str>,
    description: &'static str,
    modified: bool,
    modified_tip: &'static str,
    badge: Option<AnyElement>,
    error: Option<String>,
    control: AnyElement,
    reset: Option<AnyElement>,
    /// Whether the row is the first and the last of its card.
    edges: (bool, bool),
    stacked: bool,
    /// Whether the page is narrow, where rows take less room at their sides.
    narrow: bool,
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
            modified_tip: "Changed from the default",
            badge: None,
            error: None,
            control,
            reset: None,
            edges: (true, true),
            stacked: false,
            narrow: false,
        }
    }

    /// Puts the control under the text, which fits where side by side does not.
    pub(super) fn stacked(mut self, stacked: bool) -> Self {
        self.stacked = stacked;
        self
    }

    /// Says that the page is narrow, so the row keeps tighter sides, as its card does.
    pub(super) fn narrow(mut self, narrow: bool) -> Self {
        self.narrow = narrow;
        self
    }

    /// Tells whether the row is the first or last of its card, so the hover
    /// color follows the card's corners.
    pub(super) fn edges(mut self, first: bool, last: bool) -> Self {
        self.edges = (first, last);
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

    /// What the dot of a modified row says when the pointer rests on it.
    pub(super) fn modified_tip(mut self, tip: &'static str) -> Self {
        self.modified_tip = tip;
        self
    }

    /// A mark after the title, such as where the value is set.
    pub(super) fn badge(mut self, badge: Option<AnyElement>) -> Self {
        self.badge = badge;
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

    /// The title with its badge and key, over the description.
    fn text(&mut self, theme: &Theme) -> Div {
        let id = self.id;
        // Where the rows are stacked there is no room for the key that is
        // shown on hover: it would only leave a gap under the title.
        let key = self.key.filter(|_| !self.stacked);
        let title = h_flex()
            .min_w_0()
            .gap_2()
            .items_center()
            .child(
                div()
                    // A long title wraps rather than runs out of the card.
                    .min_w_0()
                    .font_weight(FontWeight::MEDIUM)
                    .line_height(zoomed(18.0))
                    .text_color(theme.foreground)
                    .child(self.title),
            )
            .children(self.badge.take())
            .when_some(key, |el, key| {
                el.child(
                    div()
                        .invisible()
                        .group_hover(id, Styled::visible)
                        .text_size(zoomed(11.0))
                        .font_family(theme.mono_font_family.clone())
                        .text_color(theme.muted_foreground.opacity(0.8))
                        .child(key),
                )
            });
        let description = div()
            .text_size(zoomed(12.0))
            .line_height(zoomed(17.0))
            .text_color(theme.muted_foreground)
            .child(self.description);
        v_flex()
            .flex_1()
            .min_w_0()
            .gap_0p5()
            .child(title)
            .child(description)
    }

    /// The control with its reset button and, under them, what is wrong with
    /// the value.
    fn control_column(self, theme: &Theme) -> Div {
        let stacked = self.stacked;
        let error = self.error.map(|error| {
            div()
                .when(!stacked, |el| el.w(zoomed(CONTROL_WIDTH)))
                .text_size(zoomed(12.0))
                .line_height(zoomed(16.0))
                .text_color(theme.danger)
                .child(error)
        });
        if stacked {
            // The control takes the width there is, with the reset button
            // after it.
            return v_flex()
                .w_full()
                .gap_1()
                .child(
                    h_flex()
                        .w_full()
                        .items_center()
                        .gap_1()
                        .child(div().flex_1().min_w_0().child(self.control))
                        .children(self.reset),
                )
                .children(error);
        }
        v_flex()
            .flex_none()
            .items_end()
            .gap_1()
            .pt(zoomed(4.0))
            .child(
                h_flex()
                    .items_center()
                    .gap_1()
                    .child(div().flex_none().w(zoomed(RESET_SLOT)).children(self.reset))
                    .child(
                        h_flex()
                            .min_w(zoomed(CONTROL_WIDTH))
                            .justify_end()
                            .child(self.control),
                    ),
            )
            .children(error)
    }

    pub(super) fn render(mut self, theme: &Theme) -> AnyElement {
        let hover = theme.list_hover.opacity(0.5);
        let id = self.id;
        let (first, last) = self.edges;
        let (modified, modified_tip) = (self.modified, self.modified_tip);
        let text = self.text(theme);
        let row = if self.stacked {
            v_flex().gap_2().py_3()
        } else {
            h_flex().items_start().gap_6().py_3()
        };
        // A list that takes the whole width of a wide page lines up with the rows around it.
        let row = if self.narrow { row.px_3() } else { row.px_4() };
        row.id(ElementId::from(id))
            .group(id)
            .relative()
            .text_size(zoomed(TEXT))
            .when(first, |el| el.rounded_t(card_radius() - px(1.0)))
            .when(last, |el| el.rounded_b(card_radius() - px(1.0)))
            .hover(move |style| style.bg(hover))
            .when(modified, |el| {
                el.child(modified_dot(id, modified_tip, theme))
            })
            .child(text)
            .child(self.control_column(theme))
            .into_any_element()
    }
}

/// The dot in the margin of a row whose value is not the default.
fn modified_dot(id: &'static str, tip: &'static str, theme: &Theme) -> impl IntoElement {
    let id = ElementId::from(SharedString::from(format!("modified-{id}")));
    let dot = div()
        .id(id.clone())
        .absolute()
        .left(zoomed(6.0))
        .top(zoomed(18.0))
        .size(zoomed(6.0))
        .rounded_full()
        .bg(theme.primary);
    Tipped::new(id, tip, dot)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tab_that_has_not_been_measured_has_all_its_room() {
        assert_eq!(Fit::of(0.0), Fit::default());
        assert!(!Fit::default().rail && !Fit::default().stacked);
    }

    #[test]
    fn a_narrow_tab_gives_up_its_list_of_pages_before_its_side_by_side_rows() {
        assert_eq!(Fit::of(1200.0), Fit::default());
        assert_eq!(
            Fit::of(680.0),
            Fit {
                rail: true,
                stacked: false
            }
        );
        assert_eq!(
            Fit::of(245.0),
            Fit {
                rail: true,
                stacked: true
            }
        );
    }
}
