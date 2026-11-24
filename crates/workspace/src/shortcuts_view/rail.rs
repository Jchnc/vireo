//! The list of categories down the left of the tab.

use vireo_ui::gpui::assets::IconName as Lucide;
use vireo_ui::gpui::component::{ActiveTheme as _, v_flex};
use vireo_ui::gpui::{
    Context, FontWeight, IntoElement, ParentElement as _, StatefulInteractiveElement as _, Styled,
    div,
};
use vireo_ui::list::CountBadge;
use vireo_ui::zoom::zoomed;

use super::{Filter, ShortcutsView};
use crate::settings_view::controls::nav_item;
use crate::shortcuts::Category;

const NAV_WIDTH: f32 = 200.0;

impl ShortcutsView {
    /// What the rail lists: the filter, its icon, its name and how many
    /// commands it holds.
    fn rail_entries(&self) -> Vec<(Filter, Lucide, &'static str, usize)> {
        let in_category = |category: Category| {
            self.rows
                .iter()
                .filter(|row| row.category == category)
                .count()
        };
        let mut entries = vec![(
            Filter::All,
            Lucide::Keyboard,
            "All commands",
            self.rows.len(),
        )];
        entries.extend(
            Category::ALL
                .into_iter()
                .map(|category| (category, in_category(category)))
                .filter(|(_, count)| *count > 0)
                .map(|(category, count)| {
                    (
                        Filter::Category(category),
                        category.icon(),
                        category.title(),
                        count,
                    )
                }),
        );
        entries
    }

    pub(super) fn render_rail(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme().clone();
        let item =
            |index: usize, filter: Filter, icon: Lucide, title: &'static str, count: usize| {
                let selected = self.filter == filter;
                let mut row = nav_item(("shortcuts-filter", index), icon, title, selected, &theme)
                    .trailing(CountBadge::new(count))
                    .on_click(cx.listener(move |this, _, _, cx| this.select_filter(filter, cx)));
                if filter == Filter::Conflicts && count > 0 {
                    row = row.icon_color(theme.warning);
                }
                row
            };
        let entries = self.rail_entries();
        let changed = self.rows.iter().filter(|row| row.changed).count();
        let conflicts = (0..self.rows.len())
            .filter(|&index| self.has_conflict(index))
            .count();
        let first = entries.len();
        v_flex()
            .flex_none()
            .w(zoomed(NAV_WIDTH))
            .h_full()
            .p_3()
            .gap_0p5()
            .bg(theme.sidebar)
            .border_r_1()
            .border_color(theme.border)
            .child(
                div()
                    .px_2p5()
                    .pt_1()
                    .pb_2()
                    .text_size(zoomed(11.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(theme.muted_foreground)
                    .child("SHORTCUTS"),
            )
            .children(entries.into_iter().enumerate().map(
                |(index, (filter, icon, title, count))| item(index, filter, icon, title, count),
            ))
            .child(
                div()
                    .my_2()
                    .h(zoomed(1.0))
                    .mx_2p5()
                    .bg(theme.border.opacity(0.7)),
            )
            .child(item(
                first,
                Filter::Changed,
                Lucide::Pencil,
                "Changed by you",
                changed,
            ))
            .child(item(
                first + 1,
                Filter::Conflicts,
                Lucide::TriangleAlert,
                "Conflicts",
                conflicts,
            ))
    }
}
