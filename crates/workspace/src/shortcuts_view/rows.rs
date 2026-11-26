//! The rows of the list: a command, where its keys apply, and its keys as
//! key caps with where each comes from.

use vireo_ui::Shortcut;
use vireo_ui::form::IconButton;
use vireo_ui::gpui::assets::IconName as Lucide;
use vireo_ui::gpui::component::{ActiveTheme as _, Icon, Theme, h_flex, v_flex};
use vireo_ui::gpui::prelude::FluentBuilder as _;
use vireo_ui::gpui::{
    AnyElement, ClickEvent, Context, ElementId, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement as _, Pixels, SharedString, StatefulInteractiveElement as _, Styled, Window, div,
    list, px, transparent_black,
};
use vireo_ui::tip::{Tip, Tipped};
use vireo_ui::zoom::zoomed;
use vireo_ui::{ScrollGutter as _, scrolled};

use super::{Filter, ShortcutsView};
use crate::settings_view::controls::{group_title, page_header};
use crate::shortcuts::{Binding, Category, Source};

/// Corner radius of the cards, at the zoom now.
fn card_radius() -> Pixels {
    zoomed(8.0)
}

/// Widest the list grows.
const WIDTH: f32 = 816.0;

/// A line of the list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Item {
    Heading,
    /// The line that says keys are being read.
    Finding,
    /// What is shown when nothing is listed.
    Nothing,
    /// The title of a category, over its commands.
    Group(Category),
    /// A command, and whether it is the first or the last of its card.
    Row {
        index: usize,
        first: bool,
        last: bool,
    },
    /// Room under the last card.
    Bottom,
}

/// The lines of the list for the rows `visible`, whose categories `category_of`
/// tells. `titled` puts a title over each category, which a list of one
/// category does not need, and `finding` is whether keys are being read.
pub(super) fn items(
    visible: &[usize],
    category_of: impl Fn(usize) -> Category,
    titled: bool,
    finding: bool,
) -> Vec<Item> {
    let mut items = vec![Item::Heading];
    if finding {
        items.push(Item::Finding);
    }
    if visible.is_empty() {
        items.push(Item::Nothing);
    }
    let mut previous: Option<Category> = None;
    for (position, &index) in visible.iter().enumerate() {
        let category = category_of(index);
        if previous != Some(category) && titled {
            items.push(Item::Group(category));
        }
        let first = previous != Some(category) || !titled && position == 0;
        let last = visible
            .get(position + 1)
            .is_none_or(|&next| category_of(next) != category);
        previous = Some(category);
        items.push(Item::Row { index, first, last });
    }
    items.push(Item::Bottom);
    items
}

impl ShortcutsView {
    /// The list page: a heading, then the rows of each category in a card.
    ///
    /// The lines are worked out for every frame, which takes no time, but
    /// only those in view are drawn: a list of hundreds of rows takes longer
    /// to lay out than a frame has.
    pub(super) fn render_rows(&mut self, _: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let visible = self.visible(cx);
        let titled = !matches!(self.filter, Filter::Category(_));
        let lines = items(
            &visible,
            |index| self.rows[index].category,
            titled,
            self.finding.is_some(),
        );
        if lines != self.items {
            self.list.reset(lines.len());
            self.items = lines;
        }
        self.shown = visible.len();
        // Sizes that follow the zoom are not what the list measured.
        let zoom = vireo_ui::zoom::factor();
        if (zoom - self.zoom).abs() > f32::EPSILON {
            self.zoom = zoom;
            self.list.remeasure();
        }
        div()
            .relative()
            .flex_1()
            .min_h_0()
            .px_6()
            .child(scrolled(
                list(
                    self.list.clone(),
                    cx.processor(|this, at: usize, _, cx| this.render_item(at, cx)),
                )
                .size_full()
                .scroll_gutter(),
                &self.list,
            ))
            .into_any_element()
    }

    /// The line `at` of the list.
    fn render_item(&self, at: usize, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let item = match self.items.get(at) {
            Some(Item::Heading) => self.render_heading(self.shown, &theme),
            Some(Item::Finding) => self
                .render_finding(&theme)
                .unwrap_or_else(|| div().into_any_element()),
            Some(Item::Nothing) => self.render_nothing(&theme),
            Some(Item::Group(category)) => group_title(category.title(), &theme).into_any_element(),
            Some(&Item::Row { index, first, last }) => {
                self.render_row(index, first, last, &theme, cx)
            }
            Some(Item::Bottom) | None => div().h(zoomed(40.0)).into_any_element(),
        };
        // A line of the list is as wide as the list, so the card is centered by the line.
        div()
            .w_full()
            .flex()
            .justify_center()
            .child(div().w_full().max_w(zoomed(WIDTH - 48.0)).child(item))
            .into_any_element()
    }

    fn render_heading(&self, shown: usize, theme: &Theme) -> AnyElement {
        let title = match self.filter {
            Filter::All => "Keyboard Shortcuts",
            Filter::Category(category) => category.title(),
            Filter::Changed => "Changed by you",
            Filter::Conflicts => "Conflicts",
        };
        let conflicts = (0..self.rows.len())
            .filter(|&index| self.has_conflict(index))
            .count();
        let summary = match self.filter {
            Filter::Conflicts if conflicts == 0 => "No two commands use the same keys.".to_owned(),
            Filter::Conflicts => "Commands that run on the same keys as another one.".to_owned(),
            Filter::Changed => "Commands whose keys your keybindings.json changes.".to_owned(),
            _ => format!(
                "{shown} command{}. Double-click a row or press Enter to change its keys.",
                if shown == 1 { "" } else { "s" }
            ),
        };
        page_header(title, summary, theme).into_any_element()
    }

    /// The line that says keys are being read.
    fn render_finding(&self, theme: &Theme) -> Option<AnyElement> {
        let finding = self.finding.as_ref()?;
        let label = finding.label();
        let armed = self.interceptor.is_some();
        Some(
            h_flex()
                .w_full()
                .mt_3()
                .px_4()
                .py_3()
                .gap_3()
                .items_center()
                .rounded(card_radius())
                .border_1()
                .border_color(theme.primary.opacity(0.4))
                .bg(theme.primary.opacity(0.07))
                .child(
                    Icon::new(Lucide::Keyboard)
                        .size(zoomed(16.0))
                        .text_color(theme.primary),
                )
                .child(if label.is_empty() {
                    div()
                        .text_size(zoomed(13.0))
                        .text_color(theme.foreground.opacity(0.85))
                        .child("Press the keys you want to look up")
                        .into_any_element()
                } else {
                    Shortcut::new(&label).into_any_element()
                })
                .child(div().flex_1())
                .child(
                    div()
                        .text_size(zoomed(12.0))
                        .text_color(theme.muted_foreground)
                        .child(if armed {
                            "Enter keeps the keys, Esc stops"
                        } else {
                            "Press the keyboard button to look up other keys"
                        }),
                )
                .into_any_element(),
        )
    }

    /// What is shown when nothing is listed.
    fn render_nothing(&self, theme: &Theme) -> AnyElement {
        let (title, text) = match self
            .finding
            .as_ref()
            .map(crate::shortcuts::Recording::label)
        {
            Some(label) if !label.is_empty() => (
                "Nothing runs on these keys".to_owned(),
                format!("{label} is free. Pick a command and press Enter to give it these keys."),
            ),
            Some(_) => (
                "Waiting for keys".to_owned(),
                "Press a chord to see which commands it runs.".to_owned(),
            ),
            None => (
                "No shortcuts found".to_owned(),
                "Nothing matches. Try another word, a category, or press the keys themselves."
                    .to_owned(),
            ),
        };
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
                    .child(title),
            )
            .child(
                div()
                    .max_w(zoomed(380.0))
                    .text_center()
                    .text_size(zoomed(12.0))
                    .text_color(theme.muted_foreground)
                    .child(text),
            )
            .into_any_element()
    }

    /// One command of the list, as a part of the card of its category.
    fn render_row(
        &self,
        index: usize,
        first: bool,
        last: bool,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let row = &self.rows[index];
        let id = SharedString::from(format!("shortcut-row-{index}"));
        let selected = self.selected.as_deref() == Some(row.command.as_str());
        let command = row.command.clone();
        let hover = theme.list_hover.opacity(0.5);
        let inner = h_flex()
            .id(ElementId::from(id.clone()))
            .group(id.clone())
            .relative()
            .items_center()
            .gap_6()
            .px_4()
            .py_2p5()
            .min_h(zoomed(54.0))
            .cursor_pointer()
            .when(first, |el| el.rounded_t(card_radius() - px(1.0)))
            .when(last, |el| el.rounded_b(card_radius() - px(1.0)))
            .hover(move |style| style.bg(hover))
            .when(selected, |el| {
                el.bg(theme.primary.opacity(0.1)).child(
                    div()
                        .absolute()
                        .left_0()
                        .top(zoomed(10.0))
                        .bottom(zoomed(10.0))
                        .w(zoomed(2.0))
                        .rounded_full()
                        .bg(theme.primary),
                )
            })
            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                this.select_row(&command, window, cx);
                if event.click_count() >= 2 {
                    this.edit(index, None, window, cx);
                }
            }))
            .child(self.render_title(index, theme))
            .child(self.render_keys(index, &id, theme, cx));
        v_flex()
            .w_full()
            .bg(theme.secondary)
            .border_x_1()
            .border_color(theme.border)
            .when(first, |el| el.border_t_1().rounded_t(card_radius()))
            .when(last, |el| el.border_b_1().rounded_b(card_radius()))
            .when(!first, |el| {
                el.child(div().h(zoomed(1.0)).mx_4().bg(theme.border.opacity(0.6)))
            })
            .child(inner)
            .into_any_element()
    }

    /// The name of the command and what it is, or what is wrong with its keys.
    fn render_title(&self, index: usize, theme: &Theme) -> AnyElement {
        let row = &self.rows[index];
        let clashing: Vec<&str> = row
            .bindings
            .iter()
            .enumerate()
            .filter_map(|(binding, _)| self.conflicts.get(&(index, binding)))
            .flatten()
            .map(|&other| self.rows[other].title.as_str())
            .collect();
        // The user's own keys say so already; a row without any needs the badge.
        let changed_without_keys = row.changed
            && !row
                .bindings
                .iter()
                .any(|binding| binding.source == Source::User);
        let detail = if clashing.is_empty() {
            h_flex()
                .gap_2()
                .items_center()
                .child(
                    div()
                        .text_size(zoomed(11.0))
                        .font_family(theme.mono_font_family.clone())
                        .text_color(theme.muted_foreground.opacity(0.8))
                        .child(row.command.clone()),
                )
                .into_any_element()
        } else {
            let mut seen = Vec::new();
            for title in clashing {
                if !seen.contains(&title) {
                    seen.push(title);
                }
            }
            h_flex()
                .gap_1p5()
                .items_center()
                .text_size(zoomed(12.0))
                .text_color(theme.warning)
                .child(Icon::new(Lucide::TriangleAlert).size(zoomed(12.0)))
                .child(format!("Also used by {}", list_of(&seen)))
                .into_any_element()
        };
        v_flex()
            .flex_1()
            .min_w_0()
            .gap_0p5()
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(
                        div()
                            .font_weight(FontWeight::MEDIUM)
                            .line_height(zoomed(18.0))
                            .text_size(zoomed(13.0))
                            .text_color(theme.foreground)
                            .child(row.title.clone()),
                    )
                    .when(row.extension, |el| el.child(badge("Extension", theme.info)))
                    .when(changed_without_keys, |el| {
                        el.child(badge("Changed", theme.primary))
                    }),
            )
            .child(detail)
            .into_any_element()
    }

    /// The keys of a command, and what can be done to them.
    fn render_keys(
        &self,
        index: usize,
        group: &SharedString,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let row = &self.rows[index];
        let bindings: Vec<AnyElement> = row
            .bindings
            .iter()
            .enumerate()
            .map(|(binding, shown)| self.render_binding(index, binding, shown, group, theme, cx))
            .collect();
        let none = bindings.is_empty();
        let actions = h_flex()
            .invisible()
            .group_hover(group.clone(), Styled::visible)
            .gap_0p5()
            .when(!row.extension, |el| {
                el.child(
                    IconButton::new(("shortcut-add", index), Lucide::Plus)
                        .row()
                        .tooltip(if none {
                            "Add a shortcut"
                        } else {
                            "Add another shortcut"
                        })
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.add(index, window, cx);
                        })),
                )
            })
            .when(row.changed, |el| {
                el.child(
                    IconButton::new(("shortcut-reset", index), Lucide::RotateCcw)
                        .row()
                        .tooltip("Reset to the default keys")
                        .on_click(cx.listener(move |this, _, _, cx| this.reset(index, cx))),
                )
            });
        h_flex()
            .flex_none()
            .gap_3()
            .items_center()
            .child(
                v_flex()
                    .items_end()
                    .gap_1()
                    .when(none, |el| {
                        el.child(
                            div()
                                .text_size(zoomed(12.0))
                                .italic()
                                .text_color(theme.muted_foreground.opacity(0.7))
                                .child(if row.extension {
                                    "Not bindable"
                                } else {
                                    "Unassigned"
                                }),
                        )
                    })
                    .children(bindings),
            )
            .child(div().flex_none().min_w(zoomed(44.0)).child(actions))
            .into_any_element()
    }

    /// One way to run a command: its key caps and where they come from.
    /// Clicking the caps changes them.
    fn render_binding(
        &self,
        row: usize,
        binding: usize,
        shown: &Binding,
        group: &SharedString,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = SharedString::from(format!("shortcut-binding-{row}-{binding}"));
        let conflict = self.conflicts.contains_key(&(row, binding));
        let edit = h_flex()
            .id(ElementId::from(id.clone()))
            .gap_2()
            .items_center()
            .px_1p5()
            .py_0p5()
            .rounded(zoomed(6.0))
            .border_1()
            .border_color(if conflict {
                theme.warning.opacity(0.7)
            } else {
                transparent_black()
            })
            .when(conflict, |el| el.bg(theme.warning.opacity(0.08)))
            .cursor_pointer()
            .hover({
                let fill = theme.list_active.opacity(0.7);
                move |style| style.bg(fill)
            })
            .on_click(cx.listener(move |this, _, window, cx| {
                this.edit(row, Some(binding), window, cx);
            }))
            .child(Shortcut::new(&shown.label).small())
            .children(
                shown
                    .context
                    .as_deref()
                    .filter(|context| *context != "Workspace")
                    .map(|context| chip(context, theme)),
            )
            .child(source_mark(shown.source, theme));
        let tip = if conflict {
            Tip::new("Shared with another command").detail("Click to change these keys")
        } else {
            Tip::new("Click to change these keys")
        };
        h_flex()
            .gap_1()
            .items_center()
            .child(Tipped::new(id.clone(), tip, edit))
            .child(
                div()
                    .invisible()
                    .group_hover(group.clone(), Styled::visible)
                    .child(
                        IconButton::new(("shortcut-remove", row * 100 + binding), Lucide::X)
                            .row()
                            .tooltip("Remove these keys")
                            .on_click(
                                cx.listener(move |this, _, _, cx| this.remove(row, binding, cx)),
                            ),
                    ),
            )
            .into_any_element()
    }
}

/// `A`, `A and B`, `A, B and C`.
fn list_of(names: &[&str]) -> String {
    match names {
        [] => String::new(),
        [only] => (*only).to_owned(),
        [init @ .., last] => format!("{} and {last}", init.join(", ")),
    }
}

/// A small pill that says something about a row.
fn badge(text: &'static str, tone: vireo_ui::gpui::Hsla) -> impl IntoElement {
    div()
        .flex_none()
        .px_1p5()
        .h(zoomed(16.0))
        .flex()
        .items_center()
        .rounded_full()
        .bg(tone.opacity(0.14))
        .border_1()
        .border_color(tone.opacity(0.35))
        .text_size(zoomed(10.0))
        .font_weight(FontWeight::MEDIUM)
        .text_color(tone)
        .child(text)
}

/// A quiet label for where a command's keys apply.
fn chip(text: &str, theme: &Theme) -> impl IntoElement {
    div()
        .px_1p5()
        .rounded(zoomed(4.0))
        .border_1()
        .border_color(theme.border)
        .text_size(zoomed(10.5))
        .text_color(theme.muted_foreground)
        .child(text.to_owned())
}

/// Where a binding comes from: loud for the user's own keys, faint for the
/// ones that ship with Vireo.
fn source_mark(source: Source, theme: &Theme) -> AnyElement {
    match source {
        Source::User => badge("User", theme.primary).into_any_element(),
        Source::Default => div()
            .text_size(zoomed(10.0))
            .text_color(theme.muted_foreground.opacity(0.55))
            .child(source.title())
            .into_any_element(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn category(index: usize) -> Category {
        // Two rows of one category, then two of another.
        if index < 2 {
            Category::File
        } else {
            Category::Edit
        }
    }

    #[test]
    fn the_cards_of_the_categories_are_titled_and_their_ends_marked() {
        let lines = items(&[0, 1, 2, 3], category, true, false);
        assert_eq!(
            lines,
            [
                Item::Heading,
                Item::Group(Category::File),
                Item::Row {
                    index: 0,
                    first: true,
                    last: false
                },
                Item::Row {
                    index: 1,
                    first: false,
                    last: true
                },
                Item::Group(Category::Edit),
                Item::Row {
                    index: 2,
                    first: true,
                    last: false
                },
                Item::Row {
                    index: 3,
                    first: false,
                    last: true
                },
                Item::Bottom,
            ]
        );
    }

    #[test]
    fn a_list_of_one_category_has_no_titles_and_one_card() {
        let lines = items(&[2, 3], category, false, false);
        assert_eq!(
            lines,
            [
                Item::Heading,
                Item::Row {
                    index: 2,
                    first: true,
                    last: false
                },
                Item::Row {
                    index: 3,
                    first: false,
                    last: true
                },
                Item::Bottom,
            ]
        );
    }

    #[test]
    fn rows_that_the_filter_skips_leave_cards_that_end_where_the_category_does() {
        // Rows 1 and 2 are of two categories and are listed with row 0 gone.
        let lines = items(&[1, 2], category, true, true);
        assert_eq!(
            lines,
            [
                Item::Heading,
                Item::Finding,
                Item::Group(Category::File),
                Item::Row {
                    index: 1,
                    first: true,
                    last: true
                },
                Item::Group(Category::Edit),
                Item::Row {
                    index: 2,
                    first: true,
                    last: true
                },
                Item::Bottom,
            ]
        );
    }

    #[test]
    fn nothing_listed_says_so() {
        assert_eq!(
            items(&[], category, true, false),
            [Item::Heading, Item::Nothing, Item::Bottom]
        );
    }
}
