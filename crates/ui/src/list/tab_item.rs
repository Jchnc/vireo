//! The tab of a tab strip.

use std::rc::Rc;

use gpui_kit::assets::IconName;
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, Theme};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, Div, ElementId, FontWeight, Hsla, InteractiveElement as _, IntoElement, MouseButton,
    ParentElement as _, RenderOnce, SharedString, Stateful, Styled, Window, div, px,
};

use super::delegate_element;
use crate::form::{FieldSize, IconButton};

/// Name of the group the close button appears with.
const GROUP: &str = "vireo-tab-item";

/// Side of the slot the close button and the dirty dot share.
const SLOT: f32 = 20.0;

/// Size of the dirty dot.
const DOT: f32 = 8.0;

/// Thickness of the line that marks a tab as part of a group.
const UNDERLINE: f32 = 2.0;

/// Maximum width of a chip, past which its label is cut off.
const CHIP_MAX_WIDTH: f32 = 180.0;

/// What a tab looks like, which depends on where it stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TabShape {
    /// A tab of an editor strip: as tall as the strip, with a separator
    /// after it, and the selected one opening onto the content below.
    Bar,
    /// A small rounded tab for a group of sessions in a toolbar.
    Chip,
    /// A label with a line under the selected one, for the headers of a
    /// panel. It has no close button.
    Underline,
}

/// The colors a tab is drawn from.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Tones {
    pub foreground: Hsla,
    pub muted: Hsla,
    pub hover: Hsla,
    pub active: Hsla,
    pub accent: Hsla,
    pub tab: Hsla,
    pub tab_selected: Hsla,
    pub tab_selected_foreground: Hsla,
}

/// What a tab looks like at rest and under the pointer.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Look {
    pub text: Hsla,
    pub hover_text: Hsla,
    pub background: Hsla,
    pub hover_background: Hsla,
    /// The line under an underlined tab.
    pub underline: Hsla,
    /// The dirty dot.
    pub dot: Hsla,
}

impl Look {
    pub(crate) fn resolve(tones: Tones, shape: TabShape, selected: bool) -> Self {
        let clear = Hsla::transparent_black();
        let dot = if selected {
            tones.foreground
        } else {
            tones.muted
        };
        match (shape, selected) {
            (TabShape::Bar, true) => Self {
                text: tones.tab_selected_foreground,
                hover_text: tones.tab_selected_foreground,
                background: tones.tab_selected,
                hover_background: tones.tab_selected,
                underline: clear,
                dot,
            },
            (TabShape::Bar, false) => Self {
                text: tones.tab,
                hover_text: tones.tab,
                background: clear,
                hover_background: tones.hover,
                underline: clear,
                dot,
            },
            (TabShape::Chip, true) => Self {
                text: tones.foreground,
                hover_text: tones.foreground,
                background: tones.active,
                hover_background: tones.active,
                underline: clear,
                dot,
            },
            (TabShape::Chip, false) => Self {
                text: tones.muted,
                hover_text: tones.foreground,
                background: clear,
                hover_background: tones.hover,
                underline: clear,
                dot,
            },
            (TabShape::Underline, selected) => Self {
                text: if selected {
                    tones.foreground
                } else {
                    tones.muted
                },
                hover_text: tones.foreground,
                background: clear,
                hover_background: clear,
                underline: if selected { tones.accent } else { clear },
                dot,
            },
        }
    }
}

/// Whether the close button shows at rest: on the selected tab, unless a
/// dirty dot stands in its place. Under the pointer it always shows.
pub(crate) fn close_shows_at_rest(selected: bool, dirty: bool) -> bool {
    selected && !dirty
}

type CloseHandler = Rc<dyn Fn(&(), &mut Window, &mut App)>;

/// A tab with a label, and when closable a close button that shows on the
/// selected tab and under the pointer, with a dot in its place while the tab
/// has unsaved changes. A middle click closes it too.
///
/// ```ignore
/// TabItem::new(("tab", index))
///     .label(name)
///     .hint(parent_directory)
///     .selected(active)
///     .dirty(unsaved)
///     .on_click(cx.listener(move |this, _, window, cx| this.activate(index, window, cx)))
///     .on_close(cx.listener(move |this, _, window, cx| this.close(index, window, cx)))
/// ```
///
/// A context menu attaches as to any element. The handlers take the
/// callers' listeners as they come from `cx.listener`.
#[derive(IntoElement)]
pub struct TabItem {
    id: ElementId,
    base: Stateful<Div>,
    shape: TabShape,
    selected: bool,
    marked: bool,
    dirty: bool,
    underline: Option<Hsla>,
    label: SharedString,
    hint: Option<SharedString>,
    icon: Option<Icon>,
    on_close: Option<CloseHandler>,
}

delegate_element!(TabItem);

impl TabItem {
    /// A tab of the bar shape; `id` must be unique among the tabs of a
    /// window.
    pub fn new(id: impl Into<ElementId>) -> Self {
        let id = id.into();
        Self {
            base: div().id(id.clone()),
            id,
            shape: TabShape::Bar,
            selected: false,
            marked: false,
            dirty: false,
            underline: None,
            label: SharedString::default(),
            hint: None,
            icon: None,
            on_close: None,
        }
    }

    /// Which look the tab has.
    #[must_use]
    pub fn shape(mut self, shape: TabShape) -> Self {
        self.shape = shape;
        self
    }

    /// The text of the tab.
    #[must_use]
    pub fn label(mut self, label: impl Into<SharedString>) -> Self {
        self.label = label.into();
        self
    }

    /// A muted note after the label, such as the folder that tells two
    /// files of one name apart.
    #[must_use]
    pub fn hint(mut self, hint: Option<SharedString>) -> Self {
        self.hint = hint;
        self
    }

    /// An icon before the label.
    #[must_use]
    pub fn icon(mut self, icon: impl Into<Icon>) -> Self {
        self.icon = Some(icon.into());
        self
    }

    /// Draws the tab as the one showing.
    #[must_use]
    pub fn selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }

    /// Tints the tab as one of several picked together.
    #[must_use]
    pub fn marked(mut self, marked: bool) -> Self {
        self.marked = marked;
        self
    }

    /// Draws a thin line of `color` along the foot of the tab, as the mark
    /// of the group of tabs it belongs to.
    #[must_use]
    pub fn underline(mut self, color: Option<Hsla>) -> Self {
        self.underline = color;
        self
    }

    /// Shows a dot in place of the close button until the pointer is on the
    /// tab.
    #[must_use]
    pub fn dirty(mut self, dirty: bool) -> Self {
        self.dirty = dirty;
        self
    }

    /// Makes the tab closable: the close button and a middle click run
    /// `handler`.
    #[must_use]
    pub fn on_close(mut self, handler: impl Fn(&(), &mut Window, &mut App) + 'static) -> Self {
        self.on_close = Some(Rc::new(handler));
        self
    }
}

impl RenderOnce for TabItem {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme();
        let look = Look::resolve(
            Tones {
                foreground: theme.foreground,
                muted: theme.muted_foreground,
                hover: theme.list_hover,
                active: theme.list_active,
                accent: theme.primary,
                tab: theme.tab_foreground,
                tab_selected: theme.tab_active,
                tab_selected_foreground: theme.tab_active_foreground,
            },
            self.shape,
            self.selected,
        );
        let (shape, selected) = (self.shape, self.selected);
        let (hover, hover_text) = (look.hover_background, look.hover_text);
        let marked = self.marked && !selected;
        let marked_background = theme.list_active;
        let underline = self.underline.map(|color| {
            div()
                .absolute()
                .left_0()
                .right_0()
                .bottom_0()
                .h(px(UNDERLINE))
                .bg(color)
        });
        let muted = theme.muted_foreground;
        let closable = self.on_close.filter(|_| shape != TabShape::Underline);
        let close = closable.clone().map(|handler| {
            close_slot(
                &self.id,
                close_shows_at_rest(selected, self.dirty),
                self.dirty.then_some(look.dot),
                handler,
            )
        });
        let hint = self.hint.map(|hint| {
            div()
                .flex_none()
                .whitespace_nowrap()
                .text_size(px(11.5))
                .text_color(muted)
                .child(hint)
        });
        let label = div().min_w_0().whitespace_nowrap().child(self.label);

        let base = self
            .base
            .group(GROUP)
            .flex()
            .flex_none()
            .items_center()
            .cursor_pointer()
            .relative()
            .text_color(look.text)
            .bg(look.background)
            .when(marked, |el| el.bg(marked_background))
            .hover(move |style| style.bg(hover).text_color(hover_text));
        let base = shaped(base, shape, selected, look.underline, theme);
        base.when_some(self.icon, |el, icon| {
            el.child(icon.with_size(px(FieldSize::Small.icon())).flex_none())
        })
        .child(if shape == TabShape::Chip {
            label.overflow_hidden().text_ellipsis()
        } else {
            label
        })
        .children(hint)
        .children(close)
        .children(underline)
        .when_some(closable, |el, handler| {
            el.on_mouse_down(MouseButton::Middle, move |_, window, cx| {
                handler(&(), window, cx);
            })
        })
    }
}

/// The size, spacing and borders a tab of `shape` has.
fn shaped(
    base: Stateful<Div>,
    shape: TabShape,
    selected: bool,
    underline: Hsla,
    theme: &Theme,
) -> Stateful<Div> {
    match shape {
        TabShape::Bar => base
            .h_full()
            .pl_3()
            .pr_1p5()
            .gap_1p5()
            .border_r_1()
            .border_color(theme.border)
            // The selected tab has no bottom border so it opens onto the
            // content; the padding stands in for it to keep labels level.
            .when(selected, |el| el.pb(px(1.0)))
            .when(!selected, Styled::border_b_1),
        TabShape::Chip => base
            .h(px(FieldSize::Small.height()))
            .max_w(px(CHIP_MAX_WIDTH))
            .pl_2()
            .pr_0p5()
            .gap_1()
            .rounded(theme.radius)
            .text_size(px(12.0)),
        TabShape::Underline => base
            .h_full()
            .px_1()
            .border_b_1()
            .border_color(underline)
            .text_size(px(11.0))
            .font_weight(FontWeight::SEMIBOLD),
    }
}

/// The slot at the end of a closable tab: the close button, which shows
/// at rest when `at_rest` and under the pointer, and the dirty dot in
/// `dot` color, which gives way to the button under the pointer.
fn close_slot(id: &ElementId, at_rest: bool, dot: Option<Hsla>, close: CloseHandler) -> Div {
    let button = IconButton::new((id.clone(), "close"), IconName::X)
        .row()
        .tooltip("Close")
        .on_click(move |_, window, cx| {
            cx.stop_propagation();
            close(&(), window, cx);
        });
    div()
        .relative()
        .flex_none()
        .size(px(SLOT))
        .child(
            div()
                .absolute()
                .inset_0()
                .when(!at_rest, Styled::invisible)
                .group_hover(GROUP, Styled::visible)
                .child(button),
        )
        .when_some(dot, |el, color| {
            el.child(
                div()
                    .absolute()
                    .inset_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .group_hover(GROUP, Styled::invisible)
                    .child(div().size(px(DOT)).rounded_full().bg(color)),
            )
        })
}

#[cfg(test)]
mod tests {
    use gpui_kit::hsla;

    use super::*;

    fn tones() -> Tones {
        Tones {
            foreground: hsla(0.0, 0.0, 0.95, 1.0),
            muted: hsla(0.0, 0.0, 0.6, 1.0),
            hover: hsla(0.0, 0.0, 0.2, 1.0),
            active: hsla(0.0, 0.0, 0.3, 1.0),
            accent: hsla(0.6, 0.8, 0.5, 1.0),
            tab: hsla(0.0, 0.0, 0.7, 1.0),
            tab_selected: hsla(0.0, 0.0, 0.1, 1.0),
            tab_selected_foreground: hsla(0.0, 0.0, 1.0, 1.0),
        }
    }

    #[test]
    fn a_selected_bar_tab_takes_the_editor_colors() {
        let look = Look::resolve(tones(), TabShape::Bar, true);
        assert_eq!(look.background, tones().tab_selected);
        assert_eq!(look.text, tones().tab_selected_foreground);
        assert_eq!(look.hover_background, look.background);
    }

    #[test]
    fn an_idle_bar_tab_tints_under_the_pointer() {
        let look = Look::resolve(tones(), TabShape::Bar, false);
        assert_eq!(look.background, Hsla::transparent_black());
        assert_eq!(look.hover_background, tones().hover);
        assert_eq!(look.text, tones().tab);
    }

    #[test]
    fn chips_are_tinted_when_selected_and_lit_when_pointed_at() {
        let selected = Look::resolve(tones(), TabShape::Chip, true);
        assert_eq!(selected.background, tones().active);
        let idle = Look::resolve(tones(), TabShape::Chip, false);
        assert_eq!(idle.text, tones().muted);
        assert_eq!(idle.hover_text, tones().foreground);
        assert_eq!(idle.hover_background, tones().hover);
    }

    #[test]
    fn only_a_selected_underlined_tab_is_underlined() {
        let selected = Look::resolve(tones(), TabShape::Underline, true);
        assert_eq!(selected.underline, tones().accent);
        assert_eq!(selected.text, tones().foreground);
        let idle = Look::resolve(tones(), TabShape::Underline, false);
        assert_eq!(idle.underline, Hsla::transparent_black());
        assert_eq!(idle.text, tones().muted);
        assert_eq!(idle.hover_text, tones().foreground);
    }

    #[test]
    fn the_dot_is_dim_on_tabs_that_are_not_showing() {
        assert_eq!(
            Look::resolve(tones(), TabShape::Bar, true).dot,
            tones().foreground
        );
        assert_eq!(
            Look::resolve(tones(), TabShape::Bar, false).dot,
            tones().muted
        );
    }

    #[test]
    fn a_dirty_tab_shows_its_dot_instead_of_the_button() {
        assert!(close_shows_at_rest(true, false));
        assert!(!close_shows_at_rest(true, true));
        assert!(!close_shows_at_rest(false, false));
        assert!(!close_shows_at_rest(false, true));
    }
}
