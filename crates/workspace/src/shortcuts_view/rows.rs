//! The rows of the list: a command, where its keys apply, and its keys as
//! key caps with where each comes from.

use vireo_ui::Shortcut;
use vireo_ui::form::IconButton;
use vireo_ui::gpui::assets::IconName as Lucide;
use vireo_ui::gpui::component::scroll::ScrollableElement as _;
use vireo_ui::gpui::component::{ActiveTheme as _, Icon, Theme, h_flex, v_flex};
use vireo_ui::gpui::prelude::FluentBuilder as _;
use vireo_ui::gpui::{
    AnyElement, ClickEvent, Context, ElementId, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement as _, Pixels, SharedString, StatefulInteractiveElement as _, Styled, Window, div,
    px, transparent_black,
};
use vireo_ui::tip::{Tip, Tipped};
use vireo_ui::zoom::zoomed;

use super::{Filter, ShortcutsView};
use crate::settings_view::controls::{group_title, page_header};
use crate::shortcuts::{Binding, Category, Source};

/// Corner radius of the cards, at the zoom now.
fn card_radius() -> Pixels {
    zoomed(8.0)
}

/// Widest the list grows.
const WIDTH: f32 = 816.0;

impl ShortcutsView {
    /// The list page: a heading, then the rows of each category in a card.
    pub(super) fn render_rows(&mut self, _: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let visible = self.visible(cx);
        let theme = cx.theme().clone();
        let mut items: Vec<AnyElement> = vec![self.render_heading(visible.len(), &theme)];
        if let Some(banner) = self.render_finding(&theme) {
            items.push(banner);
        }
        if visible.is_empty() {
            items.push(self.render_nothing(&theme));
        }
        self.slots.clear();
        let titled = !matches!(self.filter, Filter::Category(_));
        let mut previous: Option<Category> = None;
        for (position, &index) in visible.iter().enumerate() {
            let category = self.rows[index].category;
            if previous != Some(category) && titled {
                items.push(group_title(category.title(), &theme).into_any_element());
            }
            let first = previous != Some(category) || !titled && position == 0;
            let last = visible
                .get(position + 1)
                .is_none_or(|&next| self.rows[next].category != category);
            previous = Some(category);
            self.slots
                .push((self.rows[index].command.clone(), items.len()));
            items.push(self.render_row(index, first, last, &theme, cx));
        }
        let children = items.into_iter().map(|item| {
            div()
                .w_full()
                .max_w(zoomed(WIDTH - 48.0))
                .mx_auto()
                .child(item)
        });
        div()
            .relative()
            .flex_1()
            .min_h_0()
            .child(
                v_flex()
                    .id("shortcuts-rows")
                    .size_full()
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .px_6()
                    .pb_10()
                    .children(children),
            )
            .vertical_scrollbar(&self.scroll)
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
