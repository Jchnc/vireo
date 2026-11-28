//! A segmented control: a few exclusive choices side by side.

use std::rc::Rc;

use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, StyledExt as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _, RenderOnce,
    SharedString, StatefulInteractiveElement as _, StyleRefinement, Styled, Window, div,
};

use super::size::FieldSize;
use super::tone::{DISABLED_OPACITY, Tone};
use crate::focus::FocusRing as _;
use crate::tip::{self, Tip};
use crate::zoom::{crisp, zoomed};

/// Space between two segments.
const GAP: f32 = 2.0;

/// How much shorter a segment is than the field it stands beside, so its tint has room around
/// it and the row of segments centers on the line of the field.
const TRIM: f32 = 4.0;

/// One choice of a [`SegmentedControl`].
#[derive(Clone)]
pub struct Segment {
    pub(crate) label: SharedString,
    pub(crate) icon: Option<Icon>,
    pub(crate) tooltip: Option<Tip>,
    pub(crate) disabled: bool,
}

impl Segment {
    /// A choice called `label`.
    pub fn new(label: impl Into<SharedString>) -> Self {
        Self {
            label: label.into(),
            icon: None,
            tooltip: None,
            disabled: false,
        }
    }

    /// A choice drawn as an icon alone, called `label` in its tip.
    pub fn icon_only(icon: impl Into<Icon>, label: impl Into<Tip>) -> Self {
        Self {
            label: SharedString::default(),
            icon: Some(icon.into()),
            tooltip: Some(label.into()),
            disabled: false,
        }
    }

    /// An icon before the label.
    #[must_use]
    pub fn icon(mut self, icon: impl Into<Icon>) -> Self {
        self.icon = Some(icon.into());
        self
    }

    /// What the choice means, shown after a short delay under the pointer;
    /// for a disabled one, why it is.
    #[must_use]
    pub fn tooltip(mut self, tooltip: impl Into<Tip>) -> Self {
        self.tooltip = Some(tooltip.into());
        self
    }

    /// Fades the choice and ignores the pointer.
    #[must_use]
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
}

type Selected = Rc<dyn Fn(&usize, &mut Window, &mut App) + 'static>;

/// A row of exclusive choices, the chosen one tinted with the accent and the others bare until
/// the pointer is on them. There is no box around the row, so it sits beside fields and buttons
/// without adding an outline of its own. Fewer than five short labels read better than a
/// dropdown.
///
/// ```ignore
/// SegmentedControl::new("scope", [Segment::new("User"), Segment::new("Folder")])
///     .selected(self.scope as usize)
///     .on_select(cx.listener(|this, index: &usize, window, cx| this.pick(*index, window, cx)))
/// ```
#[derive(IntoElement)]
pub struct SegmentedControl {
    id: SharedString,
    segments: Vec<Segment>,
    selected: usize,
    size: FieldSize,
    fill: bool,
    on_select: Option<Selected>,
    style: StyleRefinement,
}

impl SegmentedControl {
    /// A control of the medium size with its first segment chosen.
    pub fn new(id: impl Into<SharedString>, segments: impl IntoIterator<Item = Segment>) -> Self {
        Self {
            id: id.into(),
            segments: segments.into_iter().collect(),
            selected: 0,
            size: FieldSize::default(),
            fill: false,
            on_select: None,
            style: StyleRefinement::default(),
        }
    }

    /// The index of the chosen segment.
    #[must_use]
    pub fn selected(mut self, index: usize) -> Self {
        self.selected = index;
        self
    }

    /// As tall as a field of `size`: 24, 28 or 32 px.
    #[must_use]
    pub fn size(mut self, size: FieldSize) -> Self {
        self.size = size;
        self
    }

    /// Stretches the control over the width it is given, the segments sharing it evenly.
    #[must_use]
    pub fn fill(mut self) -> Self {
        self.fill = true;
        self
    }

    /// Runs `handler` with the index of a segment that is clicked, or
    /// chosen with Enter or Space while it has the focus. It runs for the
    /// chosen segment too, which is left to the caller to ignore.
    #[must_use]
    pub fn on_select(mut self, handler: impl Fn(&usize, &mut Window, &mut App) + 'static) -> Self {
        self.on_select = Some(Rc::new(handler));
        self
    }
}

impl Styled for SegmentedControl {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl RenderOnce for SegmentedControl {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let tone = Tone::of(cx.theme());
        let radius = cx.theme().radius;
        let chosen = tone.chosen();
        let size = self.size;
        let mut track = div()
            .id(self.id.clone())
            .flex()
            .items_center()
            .gap(zoomed(GAP))
            .h(crisp(size.height()))
            .text_size(zoomed(size.text()))
            .when(self.fill, Styled::w_full)
            .when(!self.fill, Styled::flex_none);
        for (index, segment) in self.segments.into_iter().enumerate() {
            let is_chosen = index == self.selected;
            let disabled = segment.disabled;
            let id = SharedString::from(format!("{}-{index}", self.id));
            let mut button = div()
                .id(id.clone())
                .flex()
                .items_center()
                .justify_center()
                .gap(zoomed(size.gap()))
                .h(crisp(size.height() - TRIM))
                .when(self.fill, |el| el.flex_1().min_w_0())
                .when(!self.fill, Styled::flex_none)
                .px(zoomed(size.inset() + 2.0))
                .rounded(radius)
                .whitespace_nowrap()
                .when(is_chosen, |el| {
                    el.bg(chosen.rest)
                        .text_color(tone.text)
                        .font_weight(FontWeight::MEDIUM)
                })
                .when(!is_chosen, |el| el.text_color(tone.muted))
                .when(disabled, |el| el.opacity(DISABLED_OPACITY))
                .when(!disabled, |el| {
                    let (hover, pressed) = if is_chosen {
                        (chosen.hover, chosen.pressed)
                    } else {
                        (tone.hover, tone.pressed)
                    };
                    el.cursor_pointer()
                        .tab_index(0)
                        .focus_ring(tone.ring)
                        .hover(move |style| style.bg(hover).text_color(tone.text))
                        .active(move |style| style.bg(pressed))
                })
                .when_some(segment.icon, |el, icon| {
                    el.child(Icon::new(icon).with_size(zoomed(size.icon() - 1.0)))
                })
                .when(!segment.label.is_empty(), |el| el.child(segment.label));
            if let Some(tip) = segment.tooltip {
                button = tip::attach(button, &gpui_kit::ElementId::from(id), tip, window, cx);
            }
            if let (false, Some(handler)) = (disabled, self.on_select.clone()) {
                button = button.on_click(move |_, window, cx| handler(&index, window, cx));
            }
            track = track.child(button);
        }
        track.refine_style(&self.style)
    }
}
