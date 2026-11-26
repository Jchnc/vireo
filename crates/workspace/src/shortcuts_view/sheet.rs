//! The cheat sheet: what has keys, the most used first, in two columns.

use vireo_ui::ScrollGutter as _;
use vireo_ui::Shortcut;
use vireo_ui::gpui::assets::IconName as Lucide;
use vireo_ui::gpui::component::scroll::ScrollableElement as _;
use vireo_ui::gpui::component::{ActiveTheme as _, Icon, Theme, h_flex, v_flex};
use vireo_ui::gpui::{
    AnyElement, Context, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled, div,
};
use vireo_ui::zoom::zoomed;

use super::ShortcutsView;
use crate::shortcuts::{Section, cheat_sheet};

/// Widest the sheet grows.
const WIDTH: f32 = 960.0;

/// Splits the sections into two columns of about the same length, keeping
/// their order: the first column takes sections until it holds half.
fn columns(sections: Vec<Section<'_>>) -> [Vec<Section<'_>>; 2] {
    // A heading takes about as much room as two commands.
    let weight = |section: &Section<'_>| section.rows.len() + 2;
    let total: usize = sections.iter().map(weight).sum();
    let mut left = Vec::new();
    let mut right = Vec::new();
    let mut filled = 0;
    for section in sections {
        let size = weight(&section);
        if filled == 0 || filled + size / 2 < total / 2 {
            filled += size;
            left.push(section);
        } else {
            right.push(section);
        }
    }
    [left, right]
}

impl ShortcutsView {
    pub(super) fn render_sheet(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let sections = cheat_sheet(&self.rows);
        let count: usize = sections.iter().map(|section| section.rows.len()).sum();
        let [left, right] = columns(sections);
        let column = |sections: Vec<Section<'_>>| {
            v_flex().flex_1().min_w_0().gap_6().children(
                sections
                    .into_iter()
                    .map(|section| render_section(&section, &theme)),
            )
        };
        let paper = v_flex()
            .w_full()
            .max_w(zoomed(WIDTH))
            .mx_auto()
            .my_8()
            .px_10()
            .py_9()
            .gap_7()
            .rounded(zoomed(14.0))
            .border_1()
            .border_color(theme.border)
            .bg(theme.secondary)
            .child(
                v_flex()
                    .gap_1()
                    .child(
                        div()
                            .text_size(zoomed(24.0))
                            .line_height(zoomed(30.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme.foreground)
                            .child("Vireo keyboard shortcuts"),
                    )
                    .child(
                        div()
                            .text_size(zoomed(13.0))
                            .text_color(theme.muted_foreground)
                            .child(format!(
                                "{count} shortcuts, the ones you will use most first."
                            )),
                    ),
            )
            .child(
                h_flex()
                    .items_start()
                    .gap_12()
                    .child(column(left))
                    .child(column(right)),
            );
        div()
            .relative()
            .flex_1()
            .min_h_0()
            .scroll_gutter()
            .child(
                div()
                    .id("shortcuts-sheet")
                    .size_full()
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .px_6()
                    .child(paper),
            )
            .vertical_scrollbar(&self.scroll)
            .into_any_element()
    }
}

/// A heading and the commands of one section, each with its keys.
fn render_section(section: &Section<'_>, theme: &Theme) -> AnyElement {
    let icon = section
        .category
        .map_or(Lucide::Star, crate::shortcuts::Category::icon);
    let heading = h_flex()
        .gap_2()
        .items_center()
        .pb_2()
        .border_b_1()
        .border_color(theme.border)
        .child(Icon::new(icon).size(zoomed(13.0)).text_color(theme.primary))
        .child(
            div()
                .text_size(zoomed(11.5))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme.muted_foreground)
                .child(section.title.to_uppercase()),
        );
    let rows = section.rows.iter().map(|row| {
        // The same keys in two contexts are one shortcut on a sheet.
        let mut labels: Vec<&str> = Vec::new();
        for binding in &row.bindings {
            if labels.len() < 2 && !labels.contains(&binding.label.as_str()) {
                labels.push(&binding.label);
            }
        }
        h_flex()
            .gap_4()
            .py_1()
            .items_center()
            .justify_between()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_size(zoomed(13.0))
                    .text_color(theme.foreground)
                    .child(row.title.clone()),
            )
            .child(
                h_flex()
                    .flex_none()
                    .gap_2p5()
                    .items_center()
                    .children(labels.into_iter().map(|label| Shortcut::new(label).small())),
            )
    });
    v_flex()
        .gap_1()
        .child(heading)
        .children(rows)
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shortcuts::Category;

    fn section(title: &'static str, rows: usize) -> Section<'static> {
        // Rows are borrowed for as long as the sections live.
        let row: &'static crate::shortcuts::Row = Box::leak(Box::new(crate::shortcuts::Row {
            command: String::new(),
            title: String::new(),
            category: Category::Other,
            bindings: Vec::new(),
            extension: false,
            changed: false,
        }));
        Section {
            title,
            category: None,
            rows: vec![row; rows],
        }
    }

    #[test]
    fn the_columns_keep_the_order_and_are_about_as_long() {
        let [left, right] = columns(vec![
            section("A", 6),
            section("B", 6),
            section("C", 6),
            section("D", 6),
        ]);
        let titles = |column: &[Section<'_>]| column.iter().map(|s| s.title).collect::<Vec<_>>();
        assert_eq!(titles(&left), ["A", "B"]);
        assert_eq!(titles(&right), ["C", "D"]);
    }

    #[test]
    fn a_single_section_stays_in_the_first_column() {
        let [left, right] = columns(vec![section("A", 30)]);
        assert_eq!(left.len(), 1);
        assert!(right.is_empty(), "{}", right.len());
        let [left, right] = columns(Vec::new());
        assert!(left.is_empty() && right.is_empty());
    }
}
