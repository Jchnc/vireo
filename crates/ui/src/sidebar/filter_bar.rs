//! A row of exclusive filters without a box around them.

use std::rc::Rc;

use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, ElementId, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _,
    RenderOnce, SharedString, StatefulInteractiveElement as _, Styled as _, Window, div,
};

use crate::focus::FocusRing as _;
use crate::form::tone::Tone;
use crate::form::{FieldSize, Segment};
use crate::tip;
use crate::zoom::{crisp, zoomed};

/// Height of a filter, and the least width of one that is only an icon.
const HEIGHT: f32 = 22.0;

/// Size of the icon of a filter.
const ICON: f32 = 14.0;

type Selected = Rc<dyn Fn(&usize, &mut Window, &mut App) + 'static>;

/// A few filters in a row, the one that is on tinted with the accent and shown in the text
/// color, the others bare until the pointer is on them.
///
/// ```ignore
/// FilterBar::new("scratch-filter", [
///     Segment::icon_only(IconName::Layers, "Everything"),
///     Segment::icon_only(IconName::NotebookPen, "Notes"),
/// ])
/// .selected(self.kind_index())
/// .on_select(cx.listener(|this, index: &usize, _, cx| this.pick(*index, cx)))
/// ```
///
/// It takes the same [`Segment`]s as a [`SegmentedControl`](crate::form::SegmentedControl), and
/// is for the places where a track around the choices would be too much: the strip over a
/// list in a sidebar. A filter that is only an icon says its name in its tip.
#[derive(IntoElement)]
pub struct FilterBar {
    id: SharedString,
    filters: Vec<Segment>,
    selected: Option<usize>,
    stretch: bool,
    on_select: Option<Selected>,
}

impl FilterBar {
    /// A bar of `filters`, none of them on.
    pub fn new(id: impl Into<SharedString>, filters: impl IntoIterator<Item = Segment>) -> Self {
        Self {
            id: id.into(),
            filters: filters.into_iter().collect(),
            selected: None,
            stretch: false,
            on_select: None,
        }
    }

    /// Shares the width of the bar equally among the filters, so that it fills its row and the
    /// filters sit at even distances, instead of leaving them in a group at its start.
    #[must_use]
    pub fn stretch(mut self) -> Self {
        self.stretch = true;
        self
    }

    /// The index of the filter that is on.
    #[must_use]
    pub fn selected(mut self, index: usize) -> Self {
        self.selected = Some(index);
        self
    }

    /// Runs `handler` with the index of a filter that is clicked, or chosen with Enter or Space
    /// while it has the focus. It runs for the one that is on too, which is left to the caller
    /// to ignore.
    #[must_use]
    pub fn on_select(mut self, handler: impl Fn(&usize, &mut Window, &mut App) + 'static) -> Self {
        self.on_select = Some(Rc::new(handler));
        self
    }
}

impl RenderOnce for FilterBar {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();
        let radius = theme.radius;
        let tone = Tone::of(&theme);
        let chosen = tone.chosen();
        let stretch = self.stretch;
        let mut bar = div()
            .id(SharedString::clone(&self.id))
            .flex()
            .items_center()
            .gap(zoomed(2.0))
            .when(stretch, |el| el.w_full().min_w_0())
            .when(!stretch, gpui_kit::Styled::flex_wrap);
        for (index, filter) in self.filters.into_iter().enumerate() {
            let on = self.selected == Some(index);
            let id = SharedString::from(format!("{}-{index}", self.id));
            let foreground = tone.text;
            let (hover, pressed) = if on {
                (chosen.hover, chosen.pressed)
            } else {
                (tone.hover, tone.pressed)
            };
            let icon_only = filter.label.is_empty();
            let mut item = div()
                .id(id.clone())
                .flex()
                .items_center()
                .when(stretch, |el| el.flex_1().min_w_0())
                .when(!stretch, gpui_kit::Styled::flex_none)
                .justify_center()
                .gap(zoomed(FieldSize::Small.gap()))
                .h(crisp(HEIGHT))
                .min_w(zoomed(HEIGHT))
                .px(zoomed(if icon_only { 4.0 } else { 8.0 }))
                .rounded(radius)
                .text_size(zoomed(12.0))
                .whitespace_nowrap()
                .tab_index(0)
                .focus_ring(tone.ring)
                .cursor_pointer()
                .when(on, |el| {
                    el.bg(chosen.rest)
                        .text_color(foreground)
                        .font_weight(FontWeight::MEDIUM)
                })
                .when(!on, |el| el.text_color(tone.muted))
                .hover(move |style| style.bg(hover).text_color(foreground))
                .active(move |style| style.bg(pressed))
                .when_some(filter.icon, |el, icon: Icon| {
                    el.child(icon.with_size(zoomed(ICON)))
                })
                // In a bar too narrow for its labels each ends in an ellipsis, where it would
                // run into the filter beside it.
                .when(!icon_only, |el| {
                    el.child(
                        div()
                            .min_w_0()
                            .overflow_hidden()
                            .text_ellipsis()
                            .whitespace_nowrap()
                            .child(filter.label),
                    )
                });
            if let Some(tip) = filter.tooltip {
                item = tip::attach(item, &ElementId::from(id), tip, window, cx);
            }
            if let Some(handler) = self.on_select.clone() {
                item = item.on_click(move |_, window, cx| handler(&index, window, cx));
            }
            bar = bar.child(item);
        }
        bar
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_filter_is_on_until_one_is_chosen() {
        let bar = FilterBar::new("f", [Segment::new("A"), Segment::new("B")]);
        assert_eq!(bar.selected, None);
        assert_eq!(bar.filters.len(), 2);
        assert_eq!(bar.selected(1).selected, Some(1));
    }

    #[test]
    fn a_bar_keeps_its_filters_together_unless_it_is_stretched() {
        let bar = FilterBar::new("f", [Segment::new("A")]);
        assert!(!bar.stretch);
        assert!(bar.stretch().stretch);
    }
}
